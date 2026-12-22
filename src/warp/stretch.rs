//! Changing audio's length and pitch, one apart from the other, whatever it
//! holds: a whole mix, drums, chords or a voice.
//!
//! The audio is parted into what is steady in time (harmonic) and what is
//! steady in frequency (percussive), by median filters over its spectrogram
//! (Fitzgerald, 2010). The harmonic part goes through a phase vocoder whose
//! bins are locked to the spectral peaks they belong to (Laroche and Dolson,
//! 1999), the percussive part is overlapped in windows too short to smear an
//! attack (Driedger, Müller and Ewert, 2014), and around each attack both
//! run at the audio's own speed, the time between the attacks making up for
//! it. Both channels of a stereo pair are turned by the same phases, so the
//! image stays where it is.

use super::fft::{Plan, Spectrum};
use super::resample::{resample, resample_part};
use super::{Part, Stopped, hann, size};
use std::collections::VecDeque;

/// The least and the most a length may be changed by, as a factor.
pub const RATIOS: std::ops::RangeInclusive<f64> = 0.25..=4.0;
/// The most a pitch may be moved, in semitones.
pub const MAX_SEMITONES: f64 = 24.0;

/// Seconds of audio after an attack that keep their speed. Before it, it is
/// half a frame of the vocoder ([`FRAME`]): the frames whose windows hold the
/// attack are not stretched, so it is not heard before its time.
const ATTACK: f64 = 0.030;
/// The phase vocoder's frame, in frames at 48 kHz.
const FRAME: usize = 4096;
/// The frame the audio is parted into harmonic and percussive in, likewise.
const PARTING: usize = 1024;
/// Seconds before a frame within which an attack counts as on it.
const SNAP: f64 = 0.005;
/// The squared Hann windows of four overlapping frames sum to this.
const OVERLAP: f32 = 1.5;

/// `x` (one channel or two, of one length) at `rate` made `ratio` times as
/// long and `semitones` higher: `out` frames, frame `n` of them about what
/// frame `n / ratio` was, and for those in `exact` (frames of `x`, rising)
/// just that.
pub fn stretch(
    x: &[Vec<f32>],
    rate: u32,
    (ratio, semitones): (f64, f64),
    exact: &[usize],
    out: usize,
    part: &Part,
) -> Result<Vec<Vec<f32>>, Stopped> {
    if semitones == 0.0 {
        return lengthen(x, rate, ratio, exact, out, part);
    }
    // Longer by the interval, then read that much faster.
    let step = (semitones / 12.0).exp2();
    let mid = (out as f64 * step).ceil() as usize + 64;
    let y = lengthen(x, rate, ratio * step, exact, mid, &part.part(0.0, 0.9))?;
    let n = y.len();
    let mut done = Vec::with_capacity(n);
    for (c, y) in y.into_iter().enumerate() {
        let (a, b) = (c as f32 / n as f32, (c + 1) as f32 / n as f32);
        done.push(resample_part(&y, step, out, &part.part(0.9, 1.0).part(a, b))?);
    }
    Ok(done)
}

fn lengthen(
    x: &[Vec<f32>],
    rate: u32,
    ratio: f64,
    exact: &[usize],
    out: usize,
    part: &Part,
) -> Result<Vec<Vec<f32>>, Stopped> {
    if ratio == 1.0 {
        return Ok(x.iter().map(|x| resample(x, 1.0, out)).collect());
    }
    let harmonic = harmonic(x, rate, &part.part(0.0, 0.5))?;
    let percussive: Vec<Vec<f32>> =
        x.iter().zip(&harmonic).map(|(x, h)| x.iter().zip(h).map(|(x, h)| x - h).collect()).collect();
    let map = Map::around(&attacks(x, &percussive, rate), exact, rate, ratio);
    let mut y = vocode(&harmonic, rate, &map, out, &part.part(0.5, 0.95))?;
    drop(harmonic);
    for (y, x) in y.iter_mut().zip(percussive) {
        part.part(0.95, 1.0).at(0, 1)?;
        overlap(&x, rate, &map, y);
    }
    part.part(0.95, 1.0).at(1, 2)?;
    level(x, rate, &map, &mut y);
    Ok(y)
}

