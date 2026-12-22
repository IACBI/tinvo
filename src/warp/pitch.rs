//! Following the pitch of a single voice or instrument.
//!
//! Each place's likely periods are the dips of its cumulative mean
//! normalised difference function (de Cheveigné and Kawahara's YIN, 2002);
//! the path through them that changes least, or through silence, is found
//! over the whole audio (as Boersma does, 1993), so one misleading moment
//! does not jump an octave.

use super::fft::{Plan, Spectrum};
use super::resample::resample_part;
use super::{Part, Stopped};

/// The lowest and the highest pitch it finds, in hertz.
pub const RANGE: (f64, f64) = (40.0, 2000.0);
/// Times the pitch is found a second.
pub const PER_SECOND: u32 = 200;
/// The lowest rate of audio whose pitch is followed.
pub const LEAST_RATE: u32 = 8000;
/// The rate the pitch is searched at.
const SEARCH_RATE: u32 = 24_000;
/// Likely periods kept for each place.
const CANDIDATES: usize = 6;
/// How steady a tone has to be to count as one, from 0 to 1.
const VOICED: f32 = 0.5;
/// The loudness of silence, against the loudest place.
const SILENCE: f32 = 0.01;
/// What an octave up is worth, as a period's multiples fit as well as it.
const OCTAVE: f32 = 0.03;
/// How much better a period below the range has to fit than the best in it
/// for there to be no pitch.
const BELOW: f32 = 0.1;
/// What a jump of an octave, and a change between tone and none, cost.
const JUMP: f32 = 0.7;
const CHANGE: f32 = 0.28;

/// The pitch of some audio over time.
#[derive(Clone, Debug, PartialEq)]
pub struct Pitch {
    /// Frames between one value and the next; the first is at frame 0.
    pub hop: f64,
    /// In hertz, or 0 where there is no tone.
    pub hz: Vec<f32>,
}

impl Pitch {
    /// The runs of values with a tone: from and to (past the last).
    pub fn runs(&self) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        let mut start = None;
        for (i, &hz) in self.hz.iter().chain(&[0.0]).enumerate() {
            match (hz > 0.0, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    runs.push((s, i));
                    start = None;
                }
                _ => {}
            }
        }
        runs
    }
}

/// Both channels as one: their mean, or the louder where they cancel out.
pub fn mono(x: &[Vec<f32>]) -> Vec<f32> {
    let [l, r] = x else { return x[0].clone() };
    let power = |x: &[f32]| x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>();
    let mean: Vec<f32> = l.iter().zip(r).map(|(l, r)| 0.5 * (l + r)).collect();
    let (pl, pr) = (power(l), power(r));
    if power(&mean) >= 0.05 * pl.max(pr) {
        mean
    } else if pl >= pr {
        l.clone()
    } else {
        r.clone()
    }
}

