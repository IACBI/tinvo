//! Recording from an audio input into a WAV file.
//!
//! The capture thread pushes whole frames into a wait-free ring (it never
//! blocks, allocates or touches the disk); the UI thread drains the ring
//! every frame and streams it to a 32-bit float WAV file, so nothing the
//! device delivered is altered. If the UI falls more than the ring's length
//! behind, whole frames are dropped and counted, never torn.

use crate::audio::{self, InputStream};
use crate::rt::AtomicF32;
use crate::rt::spsc::{self, Consumer, Producer};
use crate::sample::MAX_FRAMES;
use crate::wav::{FileWriter, SampleFormat};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Frames the ring holds: about 5 s at 192 kHz, 21 s at 48 kHz.
pub const RING_FRAMES: usize = 1 << 20;
/// Capture callbacks' times waiting for the UI.
const TIMES_QUEUE: usize = 1 << 14;
/// The callbacks' times kept at each end of a recording: minutes of the
/// shortest buffers, which the song's start and end need.
pub const KEPT_TIMES: usize = 1 << 16;
/// Seconds of a stream's times on either side of a place that put it on
/// the clock there: the devices' clocks drift apart over a long take.
pub const TIMES_WINDOW: f64 = 10.0;
/// Times on each side of a line [`zero_at`] fits, at least.
const MIN_HALF: usize = 32;
/// The most two clocks drift apart, as a fraction: 1000 ppm, far beyond
/// what sound devices do.
const MAX_DRIFT: f64 = 1e-3;

/// A stream's callbacks' times (the instant and the frame), the first and
/// the last [`KEPT_TIMES`] of them.
#[derive(Debug, Default)]
pub struct Times {
    head: Vec<(Instant, u64)>,
    tail: std::collections::VecDeque<(Instant, u64)>,
}

impl Times {
    pub fn push(&mut self, t: (Instant, u64)) {
        if self.head.len() < KEPT_TIMES {
            self.head.push(t);
        } else {
            if self.tail.len() == KEPT_TIMES {
                self.tail.pop_front();
            }
            self.tail.push_back(t);
        }
    }

    /// Those kept within [`TIMES_WINDOW`] seconds at `rate` of frame
    /// `frame`, or all of them if fewer than a few are.
    pub fn near(&self, frame: f64, rate: u32) -> Vec<(Instant, u64)> {
        let all = self.head.iter().chain(&self.tail).copied();
        let reach = TIMES_WINDOW * f64::from(rate);
        let near: Vec<_> = all.clone().filter(|&(_, f)| (f as f64 - frame).abs() <= reach).collect();
        if near.len() >= 8 { near } else { all.collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.head.is_empty()
    }
}

/// What the capture thread reports to the UI.
#[derive(Debug, Default)]
pub struct Meter {
    /// Highest absolute sample since last taken.
    pub peak: AtomicF32,
    /// Frames lost because the ring was full.
    pub dropped: AtomicU64,
}

/// The capture side: pushes each frame of `samples` (interleaved,
/// `channels` per frame, 1 or 2) into `tx`. Real-time safe.
pub fn capture_into(tx: &mut Producer<[f32; 2]>, meter: &Meter, samples: &[f32], channels: usize) {
    let mut peak = 0.0f32;
    let mut dropped = 0u64;
    for f in samples.chunks_exact(channels) {
        let frame = if channels == 1 { [f[0], 0.0] } else { [f[0], f[1]] };
        peak = peak.max(frame[0].abs()).max(frame[1].abs());
        if tx.push(frame).is_err() {
            dropped += 1;
        }
    }
    // NaN never compares greater, so a broken driver cannot poison the meter.
    if peak > 0.0 && peak.is_finite() {
        meter.peak.fetch_max_non_negative(peak);
    }
    if dropped > 0 {
        meter.dropped.fetch_add(dropped, Ordering::Relaxed);
    }
}

/// The writing side: takes frames out of the ring and into the file.
pub struct Sink {
    rx: Consumer<[f32; 2]>,
    writer: FileWriter,
    channels: usize,
    /// Reused between drains.
    buf: Vec<f32>,
    frames: u64,
    /// The most frames it writes: [`MAX_FRAMES`], but in tests.
    limit: u64,
}

impl Sink {
    pub fn new(rx: Consumer<[f32; 2]>, writer: FileWriter, channels: u16) -> Self {
        let channels = usize::from(channels.clamp(1, 2));
        Self { rx, writer, channels, buf: Vec::new(), frames: 0, limit: MAX_FRAMES as u64 }
    }

