//! Moving the pitch of a single voice or instrument: to the notes of a
//! scale, or by an interval.
//!
//! The voice is cut at every period into grains two periods long, which are
//! laid out again closer together or further apart (pitch-synchronous
//! overlap-add, Moulines and Charpentier, 1990). Each grain stays as it is,
//! so the voice keeps its character (its formants) and its length; what has
//! no pitch, as breaths and most consonants, is left alone.

use super::pitch::{self, Pitch};
use super::resample::{FRACTION, fraction};
use super::{Part, Stopped};

/// The scales a voice can be tuned to: their names and the semitones above
/// the key they hold.
pub const SCALES: [(&str, &[u8]); 8] = [
    ("major", &[0, 2, 4, 5, 7, 9, 11]),
    ("minor", &[0, 2, 3, 5, 7, 8, 10]),
    ("harmonic", &[0, 2, 3, 5, 7, 8, 11]),
    ("dorian", &[0, 2, 3, 5, 7, 9, 10]),
    ("mixolydian", &[0, 2, 4, 5, 7, 9, 10]),
    ("pentatonic", &[0, 2, 4, 7, 9]),
    ("minor-pentatonic", &[0, 3, 5, 7, 10]),
    ("chromatic", &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
];
const KEYS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
/// The slowest correction, in milliseconds.
pub const MAX_SPEED: u16 = 1000;
/// How much nearer another note has to be for the target to change, in
/// semitones, so a voice between two does not flutter.
const HOLD: f64 = 0.2;

/// How a voice is tuned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tuning {
    /// Semitones above C.
    pub key: u8,
    /// Which of [`SCALES`].
    pub scale: u8,
    /// How much of the way to its note each pitch goes, in percent.
    pub strength: u8,
    /// The time over which the correction follows the voice, in
    /// milliseconds: what moves faster, as vibrato, stays.
    pub speed: u16,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { key: 0, scale: SCALES.len() as u8 - 1, strength: 100, speed: 50 }
    }
}

impl Tuning {
    /// Reads a tuning as [`Tuning::text`] writes it: a key (with `m` for its
    /// minor scale) and a scale's name, or `chromatic` alone, then perhaps a
    /// strength in `%` and a speed in `ms`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut t = Tuning::default();
        let (mut key, mut scale) = (None, None);
        for word in text.split_whitespace() {
            let number = |suffix: &str, most: u16| {
                let n = word.strip_suffix(suffix)?.parse::<u16>().ok();
                Some(n.filter(|&n| n <= most).ok_or_else(|| format!("{word} is not 0 to {most}{suffix}")))
            };
            if let Some(n) = number("%", 100) {
                t.strength = n? as u8;
            } else if let Some(n) = number("ms", MAX_SPEED) {
                t.speed = n?;
            } else if let Some(i) = SCALES.iter().position(|s| s.0.eq_ignore_ascii_case(word)) {
                if scale.replace(i as u8).is_some() {
                    return Err("give one scale".into());
                }
            } else if let Some((k, minor)) = key_named(word) {
                if key.replace(k).is_some() {
                    return Err("give one key".into());
                }
                if minor && scale.replace(1).is_some() {
                    return Err("give one scale".into());
                }
            } else {
                let names: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
                return Err(format!("{word} is no key (C, F#m, Bb) or scale ({})", names.join(", ")));
            }
        }
        const CHROMATIC: u8 = SCALES.len() as u8 - 1;
        (t.key, t.scale) = match (key, scale) {
            (Some(k), s) => (k, s.unwrap_or(0)),
            (None, Some(CHROMATIC)) => (0, CHROMATIC),
            (None, Some(_)) => return Err("give the scale's key, as in A minor".into()),
            (None, None) => return Err("give a key and a scale (A minor), or chromatic".into()),
        };
        Ok(t)
    }

    pub fn text(&self) -> String {
        let scale = SCALES[usize::from(self.scale).min(SCALES.len() - 1)].0;
        let key = KEYS[usize::from(self.key % 12)];
        let name = if scale == "chromatic" { scale.into() } else { format!("{key} {scale}") };
        format!("{name} {}% {}ms", self.strength, self.speed)
    }

    /// The scale's note nearest to `note` (a MIDI note, not a whole one),
    /// or `held` unless that is clearly further off.
    fn target(&self, note: f64, held: Option<f64>) -> f64 {
        let steps = SCALES[usize::from(self.scale).min(SCALES.len() - 1)].1;
        let allowed = |n: f64| steps.contains(&((n as i64 - i64::from(self.key)).rem_euclid(12) as u8));
        let near = note.round();
        let notes = (-6..=6).map(|d| near + f64::from(d)).filter(|&n| allowed(n));
        let best = notes.min_by(|a, b| (a - note).abs().total_cmp(&(b - note).abs())).unwrap_or(near);
        held.filter(|h| (h - note).abs() <= (best - note).abs() + HOLD).unwrap_or(best)
    }
}