/// The pitch of `x`, one channel at `rate`; none is looked for below
/// [`LEAST_RATE`].
pub fn follow(x: &[f32], rate: u32, part: &Part) -> Result<Pitch, Stopped> {
    if rate < LEAST_RATE {
        part.at(0, 1)?;
        return Ok(Pitch { hop: f64::from(rate.max(1)) / f64::from(PER_SECOND), hz: Vec::new() });
    }
    let slow = f64::from(rate) / f64::from(SEARCH_RATE);
    let low = resample_part(x, slow, (x.len() as f64 / slow).ceil() as usize, &part.part(0.0, 0.1))?;
    let r = f64::from(SEARCH_RATE);
    let hop = f64::from(rate) / f64::from(PER_SECOND);
    let count = (x.len() as f64 / hop) as usize + 1;
    // Two of the longest periods compared with those up to one period on.
    let longest = (r / RANGE.0).ceil() as usize + 1;
    let shortest = ((r / RANGE.1).floor() as usize).max(2);
    let window = 2 * longest;
    let size = (window + longest + 1).next_power_of_two();
    // Lags past the longest period too, as far as the transform reaches
    // without wrapping round: where a tone below the range dips.
    let beyond = size - window - 1;
    let mut plan = Plan::new(size);
    let zero = || Spectrum::zeros(plan.bins());
    let (mut a, mut b, mut both, none) = (zero(), zero(), zero(), zero());
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| low.get(i)).copied().unwrap_or(0.0);
    let mut dips = vec![0.0f32; beyond + 1];
    let mut found: Vec<(f32, Vec<(f32, f32)>)> = Vec::with_capacity(count);
    for k in 0..count {
        if k % 64 == 0 {
            part.part(0.1, 0.9).at(k, count)?;
        }
        let first = (k as f64 * hop / slow) as i64 - (window + longest) as i64 / 2;
        let get = |i: usize| if i < window + beyond { at(first + i as i64) } else { 0.0 };
        plan.forward(|i| (if i < window { get(i) } else { 0.0 }, get(i)), &mut a, &mut b);
        for i in 0..both.re.len() {
            both.re[i] = a.re[i] * b.re[i] + a.im[i] * b.im[i];
            both.im[i] = a.re[i] * b.im[i] - a.im[i] * b.re[i];
        }
        let (product, _) = plan.inverse(&both, &none);
        // The difference at each lag, over the mean of those up to it.
        let still: f64 = (0..window).map(|i| f64::from(get(i)).powi(2)).sum();
        let (mut moved, mut sum) = (still, 0.0);
        dips[0] = 1.0;
        for lag in 1..=beyond {
            moved += f64::from(get(window + lag - 1)).powi(2) - f64::from(get(lag - 1)).powi(2);
            let d = (still + moved - 2.0 * f64::from(product[lag])).max(0.0);
            sum += d;
            dips[lag] = if sum > 0.0 { (d * lag as f64 / sum) as f32 } else { 1.0 };
        }
        let dip = |l: usize| dips[l] < 0.7 && dips[l] <= dips[l - 1] && dips[l] < dips[l + 1];
        let mut tones: Vec<(f32, f32)> = (shortest..longest)
            .filter(|&l| dip(l))
            .map(|l| {
                let (p, q, s) = (dips[l - 1], dips[l], dips[l + 1]);
                let curve = p - 2.0 * q + s;
                let off = if curve > 0.0 { (0.5 * (p - s) / curve).clamp(-0.5, 0.5) } else { 0.0 };
                let hz = (r / (l as f64 + f64::from(off))) as f32;
                (hz, 1.0 - (q - 0.25 * (p - s) * off).max(0.0) + OCTAVE * (hz / RANGE.0 as f32).log2())
            })
            .collect();
        // A tone below the range fits its own period far better than any in
        // the range: what is in the range is not its pitch.
        let best = (shortest..longest).filter(|&l| dip(l)).fold(f32::MAX, |m, l| m.min(dips[l]));
        if dips[longest + 1..].iter().fold(f32::MAX, |m, &d| m.min(d)) + BELOW < best {
            tones.clear();
        }
        tones.sort_by(|a, b| b.1.total_cmp(&a.1));
        tones.truncate(CANDIDATES);
        found.push(((still / window as f64).sqrt() as f32, tones));
    }
    part.at(9, 10)?;
    let mut pitch = Pitch { hop, hz: path(&found) };
    // Each was found around the middle of what was compared: the window, and
    // the window a period on, which is the earlier the shorter the period.
    for (from, to) in pitch.runs() {
        let run = pitch.hz[from..to].to_vec();
        let early = |hz: f32| 0.5 * (longest as f64 - r / f64::from(hz)) * slow / hop;
        let mut j = 0;
        for (i, hz) in pitch.hz[from..to].iter_mut().enumerate() {
            let at = |j: usize| j as f64 - early(run[j]);
            while j + 1 < run.len() && at(j + 1) <= i as f64 {
                j += 1;
            }
            let next = (j + 1).min(run.len() - 1);
            let (a, b) = (at(j), at(next));
            let x = if b > a { ((i as f64 - a) / (b - a)).clamp(0.0, 1.0) as f32 } else { 0.0 };
            *hz = run[j] + (run[next] - run[j]) * x;
        }
    }
    Ok(pitch)
}