/// Brings `y` to the level `x` has played along `map`: noise loses a
/// decibel or two where windows of it that differ overlap. What the map
/// plays at its own speed, as an attack, counts once, and what it stretches
/// as many times as it is stretched.
fn level(x: &[Vec<f32>], rate: u32, map: &Map, y: &mut [Vec<f32>]) {
    // A fifth of a second around every fiftieth, the power counted in
    // thousandths.
    let (hop, fine) = ((rate as usize / 50).max(1), (rate as usize / 1000).max(1));
    let reach = 5 * hop;
    // The power up to each thousandth.
    let sums = |x: &[Vec<f32>]| -> Vec<f64> {
        let mut sums = vec![0.0f64; x[0].len().div_ceil(fine) + 1];
        for x in x {
            for (k, x) in x.chunks(fine).enumerate() {
                sums[k + 1] += x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
            }
        }
        for k in 1..sums.len() {
            sums[k] += sums[k - 1];
        }
        sums
    };
    let (xs, ys) = (sums(x), sums(y));
    let (was, is) = (x[0].len(), y[0].len());
    let up_to = |t: f64| {
        let t = t.clamp(0.0, was as f64) / fine as f64;
        let k = t as usize;
        let next = xs[(k + 1).min(xs.len() - 1)];
        xs[k] + (next - xs[k]) * (t - k as f64)
    };
    // What `y` would hold up to each thousandth, were it `x` played along
    // the map.
    let mut want = vec![0.0f64; ys.len()];
    for k in 1..want.len() {
        let (a, b) = (((k - 1) * fine) as f64, (k * fine).min(is) as f64);
        let (from, to) = (map.at(a), map.at(b));
        let power = if to > from { (up_to(to) - up_to(from)) / (to - from) } else { 0.0 };
        want[k] = want[k - 1] + power * (b - a);
    }
    let gain = |k: usize| {
        let (a, b) = ((k * hop).saturating_sub(reach) / fine, ((k * hop + reach) / fine).min(ys.len() - 1));
        let (was, is) = (want[b] - want[a], ys[b] - ys[a]);
        if is > 1e-12 { (was / is).sqrt().clamp(0.7, 1.5) as f32 } else { 1.0 }
    };
    let gains: Vec<f32> = (0..is / hop + 2).map(gain).collect();
    for y in y {
        for (i, v) in y.iter_mut().enumerate() {
            let (a, b) = (gains[i / hop], gains[i / hop + 1]);
            *v *= a + (b - a) * (i % hop) as f32 / hop as f32;
        }
    }
}

/// Which place in the input each place in the output comes from: straight
/// lines between points.
#[derive(Clone, Debug, PartialEq)]
struct Map {
    /// Output and input frames, both rising.
    points: Vec<(f64, f64)>,
    ratio: f64,
}

impl Map {
    /// The map `ratio` times as long that puts each of `attacks` and of
    /// `exact` (input frames, rising) where a straight line would, and keeps
    /// the speed of the audio around the attacks.
    fn around(attacks: &[usize], exact: &[usize], rate: u32, ratio: f64) -> Self {
        let rate = f64::from(rate);
        // Attacks are found to a few milliseconds: one just before an exact
        // frame is taken to be on it.
        let on = |a: usize, e: usize| a <= e && (e - a) as f64 <= SNAP * rate;
        let mut fixed: Vec<(usize, bool)> =
            attacks.iter().filter(|&&a| !exact.iter().any(|&e| on(a, e))).map(|&a| (a, true)).collect();
        fixed.extend(exact.iter().map(|&e| (e, attacks.iter().any(|&a| on(a, e)))));
        fixed.sort_unstable();
        fixed.dedup_by_key(|f| f.0);
        let mut points = vec![(0.0, 0.0)];
        for (i, &(at, attack)) in fixed.iter().enumerate() {
            let here = at as f64;
            if !attack {
                if at > 0 {
                    points.push((here * ratio, here));
                }
                continue;
            }
            // Half the time to what is fixed next to it at most, before and
            // after it is stretched.
            let room = |other: f64| 0.4 * (other - here).abs() * ratio.min(1.0);
            let before = room(if i > 0 { fixed[i - 1].0 as f64 } else { 0.0 });
            let after = fixed.get(i + 1).map_or(f64::INFINITY, |f| room(f.0 as f64));
            let half = (size(rate as u32, FRAME) / 2) as f64;
            let (a, b) = (half.min(before), (ATTACK * rate).min(after));
            if a > 0.0 {
                points.push((here * ratio - a, here - a));
            }
            points.push((here * ratio + b, here + b));
            if i + 1 == fixed.len() {
                // Back on the line after the last.
                let back = here + b / (0.4 * ratio.min(1.0));
                points.push((back * ratio, back));
            }
        }
        Map { points, ratio }
    }