/// The key `word` names, in semitones above C, and whether it is a minor.
fn key_named(word: &str) -> Option<(u8, bool)> {
    let mut chars = word.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let natural = KEYS.iter().position(|k| k.len() == 1 && k.starts_with(letter))? as i8;
    let rest = chars.as_str();
    let (sharp, rest) = match rest.as_bytes().first() {
        Some(b'#') => (1, &rest[1..]),
        Some(b'b') => (-1, &rest[1..]),
        _ => (0, rest),
    };
    let minor = match rest {
        "" => false,
        "m" => true,
        _ => return None,
    };
    Some(((natural + sharp).rem_euclid(12) as u8, minor))
}

/// What a voice's pitch becomes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shift {
    /// The notes of a scale.
    Tune(Tuning),
    /// That many semitones higher.
    By(f64),
}

/// `x` (one channel or two, of one length) at `rate` with its pitch moved as
/// `shift` says, as long as it was. Audio with no pitch comes back as it is.
pub fn shift(x: &[Vec<f32>], rate: u32, shift: Shift, part: &Part) -> Result<Vec<Vec<f32>>, Stopped> {
    let voice = pitch::mono(x);
    let pitch = pitch::follow(&voice, rate, &part.part(0.0, 0.7))?;
    let moves: Vec<f32> = match shift {
        Shift::Tune(t) => corrections(&pitch, &t),
        Shift::By(semitones) => vec![semitones as f32; pitch.hz.len()],
    };
    lay_out(x, &voice, rate, &pitch, &moves, &part.part(0.7, 1.0))
}

/// The semitones `tuning` moves each of `pitch`'s values by.
fn corrections(pitch: &Pitch, tuning: &Tuning) -> Vec<f32> {
    let mut moves = vec![0.0; pitch.hz.len()];
    let spread = f64::from(tuning.speed) / 1000.0 * f64::from(pitch::PER_SECOND);
    let reach = (3.0 * spread).ceil() as usize;
    let weights: Vec<f64> =
        (0..=reach).map(|d| if d == 0 { 1.0 } else { (-0.5 * (d as f64 / spread).powi(2)).exp() }).collect();
    for (from, to) in pitch.runs() {
        let notes: Vec<f64> =
            pitch.hz[from..to].iter().map(|&hz| 69.0 + 12.0 * (f64::from(hz) / 440.0).log2()).collect();
        let mut held = None;
        let off: Vec<f64> = (0..notes.len())
            .map(|i| {
                // The note as heard: the middle of the 35 ms around it.
                let mut near = notes[i.saturating_sub(3)..(i + 4).min(notes.len())].to_vec();
                near.sort_by(f64::total_cmp);
                let target = tuning.target(near[near.len() / 2], held);
                held = Some(target);
                target - notes[i]
            })
            .collect();
        for i in 0..off.len() {
            let (mut sum, mut all) = (0.0, 0.0);
            for j in i.saturating_sub(reach)..(i + reach + 1).min(off.len()) {
                let w = weights[i.abs_diff(j)];
                sum += w * off[j];
                all += w;
            }
            moves[from + i] = (sum / all * f64::from(tuning.strength) / 100.0) as f32;
        }
    }
    moves
}