    /// Writes everything queued, up to the longest sample TINVO loads.
    /// Returns whether that limit has been reached.
    pub fn drain(&mut self) -> Result<bool, String> {
        self.buf.clear();
        while self.frames < self.limit {
            let Some(f) = self.rx.pop() else { break };
            self.buf.extend_from_slice(&f[..self.channels]);
            self.frames += 1;
        }
        if !self.buf.is_empty() {
            self.writer.write(&self.buf).map_err(|e| self.writer.kept_error(&e))?;
        }
        Ok(self.frames >= self.limit)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Writes what is left and completes the file, under a free name if
    /// its own was taken meanwhile (and not one `taken` says is). Returns
    /// the frames written and where. A recording's writer
    /// ([`FileWriter::keeping`]) keeps what it holds where that fails.
    pub fn finish(mut self, taken: impl Fn(&Path) -> bool) -> Result<(u64, PathBuf), String> {
        self.drain()?;
        if self.frames == 0 {
            self.writer.discard();
            return Err("nothing was recorded".into());
        }
        let (_, path) = self.writer.finish_new_except(taken)?;
        Ok((self.frames, path))
    }
}

/// A recording in progress.
pub struct Recorder {
    stream: Option<InputStream>,
    sink: Sink,
    /// When each captured buffer was handed over, and the frames the device
    /// had delivered by then, this one's included (as `tinvo loopback`
    /// notes them): the first [`KEPT_TIMES`] of them.
    times_rx: Consumer<(Instant, u64)>,
    times: Times,
    delivered: u64,
    meter: Arc<Meter>,
    path: PathBuf,
    device: String,
    sample_rate: u32,
    channels: u16,
}

/// A finished recording.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub frames: u64,
    pub sample_rate: u32,
    pub channels: u16,
    /// Frames lost to a full ring.
    pub dropped: u64,
    /// Times capture went on after losing frames the backend did not fill.
    pub gaps: u32,
}

impl Recording {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.sample_rate)
    }
}

impl Recorder {
    /// Starts capturing from the input with id `device` (`None`: the system
    /// default) into a new WAV file at `path`. The file appears only when
    /// the recording finishes.
    pub fn start(device: Option<&str>, path: &Path) -> Result<Self, String> {
        let (mut tx, rx) = spsc::channel::<[f32; 2]>(RING_FRAMES);
        let (mut times_tx, times_rx) = spsc::channel::<(Instant, u64)>(TIMES_QUEUE);
        let meter = Arc::new(Meter::default());
        let m = meter.clone();
        let stream = audio::open_input(device, move |_, channels| {
            let ch = usize::from(channels);
            let mut frames = 0u64;
            move |samples: &[f32]| {
                let now = Instant::now();
                capture_into(&mut tx, &m, samples, ch);
                frames += (samples.len() / ch) as u64;
                let _ = times_tx.push((now, frames));
            }
        })?;
        let info = stream.info().clone();
        // If the file cannot be created, dropping `stream` stops capture.
        let writer = FileWriter::create(path, info.channels, info.sample_rate, SampleFormat::Float32)?.keeping();
        Ok(Self {
            stream: Some(stream),
            sink: Sink::new(rx, writer, info.channels),
            times_rx,
            times: Times::default(),
            delivered: 0,
            meter,
            path: path.to_path_buf(),
            device: info.device,
            sample_rate: info.sample_rate,
            channels: info.channels,
        })
    }