/// The best way through each place's loudness and likely pitches (hertz and
/// how well they fit): a pitch for each, or 0.
fn path(found: &[(f32, Vec<(f32, f32)>)]) -> Vec<f32> {
    let loudest = found.iter().fold(0.0f32, |m, f| m.max(f.0));
    // For each place: its choices, the first of them no tone, with the best
    // score up to them and the choice before that led to it.
    let mut steps: Vec<Vec<(f32, f32, usize)>> = Vec::with_capacity(found.len());
    for (loud, tones) in found {
        let quiet = if loudest > 0.0 { loud / loudest / SILENCE } else { 0.0 };
        let none = VOICED + (1.0 - quiet).max(0.0);
        let choices = std::iter::once((0.0, none)).chain(tones.iter().copied());
        let mut step: Vec<(f32, f32, usize)> = choices
            .map(|(hz, fit)| {
                let Some(before) = steps.last() else { return (hz, fit, 0) };
                let cost = |from: f32| match (from > 0.0, hz > 0.0) {
                    (true, true) => JUMP * (hz / from).log2().abs(),
                    (false, false) => 0.0,
                    _ => CHANGE,
                };
                let best = before.iter().enumerate().map(|(i, b)| (b.1 - cost(b.0), i));
                let (score, i) = best.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, 0));
                (hz, score + fit, i)
            })
            .collect();
        // Only their differences count, which a sum over a long recording
        // would round away.
        let best = step.iter().fold(f32::MIN, |m, s| m.max(s.1));
        step.iter_mut().for_each(|s| s.1 -= best);
        steps.push(step);
    }
    let mut hz = vec![0.0; found.len()];
    let last = steps.last().map_or(&[][..], |s| s);
    let mut i = (0..last.len()).max_by(|&a, &b| last[a].1.total_cmp(&last[b].1)).unwrap_or(0);
    for (step, hz) in steps.iter().zip(&mut hz).rev() {
        (*hz, i) = (step[i].0, step[i].2);
    }
    hz
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Progress;
    use super::*;

    /// A voice-like tone: a pulse train of pitch `hz(t)`, through resonances
    /// at 700, 1200 and 2600 Hz.
    pub fn voice(rate: u32, seconds: f64, hz: impl Fn(f64) -> f64) -> Vec<f32> {
        let r = f64::from(rate);
        let n = (seconds * r) as usize;
        let (mut x, mut phase) = (vec![0.0f64; n], 0.0);
        for i in 1..n {
            let step = hz(i as f64 / r) / r;
            phase += step;
            if phase >= 1.0 {
                phase -= 1.0;
                // Spread over two frames, so its place is not a whole one.
                x[i] += 1.0 - phase / step;
                x[i - 1] += phase / step;
            }
        }
        let mut y = vec![0.0f64; n];
        for (f, width, gain) in [(700.0, 80.0, 1.0), (1200.0, 100.0, 0.6), (2600.0, 160.0, 0.3)] {
            let q = (-std::f64::consts::PI * width / r).exp();
            let (b1, b2) = (2.0 * q * (std::f64::consts::TAU * f / r).cos(), -q * q);
            let (mut p, mut pp) = (0.0, 0.0);
            for (x, y) in x.iter().zip(&mut y) {
                let v = x + b1 * p + b2 * pp;
                (pp, p) = (p, v);
                *y += gain * v;
            }
        }
        let top = y.iter().fold(1e-9f64, |m, v| m.max(v.abs()));
        y.iter().map(|v| (0.5 * v / top) as f32).collect()
    }

    pub fn pitch_of(x: &[f32], rate: u32) -> Pitch {
        follow(x, rate, &Progress::new().whole()).unwrap()
    }

    #[test]
    fn a_tones_pitch_is_found_within_a_few_cents() {
        for rate in [8000, 44_100, 48_000, 96_000] {
            for want in [82.4, 220.0, 441.7, 987.8f64] {
                let x = voice(rate, 0.6, |_| want);
                let p = pitch_of(&x, rate);
                for &hz in &p.hz[20..100] {
                    let cents = 1200.0 * (f64::from(hz) / want).log2();
                    assert!(cents.abs() < 8.0, "{rate} Hz: {hz} for {want}");
                }
            }
        }
    }

    #[test]
    fn a_tone_below_the_range_is_not_given_a_wrong_pitch() {
        for want in [31.0, 55.0, 58.0f64] {
            let p = pitch_of(&voice(48_000, 1.0, |_| want), 48_000);
            for &hz in &p.hz[20..180] {
                let cents = 1200.0 * (f64::from(hz) / want).log2();
                assert!(hz == 0.0 || cents.abs() < 50.0, "{hz} for {want}");
            }
        }
    }

    #[test]
    fn silence_and_noise_have_none_and_a_glide_is_followed() {
        let mut noise = 1u32;
        let mut x: Vec<f32> = vec![0.0; 24_000];
        x.extend((0..24_000).map(|_| {
            noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (noise >> 16) as f32 / 65_536.0 - 0.5
        }));
        x.extend(voice(48_000, 1.0, |t| 150.0 * (2.0f64).powf(t)));
        let p = pitch_of(&x, 48_000);
        assert!(p.hz[..95].iter().all(|&h| h == 0.0), "silence");
        assert!(p.hz[105..190].iter().filter(|&&h| h > 0.0).count() < 8, "noise");
        for (i, &hz) in p.hz.iter().enumerate().take(390).skip(215) {
            let want = 150.0 * (2.0f64).powf((i as f64 - 200.0) / 200.0);
            assert!((1200.0 * (f64::from(hz) / want).log2()).abs() < 25.0, "{i}: {hz} for {want}");
        }
        assert_eq!(p.runs().last().map(|r| r.1 > 390), Some(true));
        assert!(pitch_of(&[], 48_000).runs().is_empty());
        assert!(pitch_of(&vec![0.5; 3_000_000], 1).runs().is_empty(), "a rate no voice has");
    }

    #[test]
    fn channels_that_cancel_out_still_have_a_pitch() {
        let x = voice(48_000, 0.4, |_| 200.0);
        let turned: Vec<f32> = x.iter().map(|v| -v).collect();
        assert_eq!(mono(&[x.clone(), turned]), x);
        assert_eq!(mono(&[x.clone(), x.clone()]), x);
    }
}