/// `values`, one every `hop` frames, at frame `at`.
fn between(values: &[f32], hop: f64, at: f64) -> f64 {
    let x = (at / hop).clamp(0.0, values.len().saturating_sub(1) as f64);
    let i = x as usize;
    let (a, b) = (f64::from(values[i]), f64::from(values[(i + 1).min(values.len() - 1)]));
    a + (b - a) * (x - i as f64)
}

/// Where the periods of `x` start between frames `from` and `to`, where its
/// period is `period` (by frame): a rising list, whose places are not whole
/// frames, each at the same point of its period. Periods are compared every
/// `every` frames.
fn marks(
    x: &[f32],
    (from, to): (f64, f64),
    every: usize,
    period: impl Fn(f64) -> f64,
    part: &Part,
) -> Result<Vec<f64>, Stopped> {
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    // From the loudest point of the period in the middle, both ways.
    let middle = 0.5 * (from + to);
    let half = (0.5 * period(middle)) as i64;
    let peak = (middle as i64 - half..=middle as i64 + half).max_by(|&a, &b| at(a).abs().total_cmp(&at(b).abs()));
    let first = peak.unwrap_or(middle as i64) as f64;
    let next = |q: f64, way: f64| {
        let t = period(q);
        let (base, reach) = (q.round() as i64, (0.5 * t).ceil() as i64);
        // How alike a period around `base` and one `lag` on are.
        let alike = |lag: i64, every: usize| {
            let (mut xy, mut yy) = (0.0f64, 0.0f64);
            for i in (-reach..=reach).step_by(every) {
                let (a, b) = (f64::from(at(base + i)), f64::from(at(base + lag + i)));
                xy += a * b;
                yy += b * b;
            }
            if yy > 0.0 { xy / yy.sqrt() } else { 0.0 }
        };
        let (near, far) = ((0.8 * t).floor() as i64, (1.25 * t).ceil() as i64);
        let side = way as i64;
        let best = |lags: std::ops::RangeInclusive<i64>, every: usize| {
            lags.step_by(every).map(|l| (l, alike(side * l, every))).max_by(|a, b| a.1.total_cmp(&b.1))
        };
        // Roughly, then exactly around that.
        let rough = best(near..=far, every).map_or(near, |b| b.0);
        let reach = every as i64;
        let lag = match best((rough - reach).max(near)..=(rough + reach).min(far), 1) {
            Some((l, b)) if b > 0.0 && l > near && l < far => {
                let (a, c) = (alike(side * (l - 1), 1), alike(side * (l + 1), 1));
                let curve = a - 2.0 * b + c;
                l as f64 + if curve < 0.0 { (0.5 * (a - c) / curve).clamp(-0.5, 0.5) } else { 0.0 }
            }
            _ => t,
        };
        q + way * lag
    };
    let walk = |way: f64| {
        let mut found = Vec::new();
        let mut q = next(first, way);
        while q >= from && q <= to {
            if found.len() % 64 == 0 {
                part.at(q as usize, x.len())?;
            }
            found.push(q);
            q = next(q, way);
        }
        Ok(found)
    };
    let mut marks = walk(-1.0)?;
    marks.reverse();
    marks.push(first);
    marks.extend(walk(1.0)?);
    Ok(marks)
}