    /// The input frame output frame `y` comes from.
    fn at(&self, y: f64) -> f64 {
        let i = self.points.partition_point(|p| p.0 <= y);
        let (Some(a), b) = (self.points.get(i.wrapping_sub(1)).or(self.points.first()), self.points.get(i)) else {
            return y / self.ratio;
        };
        match b {
            Some(b) if b.0 > a.0 && i > 0 => a.1 + (y - a.0) * (b.1 - a.1) / (b.0 - a.0),
            _ => a.1 + (y - a.0) / self.ratio,
        }
    }
}

/// `x[i]`, silent outside it.
fn at(x: &[f32], i: i64) -> f32 {
    usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0)
}

/// Frame `i` of both channels (silence for a missing second).
fn both(x: &[Vec<f32>], i: i64) -> (f32, f32) {
    (at(&x[0], i), x.get(1).map_or(0.0, |x| at(x, i)))
}

/// What of `x` is steady in time rather than in frequency.
fn harmonic(x: &[Vec<f32>], rate: u32, part: &Part) -> Result<Vec<Vec<f32>>, Stopped> {
    let n = size(rate, PARTING);
    let hop = n / 4;
    // A tenth of a second, and 250 Hz, on each side.
    let times = ((0.1 * f64::from(rate) / hop as f64).round() as usize).max(1);
    let bands = ((250.0 * n as f64 / f64::from(rate)).round() as usize).max(1);
    let len = x[0].len();
    let count = len.div_ceil(hop) + 3;
    let window = hann(n);
    let mut plan = Plan::new(n);
    let bins = plan.bins();
    let mut out = vec![vec![0.0f32; len]; x.len()];
    // The frames around the one being parted: their magnitudes and spectra.
    let mut frames: VecDeque<(Vec<f32>, Spectrum, Spectrum)> = VecDeque::new();
    let mut spare = Vec::new();
    let (mut made, mut scratch) = (0, Vec::new());
    for c in 0..count {
        if c % 64 == 0 {
            part.at(c, count)?;
        }
        while made < count && made <= c + times {
            let (mut mag, mut a, mut b) =
                spare.pop().unwrap_or_else(|| (vec![0.0; bins], Spectrum::zeros(bins), Spectrum::zeros(bins)));
            let start = made as i64 * hop as i64 - 3 * hop as i64;
            plan.forward(
                |i| {
                    let (l, r) = both(x, start + i as i64);
                    (l * window[i], r * window[i])
                },
                &mut a,
                &mut b,
            );
            for (k, m) in mag.iter_mut().enumerate() {
                *m = (a.power(k) + b.power(k)).sqrt();
            }
            frames.push_back((mag, a, b));
            made += 1;
        }
        let first = made - frames.len();
        let here = c - first;
        let around = here.saturating_sub(times)..(here + times + 1).min(frames.len());
        let keep: Vec<bool> = (0..bins)
            .map(|k| {
                scratch.clear();
                scratch.extend(around.clone().map(|t| frames[t].0[k]));
                let in_time = median(&mut scratch);
                scratch.clear();
                scratch.extend_from_slice(&frames[here].0[k.saturating_sub(bands)..(k + bands + 1).min(bins)]);
                in_time >= median(&mut scratch)
            })
            .collect();
        // Not needed again as it is: the magnitudes alone are.
        let (_, a, b) = &mut frames[here];
        for s in [&mut *a, &mut *b] {
            for (k, _) in keep.iter().enumerate().filter(|(_, k)| !**k) {
                (s.re[k], s.im[k]) = (0.0, 0.0);
            }
        }
        let (l, r) = plan.inverse(a, b);
        let start = c as i64 * hop as i64 - 3 * hop as i64;
        for (y, out) in [l, r].into_iter().zip(&mut out) {
            add(out, start, y, &window, 1.0 / OVERLAP);
        }
        if here >= times {
            spare.extend(frames.pop_front());
        }
    }
    Ok(out)
}