    /// Moves captured audio to the file; call regularly (every UI frame).
    /// Returns whether the recording must stop: the device failed or the
    /// longest loadable length is reached.
    pub fn drain(&mut self) -> Result<bool, String> {
        while let Some(t) = self.times_rx.pop() {
            self.delivered = t.1;
            self.times.push(t);
        }
        let full = self.sink.drain()?;
        if let Some(e) = self.stream.as_ref().and_then(InputStream::error) {
            return Err(e);
        }
        Ok(full)
    }

    pub fn seconds(&self) -> f64 {
        self.sink.frames() as f64 / f64::from(self.sample_rate)
    }

    /// The capture callbacks' times drained so far ([`Recorder::drain`]).
    pub fn times(&self) -> &Times {
        &self.times
    }

    /// Times capture went on after losing frames the backend did not fill.
    pub fn gaps(&self) -> u32 {
        self.stream.as_ref().map_or(0, InputStream::gaps)
    }

    /// The frames the device has delivered, as far as the times drained say.
    pub fn delivered(&self) -> u64 {
        self.delivered
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Frames lost so far to a full ring.
    pub fn dropped(&self) -> u64 {
        self.meter.dropped.load(Ordering::Relaxed)
    }

    /// A recorder with no device, fed by the test: the frames it captures
    /// and the callbacks' times go in through the two queues returned.
    #[cfg(test)]
    pub(crate) fn fed(
        path: &Path,
        sample_rate: u32,
        channels: u16,
    ) -> (Self, Producer<[f32; 2]>, Producer<(Instant, u64)>) {
        let (tx, rx) = spsc::channel::<[f32; 2]>(RING_FRAMES);
        let (times_tx, times_rx) = spsc::channel::<(Instant, u64)>(TIMES_QUEUE);
        let writer = FileWriter::create(path, channels, sample_rate, SampleFormat::Float32).unwrap().keeping();
        let r = Self {
            stream: None,
            sink: Sink::new(rx, writer, channels),
            times_rx,
            times: Times::default(),
            delivered: 0,
            meter: Arc::default(),
            path: path.to_path_buf(),
            device: "test input".into(),
            sample_rate,
            channels,
        };
        (r, tx, times_tx)
    }

    /// This recorder, full once it holds `frames`.
    #[cfg(test)]
    pub(crate) fn limited(mut self, frames: u64) -> Self {
        self.sink.limit = frames;
        self
    }

    /// The input's peak since the last call.
    pub fn take_peak(&self) -> f32 {
        self.meter.peak.take()
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops capture and completes the file.
    pub fn finish(self) -> Result<Recording, String> {
        self.finish_except(|_| false)
    }

    /// [`Recorder::finish`], the file never going under a name `taken`
    /// says is taken (a project still names it, though it is gone).
    pub fn finish_except(mut self, taken: impl Fn(&Path) -> bool) -> Result<Recording, String> {
        // Joining the capture thread first means every frame it pushed is
        // in the ring when the sink drains it.
        // Read once capture has stopped: it may have lost frames up to then.
        let gaps = self.stream.take().map_or(0, InputStream::finish);
        let (frames, path) = self.sink.finish(taken)?;
        Ok(Recording {
            path,
            frames,
            sample_rate: self.sample_rate,
            channels: self.channels,
            dropped: self.meter.dropped.load(Ordering::Relaxed),
            gaps,
        })
    }
}

/// The input frame (not a whole number) on which output frame `out` comes
/// back: the output's and the input's callbacks' times put both streams on
/// one clock, as `tinvo loopback` does (`out_times` noting the frame at a
/// played buffer's start, `in_times` the frames delivered by the end of a
/// captured one), and `round_trip` seconds, as `tinvo loopback` measures
/// with those conventions, pass between them. `None` without times.
pub fn heard_at(
    out_times: &[(Instant, u64)],
    out_rate: u32,
    in_times: &[(Instant, u64)],
    in_rate: u32,
    round_trip: f64,
    out: u64,
) -> Option<f64> {
    let t0 = out_times.first()?.0;
    let out_zero = crate::loopback::stream_zero(out_times, t0, f64::from(out_rate))?;
    let in_zero = crate::loopback::stream_zero(in_times, t0, f64::from(in_rate))?;
    Some((out_zero + out as f64 / f64::from(out_rate) + round_trip - in_zero) * f64::from(in_rate))
}

/// Where frame 0 of a stream was, in seconds after `t0`, as its times
/// near frame `frame` say ([`Times::near`]): the median of each half of
/// them, by frame, gives a line through which the zero is read at `frame`,
/// so a clock drifting against the instants' moves it no further than it
/// has drifted there, even with times on one side only.
pub fn zero_at(times: &[(Instant, u64)], t0: Instant, rate: f64, frame: f64) -> Option<f64> {
    // Too few for a line to be more than the scheduler's jitter.
    if times.len() < 2 * MIN_HALF {
        return crate::loopback::stream_zero(times, t0, rate);
    }
    let mut sorted = times.to_vec();
    sorted.sort_unstable_by_key(|&(_, f)| f);
    let (a, b) = sorted.split_at(sorted.len() / 2);
    let mid = |half: &[(Instant, u64)]| {
        let mut frames: Vec<f64> = half.iter().map(|&(_, f)| f as f64).collect();
        Some((crate::loopback::median(&mut frames)?, crate::loopback::stream_zero(half, t0, rate)?))
    };
    let ((fa, za), (fb, zb)) = (mid(a)?, mid(b)?);
    // A drift beyond what clocks do is jitter, not drift: the median then.
    let drift = (zb - za) / (fb - fa) * rate;
    // Not a number (no drift to read) counts as beyond it too.
    if fb - fa < 1.0 || drift.is_nan() || drift.abs() > MAX_DRIFT {
        return crate::loopback::stream_zero(times, t0, rate);
    }
    Some(za + (zb - za) * (frame - fa) / (fb - fa))
}

/// [`heard_at`] with each stream's clock read where it matters: the
/// output's at `out`, the input's where it comes back, each from its times
/// within [`TIMES_WINDOW`] there ([`zero_at`]).
pub fn heard_near(
    out_times: &Times,
    out_rate: u32,
    in_times: &Times,
    in_rate: u32,
    round_trip: f64,
    out: u64,
) -> Option<f64> {
    let outs = out_times.near(out as f64, out_rate);
    let t0 = outs.first()?.0;
    let (orate, irate) = (f64::from(out_rate), f64::from(in_rate));
    let out_zero = zero_at(&outs, t0, orate, out as f64)?;
    let heard = |in_zero: f64| (out_zero + out as f64 / orate + round_trip - in_zero) * irate;
    // Where it comes back, roughly, then exactly by the input's clock there.
    let first = heard(crate::loopback::stream_zero(&in_times.near(0.0, in_rate), t0, irate)?);
    let ins = in_times.near(first, in_rate);
    let near = heard(zero_at(&ins, t0, irate, first)?);
    Some(heard(zero_at(&ins, t0, irate, near)?))
}

/// The first `<dir>/<stem>-<take>-NN.wav` that does not exist yet.
pub fn next_take_path(dir: &Path, stem: &str, take: &str) -> PathBuf {
    next_take_path_except(dir, stem, take, |_| false)
}

/// [`next_take_path`], passing over the paths `taken` says are taken
/// (a project still names them, though their files are gone).
pub fn next_take_path_except(dir: &Path, stem: &str, take: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    // Short enough that the name fits where a project's does (255 bytes on
    // most file systems), whatever the project and track are called.
    let clean = |s: &str, most: usize| -> String {
        let mut c = String::new();
        for ch in s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }) {
            if c.len() + ch.len_utf8() > most {
                break;
            }
            c.push(ch);
        }
        if c.is_empty() { "take".into() } else { c }
    };
    let (stem, take) = (clean(stem, 96), clean(take, 48));
    (1..)
        .map(|n| dir.join(format!("{stem}-{take}-{n:02}.wav")))
        .find(|p| !p.exists() && !taken(p))
        .expect("some take number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tinvo-rec-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn frames_go_through_the_ring_into_a_float_wav_intact() {
        let dir = temp_dir("intact");
        let path = dir.join("take.wav");
        for channels in [1u16, 2] {
            let (mut tx, rx) = spsc::channel(64);
            let meter = Meter::default();
            let mut sink =
                Sink::new(rx, FileWriter::create(&path, channels, 44_100, SampleFormat::Float32).unwrap(), channels);
            let ch = usize::from(channels);
            let signal: Vec<f32> = (0..1000 * ch).map(|i| ((i as f32) * 0.37).sin() * 0.9).collect();
            // Small device buffers, drained between them like UI frames.
            for chunk in signal.chunks(30 * ch) {
                capture_into(&mut tx, &meter, chunk, ch);
                sink.drain().unwrap();
            }
            assert_eq!(meter.dropped.load(Ordering::Relaxed), 0);
            assert!((meter.peak.take() - signal.iter().fold(0.0f32, |m, x| m.max(x.abs()))).abs() < 1e-9);
            let (frames, wrote) = sink.finish(|_| false).unwrap();
            assert_eq!(frames, 1000);
            // The second take finds the first one's file there and goes
            // beside it.
            assert_eq!(wrote, if channels == 1 { path.clone() } else { dir.join("take-2.wav") });
            let back = crate::wav::decode(&std::fs::read(&wrote).unwrap()).unwrap();
            assert_eq!((back.channels, back.sample_rate), (channels, 44_100));
            assert_eq!(back.samples, signal, "float WAV keeps every sample exactly");
        }
        assert_eq!(crate::wav::decode(&std::fs::read(&path).unwrap()).unwrap().channels, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_full_ring_drops_whole_frames_and_counts_them() {
        let (mut tx, mut rx) = spsc::channel::<[f32; 2]>(8);
        let meter = Meter::default();
        let stereo: Vec<f32> = (0..20).map(|i| i as f32).collect(); // 10 frames
        capture_into(&mut tx, &meter, &stereo, 2);
        assert_eq!(meter.dropped.load(Ordering::Relaxed), 2);
        let got: Vec<[f32; 2]> = std::iter::from_fn(|| rx.pop()).collect();
        assert_eq!(got.len(), 8);
        assert!(got.iter().enumerate().all(|(i, f)| *f == [2.0 * i as f32, 2.0 * i as f32 + 1.0]), "{got:?}");
        // Non-finite input does not reach the meter.
        capture_into(&mut tx, &meter, &[f32::NAN, f32::INFINITY], 2);
        meter.peak.take();
        capture_into(&mut tx, &meter, &[f32::NAN, 0.0], 2);
        assert_eq!(meter.peak.take(), 0.0);
    }

    #[test]
    fn an_empty_recording_leaves_no_file() {
        let dir = temp_dir("empty");
        let path = dir.join("none.wav");
        let (_tx, rx) = spsc::channel::<[f32; 2]>(8);
        let sink = Sink::new(rx, FileWriter::create(&path, 2, 48_000, SampleFormat::Float32).unwrap(), 2);
        assert!(sink.finish(|_| false).unwrap_err().contains("nothing"));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no file and no temporary left");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_output_frame_is_heard_on_the_input_frame_the_clocks_and_round_trip_say() {
        // Output buffers of 480 frames at 48 kHz from t0; input buffers of
        // 441 at 44.1 kHz from 3 ms later, noted at their end.
        let t0 = Instant::now();
        let at = |s: f64| t0 + std::time::Duration::from_secs_f64(s);
        let out: Vec<_> = (0..100u64).map(|k| (at(k as f64 * 0.01), k * 480)).collect();
        let input: Vec<_> = (0..100u64).map(|j| (at(0.003 + (j + 1) as f64 * 0.01), (j + 1) * 441)).collect();
        // Output frame 96 000 leaves at 2 s, comes back 7.5 ms later, 2.0045 s
        // after the input's frame 0.
        let f = heard_at(&out, 48_000, &input, 44_100, 0.0075, 96_000).unwrap();
        assert!((f - 2.0045 * 44_100.0).abs() < 1e-6, "{f}");
        assert_eq!(heard_at(&[], 48_000, &input, 44_100, 0.0, 0), None);
    }

    #[test]
    fn times_near_a_place_put_it_on_the_clock_through_drift() {
        // Over 100 s the input's clock runs 100 ppm fast: 10 ms by the end.
        let t0 = Instant::now();
        let at = |s: f64| t0 + std::time::Duration::from_secs_f64(s);
        let (mut out, mut input) = (Times::default(), Times::default());
        for k in 0..10_000u64 {
            out.push((at(k as f64 * 0.01), k * 480));
            input.push((at(0.003 + (k + 1) as f64 * 0.01 * (1.0 - 1e-4)), (k + 1) * 480));
        }
        assert_eq!(out.head.len() + out.tail.len(), 10_000);
        // Frame 4 800 000 leaves at 100 s; the input's frame 0 was at 3 ms,
        // and it reaches 100 s by frame (100 - 0.003) / (1 - 1e-4) s.
        let f = heard_near(&out, 48_000, &input, 48_000, 0.0, 4_800_000).unwrap();
        let want = (100.0 - 0.003) / (1.0 - 1e-4) * 48_000.0;
        assert!((f - want).abs() < 2.0, "{f} against {want}");
        // Without windows, the input's zero comes from the whole take.
        let whole = heard_at(&out.near(0.0, 1).to_vec(), 48_000, &input.near(0.0, 1), 48_000, 0.0, 4_800_000).unwrap();
        assert!((whole - want).abs() > 100.0, "{whole}");
    }

    #[test]
    fn a_few_late_callbacks_are_not_taken_for_drift() {
        // Eight callbacks 10 ms apart, the last four 4 ms late.
        let t0 = Instant::now();
        let times: Vec<_> = (0..8u64)
            .map(|k| {
                (t0 + std::time::Duration::from_secs_f64(k as f64 * 0.01 + if k >= 4 { 0.004 } else { 0.0 }), k * 480)
            })
            .collect();
        let z = zero_at(&times, t0, 48_000.0, 0.0).unwrap();
        assert!(z.abs() < 0.0021, "{z}");
        // Many, the last 40 % late by a jump: a slope no clock has, so the
        // median of them all.
        let late = |k: u64| if k >= 120 { 0.004 } else { 0.0 };
        let times: Vec<_> = (0..200u64)
            .map(|k| (t0 + std::time::Duration::from_secs_f64(k as f64 * 0.01 + late(k)), k * 480))
            .collect();
        let z = zero_at(&times, t0, 48_000.0, 0.0).unwrap();
        assert!(z.abs() < 1e-9, "{z}");
    }

    #[test]
    fn take_paths_are_clean_and_unused() {
        let dir = temp_dir("names");
        let first = next_take_path(&dir, "my song", "Vox/1");
        assert_eq!(first, dir.join("my_song-Vox_1-01.wav"));
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(next_take_path(&dir, "my song", "Vox/1"), dir.join("my_song-Vox_1-02.wav"));
        assert_eq!(next_take_path(&dir, "", ""), dir.join("take-take-01.wav"));
        // A long project and track name still make a name a file can have.
        let long = next_take_path(&dir, &"é".repeat(200), &"v".repeat(64));
        assert!(long.file_name().unwrap().len() <= 160, "{long:?}");
        std::fs::write(&long, b"x").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_recording_is_never_deleted_where_it_cannot_be_put_in_place() {
        let dir = temp_dir("kept");
        let path = dir.join("take.wav");
        let tmp_files = || -> Vec<PathBuf> {
            std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p != &path).collect()
        };
        // Every name taken: the audio stays in its temporary file, named.
        let (mut tx, rx) = spsc::channel(64);
        let w = FileWriter::create(&path, 1, 48_000, SampleFormat::Float32).unwrap().keeping();
        let sink = Sink::new(rx, w, 1);
        for _ in 0..10 {
            tx.push([0.5, 0.0]).unwrap();
        }
        let e = sink.finish(|_| true).unwrap_err();
        let kept = tmp_files();
        assert_eq!(kept.len(), 1);
        assert!(e.contains("what was recorded is kept in"), "{e}");
        assert_eq!(crate::wav::decode(&std::fs::read(&kept[0]).unwrap()).unwrap().samples, vec![0.5; 10]);
        std::fs::remove_file(&kept[0]).unwrap();
        // Dropped unfinished, as when the input fails: a whole WAV file.
        let mut w = FileWriter::create(&path, 1, 48_000, SampleFormat::Float32).unwrap().keeping();
        w.write(&[0.25; 7]).unwrap();
        drop(w);
        let kept = tmp_files();
        assert_eq!(crate::wav::decode(&std::fs::read(&kept[0]).unwrap()).unwrap().samples, vec![0.25; 7]);
        std::fs::remove_file(&kept[0]).unwrap();
        // A name the project still gives a file gone is passed over.
        std::fs::write(&path, b"theirs").unwrap();
        let (mut tx, rx) = spsc::channel(64);
        let w = FileWriter::create(&path, 1, 48_000, SampleFormat::Float32).unwrap().keeping();
        let sink = Sink::new(rx, w, 1);
        tx.push([0.5, 0.0]).unwrap();
        let (_, to) = sink.finish(|p| p == dir.join("take-2.wav")).unwrap();
        assert_eq!(to, dir.join("take-3.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Records briefly from this machine's default input. Skipped where it
    /// cannot be opened, unless `TINVO_REQUIRE_INPUT` is set (CI sets it
    /// where it installs an input): a listing cannot tell, since ALSA lists
    /// `default` with no card behind it.
    #[test]
    fn records_from_the_default_input_if_there_is_one() {
        let _alone = crate::audio::devices_to_myself();
        let dir = temp_dir("device");
        let path = dir.join("device.wav");
        let opened = std::time::Instant::now();
        let mut r = match Recorder::start(None, &path) {
            Ok(r) => r,
            Err(e) if std::env::var_os("TINVO_REQUIRE_INPUT").is_some() => {
                panic!("TINVO_REQUIRE_INPUT is set but recording from the default input failed: {e}")
            }
            Err(e) => {
                eprintln!("no input to record from ({e}); skipping");
                let _ = std::fs::remove_dir_all(&dir);
                return;
            }
        };
        let begin = std::time::Instant::now();
        while begin.elapsed() < std::time::Duration::from_millis(500) {
            assert!(!r.drain().unwrap());
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        let rec = r.finish().unwrap();
        // At least most of the half second, and no more than the device was
        // open, give or take its buffering: a busy machine can take longer
        // than asked to stop it.
        let open = opened.elapsed().as_secs_f64();
        assert!(rec.seconds() > 0.3 && rec.seconds() < open + 0.15, "{rec:?} in {open:.3} s");
        assert_eq!(rec.dropped, 0);
        let back = crate::wav::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(back.samples.len() as u64, rec.frames * u64::from(rec.channels));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