/// `x` with the periods of its voice (`voice`, of pitch `pitch`) laid out for
/// pitches `moves` semitones higher.
fn lay_out(
    x: &[Vec<f32>],
    voice: &[f32],
    rate: u32,
    pitch: &Pitch,
    moves: &[f32],
    part: &Part,
) -> Result<Vec<Vec<f32>>, Stopped> {
    let len = voice.len();
    let mut y = vec![vec![0.0f32; len]; x.len()];
    // How much of each frame is laid out again, where two tones meet perhaps
    // more than all of it.
    let mut laid = vec![0.0f32; len];
    let runs = pitch.runs();
    // At 24 kHz or more.
    let every = (rate as usize / 24_000).max(1);
    let rate = f64::from(rate);
    for (a, b) in runs {
        let period = |q: f64| {
            let x = (q / pitch.hop - a as f64).clamp(0.0, (b - a - 1) as f64);
            rate / between(&pitch.hz[a..b], 1.0, x)
        };
        let (from, to) = ((a as f64 - 0.5) * pitch.hop, ((b as f64 - 0.5) * pitch.hop).min(len as f64 - 1.0));
        let marks = marks(voice, (from.max(0.0), to), every, period, part)?;
        // Less than three periods are no tone.
        let Some(&last) = marks.last().filter(|_| marks.len() >= 4) else { continue };
        let gap = |i: usize| marks[i + 1] - marks[i];
        let (mut q, mut i, mut left) = (marks[0], 0, gap(0));
        let mut count = 0;
        let end = loop {
            if count % 64 == 0 {
                part.at(q as usize, len)?;
            }
            count += 1;
            while i + 1 < marks.len() && (marks[i + 1] - q).abs() <= (marks[i] - q).abs() {
                i += 1;
            }
            let (before, after) = (gap(i.saturating_sub(1)), gap(i.min(marks.len() - 2)));
            let step = (after / (between(moves, pitch.hop, q) / 12.0).exp2()).max(1.0);
            // Past the last period, the audio as it was takes over.
            let ends = q + step > last + 1e-6;
            let right = if ends { after } else { after.min(step) };
            for (x, y) in x.iter().zip(&mut y) {
                grain(x, marks[i], y, q, (before.min(left), right));
            }
            if ends {
                // A tone moved far down ends in the gap after a grain.
                break (q.max(last - after), right);
            }
            left = step;
            q += step;
        };
        // Faded out and in again as the first grain rises and the last falls.
        let (start, rise) = (marks[0], gap(0));
        let first = (start - rise).ceil().max(0.0) as usize;
        for (f, l) in laid.iter_mut().enumerate().skip(first) {
            let f = f as f64;
            if f > end.0 + end.1 {
                break;
            }
            *l += bell(f - start, rise, f64::INFINITY).min(bell(f - end.0, f64::INFINITY, end.1)) as f32;
        }
    }
    for (x, y) in x.iter().zip(&mut y) {
        for ((y, x), l) in y.iter_mut().zip(x).zip(&laid) {
            *y = *y / l.max(1.0) + x * (1.0 - l).max(0.0);
        }
    }
    Ok(y)
}

/// A grain's weight `d` frames from its middle: a bell that rises over `left`
/// frames and falls over `right`.
fn bell(d: f64, left: f64, right: f64) -> f64 {
    let x = if d < 0.0 { -d / left } else { d / right };
    if x < 1.0 { 0.5 + 0.5 * (std::f64::consts::PI * x).cos() } else { 0.0 }
}