/// The middle of `v` (the upper of two), which it reorders.
fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

/// Adds `y`, windowed and scaled, to `out` from `start` on.
fn add(out: &mut [f32], start: i64, y: &[f32], window: &[f32], scale: f32) {
    for (i, (y, w)) in y.iter().zip(window).enumerate() {
        if let Some(o) = usize::try_from(start + i as i64).ok().and_then(|i| out.get_mut(i)) {
            *o += y * w * scale;
        }
    }
}

/// The energy of `x` in blocks of `hop` frames.
fn energies(x: &[Vec<f32>], hop: usize) -> Vec<f64> {
    (0..x[0].len() / hop)
        .map(|k| x.iter().flat_map(|x| &x[k * hop..(k + 1) * hop]).map(|&v| f64::from(v).powi(2)).sum())
        .collect()
}

/// Where audio `x` has attacks, as `percussive`, its percussive part, has
/// them: rises of 9 dB or more over the 20 ms before, at least 30 ms apart.
fn attacks(x: &[Vec<f32>], percussive: &[Vec<f32>], rate: u32) -> Vec<usize> {
    let rate = rate as usize;
    let (hop, fine) = ((rate / 400).max(1), (rate / 1000).max(1));
    let energy = energies(percussive, hop);
    let floor = energy.iter().fold(0.0f64, |m, &e| m.max(e)) * 1e-4;
    // The percussive part of a tone rises up to a frame of the parting
    // early, as the frame smears the tone: where it starts is found in `x`,
    // to a millisecond, as its steepest rise from a little before to that
    // frame after.
    let near = energies(x, fine);
    let near_floor = near.iter().fold(0.0f64, |m, &e| m.max(e)) * 1e-4;
    let (back, ahead) = (20 * rate / 1000 / fine, size(rate as u32, PARTING));
    let steepest = |at: usize| {
        let window = at.saturating_sub(5 * rate / 1000) / fine..((at + ahead) / fine + 1).min(near.len());
        let rise = |j: usize| {
            let before = near[j.saturating_sub(back)..j].iter().fold(0.0f64, |m, &e| m.max(e));
            (near[j] > near_floor && near[j] > 8.0 * before).then(|| near[j] / before.max(near_floor))
        };
        let best = window.filter_map(|j| Some((j, rise(j)?))).max_by(|a, b| a.1.total_cmp(&b.1));
        best.map_or(at, |(j, _)| j * fine)
    };
    let mut found: Vec<usize> = Vec::new();
    for (k, &e) in energy.iter().enumerate() {
        let before = energy[k.saturating_sub(8)..k].iter().fold(0.0f64, |m, &e| m.max(e));
        if e > floor && e > 8.0 * before {
            let at = steepest(k * hop);
            if found.last().is_none_or(|&l| at >= l + 12 * hop) {
                found.push(at);
            }
        }
    }
    found
}

