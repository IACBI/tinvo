//! The tempo of a key tapped on the beat.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A tap this long after the one before starts over.
const PAUSE: Duration = Duration::from_secs(2);
/// Keys closer together than this are one held down, repeating, or one that
/// bounced: half the time between beats at the fastest tempo.
const REPEAT: Duration = Duration::from_millis(100);
/// The taps the tempo comes from: the last ones, so it follows a change.
const KEPT: usize = 9;
/// The taps it takes. A key held down cannot be told from two taps until it
/// repeats again, and two taps are one interval, with nothing to average.
pub const LEAST: usize = 3;

/// A run of taps.
#[derive(Clone, Debug, Default)]
pub struct Taps {
    times: VecDeque<Instant>,
    count: usize,
    /// The key last came then, a tap or a repeat.
    last: Option<Instant>,
    /// It is being held down.
    held: bool,
}

impl Taps {
    /// Takes in the key at `now`. Returns whether it is a tap: one repeating
    /// is not, and takes back the tap its first repeat passed for.
    pub fn tap(&mut self, now: Instant) -> bool {
        let since = |t: Option<&Instant>| t.map(|&t| now.saturating_duration_since(t));
        let repeats = since(self.last.as_ref()).is_some_and(|gap| gap < REPEAT);
        self.last = Some(now);
        if repeats {
            if !self.held {
                self.times.pop_back();
                self.count = self.count.saturating_sub(1);
            }
            self.held = true;
            return false;
        }
        self.held = false;
        if since(self.times.back()).is_none_or(|gap| gap >= PAUSE) {
            self.times.clear();
            self.count = 0;
        }
        if self.times.len() == KEPT {
            self.times.pop_front();
        }
        self.times.push_back(now);
        self.count += 1;
        true
    }

    /// The taps of the run so far.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The tempo they give in BPM, once there are [`LEAST`]: whole, as taps
    /// by hand are no closer than that. It is the mean of the intervals
    /// near their median, so a tap missed or doubled does not count.
    pub fn tempo(&self) -> Option<f32> {
        if self.count < LEAST {
            return None;
        }
        let pairs = self.times.iter().zip(self.times.iter().skip(1));
        let mut gaps: Vec<f64> = pairs.map(|(a, b)| b.duration_since(*a).as_secs_f64()).collect();
        gaps.sort_by(f64::total_cmp);
        // The lower middle one: a tap missed is likelier than one too many.
        let middle = *gaps.get(gaps.len().checked_sub(1)? / 2)?;
        gaps.retain(|g| (g - middle).abs() <= 0.2 * middle);
        Some((60.0 * gaps.len() as f64 / gaps.iter().sum::<f64>()).round() as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tempo and the count after taps at these milliseconds.
    fn after(times: &[u64]) -> (Option<f32>, usize) {
        let (start, mut taps) = (Instant::now(), Taps::default());
        for &ms in times {
            taps.tap(start + Duration::from_millis(ms));
        }
        (taps.tempo(), taps.count())
    }

    #[test]
    fn the_third_tap_gives_the_tempo() {
        assert_eq!(after(&[0]), (None, 1));
        assert_eq!(after(&[0, 500]), (None, 2));
        assert_eq!(after(&[0, 500, 1000]), (Some(120.0), 3));
        assert_eq!(after(&[0, 1900, 3800]), (Some(32.0), 3));
        assert_eq!(after(&[0, 120, 240]), (Some(500.0), 3), "the edit keeps it to the fastest tempo");
    }

    #[test]
    fn uneven_taps_average_to_whole_beats() {
        // 128 BPM is 468.75 ms a beat; each tap up to 18 ms off.
        let off = [4, -15, 12, 18, -9, 0, -18, 7, 11, -4, 15];
        let at = |(i, off): (usize, &i32)| (100.0 + 468.75 * i as f64) as u64 + (20 + off) as u64;
        let taps: Vec<u64> = off.iter().enumerate().map(at).collect();
        for n in 6..=taps.len() {
            let (tempo, count) = after(&taps[..n]);
            assert!((tempo.unwrap() - 128.0).abs() <= 2.0, "{n}: {tempo:?}");
            assert_eq!((count, tempo.unwrap().fract()), (n, 0.0));
        }
    }

    #[test]
    fn a_tap_missed_or_doubled_does_not_count() {
        assert_eq!(after(&[0, 500, 1000, 2000, 2500]).0, Some(120.0));
        assert_eq!(after(&[0, 500, 1500]).0, Some(120.0));
        assert_eq!(after(&[0, 500, 1000, 1200, 1500, 2000]).0, Some(120.0));
    }

    #[test]
    fn a_pause_starts_over_and_the_last_taps_decide() {
        assert_eq!(after(&[0, 500, 1000, 3000]), (None, 1));
        assert_eq!(after(&[0, 500, 1000, 3000, 3600, 4200]), (Some(100.0), 3));
        // Ten beats at 120, then eight at 150: only those are left.
        let mut taps: Vec<u64> = (0..10).map(|i| i * 500).collect();
        taps.extend((1..=8).map(|i| 4500 + i * 400));
        assert_eq!(after(&taps), (Some(150.0), 18));
    }

    #[test]
    fn a_key_held_down_is_one_tap() {
        // Repeating after half a second, 30 times a second.
        let held: Vec<u64> = std::iter::once(0).chain((0..40).map(|i| 500 + i * 33)).collect();
        for n in 3..=held.len() {
            assert_eq!(after(&held[..n]), (None, 1), "{n}");
        }
        // In a run, it takes back what it first passed for.
        assert_eq!(after(&[0, 600, 1200, 1700]).1, 4);
        assert_eq!(after(&[0, 600, 1200, 1700, 1733, 1766]), (Some(100.0), 3));
        assert_eq!(after(&[0, 600, 1200, 1450, 1483, 1800]), (Some(100.0), 4), "let go, and on with the beat");
    }
}