/// Adds the grain of `x` around `from` to `y` around `to`, reaching
/// `reach` frames to its left and right.
fn grain(x: &[f32], from: f64, y: &mut [f32], to: f64, reach: (f64, f64)) {
    let shift = from - to;
    let (whole, frac) = (shift.floor(), shift - shift.floor());
    // Frames that fall on frames are copied.
    let (whole, frac) = if frac > 1.0 - 1e-6 { (whole + 1.0, 0.0) } else { (whole, frac) };
    let weights = (frac > 1e-6).then(|| fraction(frac));
    let at = |i: i64| usize::try_from(i).ok().and_then(|i| x.get(i)).copied().unwrap_or(0.0);
    let (first, last) = ((to - reach.0).ceil() as i64, (to + reach.1).floor() as i64);
    for n in first.max(0)..=last.min(y.len() as i64 - 1) {
        let i = n + whole as i64;
        let v = match &weights {
            None => at(i),
            Some(w) => w.iter().zip(i + 1 - FRACTION as i64 / 2..).map(|(w, i)| w * at(i)).sum(),
        };
        y[n as usize] += v * bell(n as f64 - to, reach.0, reach.1) as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::super::Progress;
    use super::super::pitch::tests::{pitch_of, voice};
    use super::*;

    fn moved(x: &[Vec<f32>], how: Shift) -> Vec<Vec<f32>> {
        shift(x, 48_000, how, &Progress::new().whole()).unwrap()
    }

    fn note(hz: f32) -> f64 {
        69.0 + 12.0 * (f64::from(hz) / 440.0).log2()
    }

    fn tuning(text: &str) -> Shift {
        Shift::Tune(Tuning::parse(text).unwrap())
    }

    #[test]
    fn tunings_are_read_and_written() {
        for text in ["C major 100% 50ms", "F# minor 80% 0ms", "A# harmonic 0% 1000ms", "chromatic 100% 25ms"] {
            assert_eq!(Tuning::parse(text).unwrap().text(), text);
        }
        for (text, same) in [
            ("am", "A minor 100% 50ms"),
            ("Bb", "A# major 100% 50ms"),
            ("cb dorian 20ms", "B dorian 100% 20ms"),
            ("CHROMATIC 50%", "chromatic 50% 50ms"),
            ("e minor-pentatonic", "E minor-pentatonic 100% 50ms"),
        ] {
            assert_eq!(Tuning::parse(text).unwrap().text(), same, "{text}");
        }
        for text in ["", "H", "C D", "major", "C major minor", "Am major", "C 101%", "C 1001ms", "C -1ms", "C#b", "é"]
        {
            assert!(Tuning::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn targets_are_the_scales_notes_and_hold_between_two() {
        let t = Tuning::parse("C major").unwrap();
        assert_eq!(t.target(60.4, None), 60.0);
        assert_eq!(t.target(61.1, None), 62.0, "C# is not in it");
        assert_eq!(t.target(61.05, Some(60.0)), 60.0, "held until another is clearly nearer");
        assert_eq!(t.target(61.2, Some(60.0)), 62.0);
        assert_eq!(Tuning::parse("chromatic").unwrap().target(61.4, None), 61.0);
        assert_eq!(Tuning::parse("B major").unwrap().target(-0.1, None), -1.0, "below the first note too");
    }

    #[test]
    fn a_voice_moved_by_nothing_stays_as_it_is() {
        let mut x = vec![0.0; 5000];
        x.extend(voice(48_000, 1.0, |t| 180.0 + 40.0 * t));
        x.extend(vec![0.0; 5000]);
        let y = moved(std::slice::from_ref(&x), Shift::By(0.0));
        let off = x.iter().zip(&y[0]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4, "{off}");
        let short = vec![vec![0.1f32; 3]; 2];
        assert_eq!(moved(&short, Shift::By(5.0)), short);
        assert_eq!(moved(&[Vec::new()], Shift::By(5.0)), [Vec::new()]);
    }

    #[test]
    fn a_voice_is_tuned_to_its_scale() {
        // A3 and 39 cents, then B3 less 45.
        let x = voice(48_000, 2.0, |t| if t < 1.0 { 225.0 } else { 240.6 });
        let y = &moved(&[x], tuning("C major 100% 20ms"))[0];
        let p = pitch_of(y, 48_000);
        for (range, want) in [(20..180, 57.0), (220..380, 59.0)] {
            for &hz in &p.hz[range] {
                assert!((note(hz) - want).abs() < 0.06, "{} for {want}", note(hz));
            }
        }
    }

    #[test]
    fn half_the_strength_goes_half_way() {
        let x = voice(48_000, 1.0, |_| 225.0);
        let p = pitch_of(&moved(&[x], tuning("chromatic 50%"))[0], 48_000);
        for &hz in &p.hz[20..180] {
            assert!((note(hz) - 57.195).abs() < 0.06, "{}", note(hz));
        }
    }

    #[test]
    fn a_slow_correction_keeps_vibrato_and_a_fast_one_takes_it() {
        let vibrato = |t: f64| 225.0 * (0.4 * (std::f64::consts::TAU * 5.5 * t).sin() / 12.0).exp2();
        let x = voice(48_000, 2.0, vibrato);
        let sway = |y: &[f32]| {
            let p = pitch_of(y, 48_000);
            let notes: Vec<f64> = p.hz[40..360].iter().map(|&h| note(h)).collect();
            let mean = notes.iter().sum::<f64>() / notes.len() as f64;
            let top = notes.iter().fold(f64::MIN, |m, &v| m.max(v));
            (mean, top - notes.iter().fold(f64::MAX, |m, &v| m.min(v)))
        };
        let (mean, slow) = sway(&moved(std::slice::from_ref(&x), tuning("A major 100% 100ms"))[0]);
        assert!((mean - 57.0).abs() < 0.05 && slow > 0.65, "{mean} {slow}");
        let (mean, fast) = sway(&moved(&[x], tuning("A major 100% 0ms"))[0]);
        assert!((mean - 57.0).abs() < 0.05 && fast < 0.25, "{mean} {fast}");
    }

    /// The power of `x` from `lo` to `hi` hertz.
    fn band(x: &[f32], lo: f64, hi: f64) -> f64 {
        let n = 32_768;
        let p = crate::dsp::fft::power_spectrum(&x[4000..4000 + n]);
        let bin = |f: f64| (f * n as f64 / 48_000.0) as usize;
        p[bin(lo)..bin(hi)].iter().sum()
    }

    #[test]
    fn a_voice_moved_by_an_interval_keeps_its_formants() {
        let x = voice(48_000, 1.0, |_| 150.0);
        for semitones in [-4.0, 5.0] {
            let y = &moved(std::slice::from_ref(&x), Shift::By(semitones))[0];
            assert_eq!(y.len(), x.len());
            for &hz in &pitch_of(y, 48_000).hz[20..180] {
                assert!((note(hz) - note(150.0) - semitones).abs() < 0.08, "{semitones}: {}", note(hz));
            }
            // Each band of the spectrum about as strong as it was, which a
            // tape played faster or slower would not leave it.
            let off = |y: &[f32]| {
                let bands = [400.0, 950.0, 1600.0, 2250.0, 2950.0, 3800.0];
                let share = |x: &[f32], b: &[f64]| 10.0 * (band(x, b[0], b[1]) / band(x, 400.0, 3800.0)).log10();
                bands.windows(2).map(|b| (share(y, b) - share(&x, b)).abs()).sum::<f64>() / 5.0
            };
            let tape = crate::warp::resample::resample(&x, (semitones / 12.0f64).exp2(), 37_000);
            let (kept, lost) = (off(y), off(&tape));
            assert!(kept < 2.0 && lost > 2.5 * kept, "{semitones}: {kept} dB, a tape {lost} dB");
        }
    }

    #[test]
    fn a_high_voice_moved_gains_no_octave_below() {
        for hz in [1200.0, 1500.0f64] {
            let y = &moved(&[voice(48_000, 1.0, |_| hz)], Shift::By(2.0))[0];
            let n = 32_768;
            let p = crate::dsp::fft::power_spectrum(&y[4000..4000 + n]);
            let around = |f: f64| {
                let bin = (f * n as f64 / 48_000.0).round() as usize;
                p[bin - 8..=bin + 8].iter().sum::<f64>()
            };
            let f = hz * (2.0f64 / 12.0).exp2();
            let below = 10.0 * (around(f / 2.0) / around(f)).log10();
            assert!(below < -40.0, "{hz}: {below} dB");
        }
    }

    #[test]
    fn what_has_no_pitch_is_left_alone_and_channels_stay_together() {
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as f32 / 655_360.0
        };
        let mut x: Vec<f32> = (0..24_000).map(|_| noise()).collect();
        x.extend(voice(48_000, 1.0, |_| 225.0));
        let soft: Vec<f32> = x.iter().map(|v| 0.5 * v).collect();
        let y = moved(&[x.clone(), soft], tuning("A major"));
        let off = x[..20_000].iter().zip(&y[0]).filter(|(a, b)| (*a - *b).abs() > 1e-4).count();
        assert!(off < 1500, "{off}");
        let p = pitch_of(&y[0][24_000..], 48_000);
        assert!(p.hz[20..180].iter().all(|&hz| (note(hz) - 57.0).abs() < 0.06), "the voice is tuned");
        assert!(y[0].iter().zip(&y[1]).all(|(a, b)| (0.5 * a - b).abs() < 1e-5));
    }

    fn sine(hz: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| 0.5 * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32).collect()
    }

    /// `x`, of pitch `hz` throughout but for the values in `none`, moved by
    /// `semitones`.
    fn laid_out(x: &[f32], hz: f32, none: &[usize], semitones: f32) -> Vec<f32> {
        let mut p = Pitch { hop: 240.0, hz: vec![hz; x.len() / 240 + 1] };
        none.iter().for_each(|&i| p.hz[i] = 0.0);
        let moves = vec![semitones; p.hz.len()];
        lay_out(&[x.to_vec()], x, 48_000, &p, &moves, &Progress::new().whole()).unwrap().remove(0)
    }

    #[test]
    fn tones_that_meet_are_no_louder_there() {
        // No pitch for a moment shorter than a period, before and after which
        // the periods may be marked at the top or at the bottom of the wave.
        for k in 0..80 {
            let hz = 61.0 + k as f32 / 2.0;
            let x = sine(f64::from(hz), 12_000);
            let y = laid_out(&x, hz, &[20 + k % 8], 0.0);
            let off = x.iter().zip(&y).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(off < 1e-3, "{k}: {off}");
        }
    }

    #[test]
    fn a_tone_moved_far_down_is_moved_to_its_end() {
        // Grains two periods long, four apart: half of it is silent, however
        // it ends.
        for n in (24_000..24_960).step_by(120) {
            let y = laid_out(&sine(200.0, n), 200.0, &[], -24.0);
            let silent = y[n - 1400..n - 680].iter().filter(|v| v.abs() < 1e-6).count();
            assert!(silent > 150, "{n}: {silent}");
        }
    }

    #[test]
    fn a_long_low_tone_at_a_high_rate_stops_within_it() {
        let x = voice(192_000, 2.0, |_| 65.0);
        let p = Progress::new();
        let at = |every| marks(&x, (1000.0, 380_000.0), every, |_| 192_000.0 / 65.0, &p.whole());
        // Compared at fewer frames, the marks are as they were.
        let (fine, coarse) = (at(1).unwrap(), at(8).unwrap());
        assert!(fine.len() > 100 && fine.len() == coarse.len());
        assert!(fine.iter().zip(&coarse).all(|(a, b)| (a - b).abs() < 1.0));
        p.stop();
        assert_eq!(at(8), Err(Stopped));
    }

    #[test]
    fn it_stops_when_asked() {
        let p = Progress::new();
        p.stop();
        assert_eq!(shift(&[vec![0.0; 9000]], 48_000, Shift::By(1.0), &p.whole()), Err(Stopped));
    }
}