/// `x` through a phase vocoder along `map`.
fn vocode(x: &[Vec<f32>], rate: u32, map: &Map, out: usize, part: &Part) -> Result<Vec<Vec<f32>>, Stopped> {
    let n = size(rate, FRAME);
    let hop = (n / 4) as i64;
    let window = hann(n);
    let mut plan = Plan::new(n);
    let bins = plan.bins();
    let mut y = vec![vec![0.0f32; out]; x.len()];
    let new = || [Spectrum::zeros(bins), Spectrum::zeros(bins)];
    // The frame, the one a hop before it in the input, and the last one out.
    let (mut now, mut before, mut last) = (new(), new(), new());
    let mut power = vec![0.0f32; bins];
    let mut peaks: Vec<usize> = Vec::new();
    let count = out as i64 / hop + 3;
    for m in -1..count {
        part.at((m + 1) as usize, count as usize + 1)?;
        let from = map.at((m * hop) as f64).round() as i64;
        for (s, at) in [(&mut now, from), (&mut before, from - hop)] {
            let [a, b] = s;
            plan.forward(
                |i| {
                    let (l, r) = both(x, at - n as i64 / 2 + i as i64);
                    (l * window[i], r * window[i])
                },
                a,
                b,
            );
        }
        for (k, p) in power.iter_mut().enumerate() {
            *p = now[0].power(k) + now[1].power(k);
        }
        if m >= 0 {
            peaks.clear();
            peaks.extend((2..bins - 2).filter(|&k| {
                let p = power[k];
                p > power[k - 1] && p > power[k - 2] && p >= power[k + 1] && p >= power[k + 2]
            }));
            // A constant offset, and what of it the window spreads, stays.
            let first = peaks.first().copied().unwrap_or(1);
            let mut from = if power[0] > power[1] {
                (1..first).min_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap_or(1)
            } else {
                1
            };
            for (i, &k) in peaks.iter().enumerate() {
                // To the lowest bin before the next peak.
                let to = match peaks.get(i + 1) {
                    Some(&next) => (k + 1..next).min_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap_or(next),
                    None => bins - 1,
                };
                // As far on from the last frame out as the input turned in
                // a hop, as the louder channel has it.
                let c = usize::from(now[1].power(k) > now[0].power(k));
                let (l, b) = ((last[c].re[k], last[c].im[k]), (before[c].re[k], before[c].im[k]));
                let (re, im) = (l.0 * b.0 + l.1 * b.1, l.1 * b.0 - l.0 * b.1);
                let size = re.hypot(im);
                // A peak that starts here has no phase out to go on from:
                // it keeps its own, so its attack is not smeared.
                let starts = last[c].power(k) < 1e-3 * now[c].power(k);
                if size > f32::MIN_POSITIVE && !starts {
                    let (re, im) = (re / size, im / size);
                    for s in &mut now {
                        for k in from..to {
                            (s.re[k], s.im[k]) = (s.re[k] * re - s.im[k] * im, s.re[k] * im + s.im[k] * re);
                        }
                    }
                }
                from = to;
            }
        }
        let (l, r) = plan.inverse(&now[0], &now[1]);
        for (v, y) in [l, r].into_iter().zip(&mut y) {
            add(y, m * hop - n as i64 / 2, v, &window, 1.0 / OVERLAP);
        }
        std::mem::swap(&mut now, &mut last);
    }
    Ok(y)
}

