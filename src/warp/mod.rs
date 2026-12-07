//! Changing a recording's length, pitch or tuning. All of it runs offline,
//! on audio held in memory, and gives new audio: nothing here runs on the
//! audio thread.
//!
//! [`stretch`] changes the length and the pitch of any material, one apart
//! from the other. [`pitch`] follows the pitch of a single voice, and
//! [`tune`] moves it, to the notes of a scale or by an interval, keeping
//! the voice's character.

pub mod fft;
pub mod pitch;
pub mod resample;
pub mod stretch;
pub mod tune;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The work was stopped before it was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// How far a piece of work has come, and whether it should stop; shared
/// with the thread doing it.
#[derive(Debug, Default)]
pub struct Progress {
    permille: AtomicU32,
    stop: AtomicBool,
}

impl Progress {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the work to stop; it ends soon after with [`Stopped`].
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// How much is done, from 0 to 1.
    pub fn done(&self) -> f32 {
        self.permille.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// The whole of the work, for the functions that do it.
    pub fn whole(&self) -> Part<'_> {
        Part { progress: self, from: 0.0, to: 1.0 }
    }
}

/// A stretch of the work a [`Progress`] follows.
#[derive(Clone, Copy, Debug)]
pub struct Part<'a> {
    progress: &'a Progress,
    from: f32,
    to: f32,
}

impl Part<'_> {
    /// The part of this one from `a` to `b` (0 to 1).
    pub fn part(&self, a: f32, b: f32) -> Self {
        let at = |x: f32| self.from + (self.to - self.from) * x;
        Self { progress: self.progress, from: at(a), to: at(b) }
    }

    /// Notes that `done` of this part's `total` steps are done; an error if
    /// the work should stop.
    pub fn at(&self, done: usize, total: usize) -> Result<(), Stopped> {
        let x = self.from + (self.to - self.from) * (done as f32 / total.max(1) as f32).min(1.0);
        self.progress.permille.store((x * 1000.0) as u32, Ordering::Relaxed);
        if self.progress.stop.load(Ordering::Relaxed) { Err(Stopped) } else { Ok(()) }
    }
}

/// The power of two nearest to `at_48k` frames of 48 kHz in time at `rate`,
/// at least 16.
fn size(rate: u32, at_48k: usize) -> usize {
    let exact = at_48k as f64 * f64::from(rate.max(1)) / 48_000.0;
    1 << exact.max(16.0).log2().round() as u32
}

/// A Hann window of `n` values, periodic.
fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos()) as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_counts_through_its_parts_and_stops() {
        let p = Progress::new();
        let half = p.whole().part(0.5, 1.0);
        assert_eq!(half.at(1, 2), Ok(()));
        assert!((p.done() - 0.75).abs() < 0.002);
        assert_eq!(half.part(0.0, 0.5).at(5, 0), Ok(()), "no steps at all");
        p.stop();
        assert_eq!(half.at(2, 2), Err(Stopped));
    }

    #[test]
    fn sizes_follow_the_rate() {
        assert_eq!(size(48_000, 4096), 4096);
        assert_eq!(size(44_100, 4096), 4096);
        assert_eq!(size(96_000, 4096), 8192);
        assert_eq!(size(192_000, 256), 1024);
        assert_eq!(size(8_000, 256), 32);
        assert_eq!(size(1, 256), 16);
    }
}