/// Adds `x` to `y` along `map`, in short overlapping windows.
fn overlap(x: &[f32], rate: u32, map: &Map, y: &mut [f32]) {
    let n = size(rate, 256);
    let half = n as i64 / 2;
    let window = hann(n);
    let mut block = vec![0.0f32; n];
    for m in 0..=y.len() as i64 / half + 1 {
        let from = map.at((m * half) as f64).round() as i64 - half;
        for (i, b) in block.iter_mut().enumerate() {
            *b = at(x, from + i as i64);
        }
        add(y, (m - 1) * half, &block, &window, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Progress;
    use super::super::pitch::tests::pitch_of;
    use super::*;

    fn run(x: &[Vec<f32>], ratio: f64, semitones: f64) -> Vec<Vec<f32>> {
        let out = (x[0].len() as f64 * ratio).round() as usize;
        stretch(x, 48_000, (ratio, semitones), &[], out, &Progress::new().whole()).unwrap()
    }

    fn sine(hz: f64, gain: f32, phase: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| gain * (std::f64::consts::TAU * hz * i as f64 / 48_000.0 + phase).sin() as f32).collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    /// Four hits a second: short bursts of noise that die away.
    fn hits(n: usize) -> Vec<f32> {
        let mut seed = 3u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = (i % 12_000) as f32 / 48_000.0;
                ((seed >> 16) as f32 / 32_768.0 - 1.0) * (-t / 0.015).exp() * 0.8
            })
            .collect()
    }

    #[test]
    fn a_tone_keeps_its_pitch_and_level_at_any_length() {
        for ratio in [0.25, 0.5, 0.8, 1.01, 1.5, 2.0, 4.0] {
            let y = &run(&[sine(441.3, 0.5, 0.3, 96_000)], ratio, 0.0)[0];
            let p = pitch_of(y, 48_000);
            let inner = p.hz.len() / 5..p.hz.len() * 4 / 5;
            for &hz in &p.hz[inner] {
                assert!((1200.0 * (hz / 441.3).log2()).abs() < 3.0, "ratio {ratio}: {hz}");
            }
            let n = y.len();
            let level = 20.0 * (rms(&y[n / 5..n * 4 / 5]) / (0.5 / 2f64.sqrt())).log10();
            assert!(level.abs() < 0.5, "ratio {ratio}: {level} dB");
        }
    }

    #[test]
    fn noise_keeps_its_level() {
        let mut seed = 5u32;
        let x: Vec<f32> = (0..96_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 - 0.5
            })
            .collect();
        for ratio in [0.6, 1.5, 3.0] {
            let y = &run(std::slice::from_ref(&x), ratio, 0.0)[0];
            let level = 20.0 * (rms(y) / rms(&x)).log10();
            assert!(level.abs() < 0.3, "ratio {ratio}: {level} dB");
        }
    }

    #[test]
    fn a_chords_notes_move_by_the_interval_and_its_length_stays() {
        let chord: Vec<f32> = (0..96_000)
            .map(|i| {
                [220.0, 277.18, 329.63]
                    .iter()
                    .map(|f| 0.2 * (std::f64::consts::TAU * f * f64::from(i) / 48_000.0).sin())
                    .sum::<f64>() as f32
            })
            .collect();
        for semitones in [-12.0, -3.5, 4.0, 12.0] {
            let y = &run(std::slice::from_ref(&chord), 1.0, semitones)[0];
            assert_eq!(y.len(), chord.len());
            let n = 65_536;
            let p = crate::dsp::fft::power_spectrum(&y[14_000..14_000 + n]);
            for f in [220.0, 277.18, 329.63f64] {
                let bin = f * (semitones / 12.0f64).exp2() * n as f64 / 48_000.0;
                let near = bin as usize - 12..bin as usize + 13;
                let top = near.max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap() as f64;
                assert!((top - bin).abs() < 1.5, "{semitones}: {f} at bin {top}, not {bin}");
                let level = 10.0 * (p[top as usize] / (0.5 * 0.2 * 0.35875 * n as f64).powi(2)).log10();
                assert!(level.abs() < 2.0, "{semitones}: {f} at {level} dB");
            }
        }
    }

    #[test]
    fn hits_land_where_they_should_and_stay_sharp() {
        let x = hits(96_000);
        for ratio in [0.6, 1.3, 2.0] {
            let y = &run(std::slice::from_ref(&x), ratio, 0.0)[0];
            for k in 1..7 {
                let want = (f64::from(k) * 12_000.0 * ratio) as usize;
                let ahead = rms(&y[want - 720..want - 240]);
                let hit = rms(&y[want..want + 480]);
                assert!(hit > 0.2, "ratio {ratio}, hit {k}: {hit}");
                assert!(ahead < 0.06 * hit, "ratio {ratio}, hit {k}: {ahead} before {hit}");
            }
        }
    }

    /// Low tones struck every half second from 12 000 frames on, dying away,
    /// and where they start.
    fn tonal_hits(n: usize) -> (Vec<f32>, Vec<usize>) {
        let onsets: Vec<usize> = (12_000..n - 9600).step_by(24_000).collect();
        let mut x = vec![0.0f32; n];
        for &o in &onsets {
            for (i, x) in x[o..o + 9600].iter_mut().enumerate() {
                let t = i as f64 / 48_000.0;
                *x = (0.8 * (std::f64::consts::TAU * 80.0 * t).sin() * (-t / 0.1).exp()) as f32;
            }
        }
        (x, onsets)
    }

    #[test]
    fn tonal_attacks_are_found_where_they_start() {
        let (x, onsets) = tonal_hits(96_000);
        let h = harmonic(std::slice::from_ref(&x), 48_000, &Progress::new().whole()).unwrap();
        let p: Vec<f32> = x.iter().zip(&h[0]).map(|(x, h)| x - h).collect();
        let found = attacks(&[x], &[p], 48_000);
        for o in onsets {
            assert!(found.iter().any(|&a| a.abs_diff(o) <= 144), "{o} in {found:?}");
        }
    }

    #[test]
    fn tonal_attacks_stay_in_time() {
        let (x, onsets) = tonal_hits(96_000);
        for ratio in [2.0, 4.0] {
            let y = &run(std::slice::from_ref(&x), ratio, 0.0)[0];
            for &o in &onsets {
                let want = (o as f64 * ratio) as usize;
                let first = (want - 4800..want + 4800).find(|&i| y[i].abs() > 0.2);
                assert!(first.is_some_and(|i| i.abs_diff(want) <= 144), "ratio {ratio}: {first:?} for {want}");
            }
        }
    }

    #[test]
    fn hits_keep_their_peak_level() {
        // Clicks of noise every quarter second, from an eighth on.
        let mut seed = 11u32;
        let x: Vec<f32> = (0..96_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (seed >> 16) as f32 / 32_768.0 - 1.0;
                let t = (i.max(6000) - 6000) % 12_000;
                if i < 6000 { 0.0 } else { noise * (-(t as f32) / 48_000.0 / 0.008).exp() * 0.8 }
            })
            .collect();
        let peak = |y: &[f32], at: usize| y[at - 240..at + 960].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        for ratio in [0.25, 0.5, 2.0, 4.0] {
            let y = &run(std::slice::from_ref(&x), ratio, 0.0)[0];
            for k in 1..7 {
                let onset = 6000 + 12_000 * k;
                let level = 20.0 * (peak(y, (onset as f64 * ratio) as usize) / peak(&x, onset)).log10();
                assert!(level.abs() < 1.0, "ratio {ratio}, hit {k}: {level} dB");
            }
        }
    }

    #[test]
    fn at_its_own_length_it_comes_back_as_it_was() {
        let x = [hits(30_000), sine(330.0, 0.5, 0.0, 30_000)];
        let part = Progress::new();
        let h = harmonic(&x, 48_000, &part.whole()).unwrap();
        let p: Vec<Vec<f32>> = x.iter().zip(&h).map(|(x, h)| x.iter().zip(h).map(|(x, h)| x - h).collect()).collect();
        let map = Map::around(&[], &[], 48_000, 1.0);
        let mut y = vocode(&h, 48_000, &map, 30_000, &part.whole()).unwrap();
        for ((y, p), x) in y.iter_mut().zip(&p).zip(&x) {
            overlap(p, 48_000, &map, y);
            let off = x.iter().zip(y).fold(0.0f32, |m, (a, b)| m.max((a - *b).abs()));
            assert!(off < 1e-3, "{off}");
        }
    }

    #[test]
    fn tones_are_harmonic_and_hits_percussive() {
        let n = 96_000;
        let (tone, hit) = (sine(500.0, 0.3, 0.0, n), hits(n));
        let x: Vec<f32> = tone.iter().zip(&hit).map(|(a, b)| a + b).collect();
        let h = &harmonic(&[x], 48_000, &Progress::new().whole()).unwrap()[0];
        let left = |of: &[f32]| of.iter().zip(h).skip(10_000).take(70_000).map(|(a, b)| f64::from(a * b)).sum::<f64>();
        let whole = |of: &[f32]| of.iter().skip(10_000).take(70_000).map(|&a| f64::from(a * a)).sum::<f64>();
        assert!(left(&tone) > 0.9 * whole(&tone), "{}", left(&tone) / whole(&tone));
        assert!(left(&hit) < 0.35 * whole(&hit), "{}", left(&hit) / whole(&hit));
    }

    #[test]
    fn the_stereo_image_stays_where_it_is() {
        let n = 96_000;
        let x = [sine(440.0, 0.5, 0.0, n), sine(440.0, 0.25, 1.0, n)];
        for (ratio, semitones) in [(1.7, 0.0), (0.6, 0.0), (1.0, 5.0)] {
            let y = run(&x, ratio, semitones);
            let m = y[0].len() / 4..y[0].len() * 3 / 4;
            let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| f64::from(a * b)).sum::<f64>();
            let (l, r) = (&y[0][m.clone()], &y[1][m]);
            let cos = dot(l, r) / (dot(l, l) * dot(r, r)).sqrt();
            assert!((cos - 1f64.cos()).abs() < 0.02, "{ratio} {semitones}: {cos}");
            assert!(((dot(r, r) / dot(l, l)).sqrt() - 0.5).abs() < 0.02);
        }
    }

    #[test]
    fn the_map_rises_and_keeps_attacks_in_time_and_at_speed() {
        for ratio in [0.25, 0.7, 1.0, 1.9, 4.0] {
            // Two of them closer than the time kept around one.
            let attacks = [0, 5000, 5600, 24_000, 60_000];
            let map = Map::around(&attacks, &[], 48_000, ratio);
            for &a in &attacks {
                let y = a as f64 * ratio;
                assert!((map.at(y) - a as f64).abs() < 1e-6, "{ratio}: {a}");
                assert!((map.at(y + 10.0) - a as f64 - 10.0).abs() < 1e-6, "{ratio}: {a}");
            }
            let mut last = map.at(-5000.0);
            for y in (-4900..(90_000.0 * ratio) as i64).step_by(50) {
                let x = map.at(y as f64);
                assert!(x > last, "{ratio}: {y}");
                last = x;
            }
        }
    }

    #[test]
    fn the_map_comes_back_to_the_line_and_goes_through_exact_frames() {
        for ratio in [0.25, 0.7, 1.9, 4.0] {
            let line = |map: &Map, x: f64| (map.at(x * ratio) - x).abs() < 1e-6;
            let map = Map::around(&[10_000], &[], 48_000, ratio);
            assert!(line(&map, 30_000.0) && line(&map, 200_000.0), "{ratio}");
            // One after an attack and one before it; one an attack is on.
            let map = Map::around(&[10_000, 29_900, 40_000], &[10_480, 29_700, 40_100], 48_000, ratio);
            for x in [0.0, 10_480.0, 29_700.0, 29_900.0, 40_100.0, 70_000.0] {
                assert!(line(&map, x), "{ratio}: {x}");
            }
            assert!((map.at(40_100.0 * ratio + 1000.0) - 41_100.0).abs() < 1e-6, "{ratio}");
            let ys: Vec<f64> = (0..1000).map(|i| map.at(f64::from(i) * 60.0 * ratio)).collect();
            assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ratio}");
        }
    }

    #[test]
    fn a_constant_offset_stays_one() {
        let x: Vec<f32> = sine(440.0, 0.4, 0.0, 96_000).iter().map(|v| v + 0.2).collect();
        let y = &run(&[x], 1.5, 0.0)[0];
        let p = crate::dsp::fft::power_spectrum(&y[30_000..30_000 + 65_536]);
        let tone = p[601];
        let low = p[20..500].iter().fold(0.0f64, |m, &v| m.max(v));
        assert!(low < 1e-4 * tone, "{low} beside {tone}");
        assert!((y[30_000..126_000].iter().sum::<f32>() / 96_000.0 - 0.2).abs() < 0.01);
    }

    #[test]
    fn short_silent_and_low_rate_audio_is_fine() {
        for (rate, n) in [(8000, 1), (1, 10), (192_000, 100), (44_100, 5000)] {
            for x in [vec![0.0; n], vec![0.5; n]] {
                for (ratio, semitones) in [(0.25, 0.0), (4.0, 24.0), (1.0, -24.0)] {
                    let out = (n as f64 * ratio).ceil() as usize;
                    let y =
                        stretch(&[x.clone(), x.clone()], rate, (ratio, semitones), &[], out, &Progress::new().whole())
                            .unwrap();
                    assert!(y.len() == 2 && y.iter().all(|y| y.len() == out && y.iter().all(|v| v.is_finite())));
                }
            }
        }
        let empty = stretch(&[Vec::new()], 48_000, (2.0, 0.0), &[], 10, &Progress::new().whole()).unwrap();
        assert_eq!(empty, [vec![0.0; 10]]);
    }

    #[test]
    fn it_stops_when_asked() {
        let p = Progress::new();
        p.stop();
        assert_eq!(stretch(&[vec![0.0; 9000]], 48_000, (2.0, 0.0), &[], 18_000, &p.whole()), Err(Stopped));
    }
}
