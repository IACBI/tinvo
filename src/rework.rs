//! Reworking a clip: the part of its file it plays made longer or shorter,
//! higher or lower, or in tune ([`crate::warp`]), as a new WAV file. The
//! clip's own file is left as it is.
//!
//! The work runs on a thread of its own ([`Job`]), which leaves the new file
//! under its temporary name; the editor puts it in place.

use crate::clip::{ClipAudio, ClipData};
use crate::clipview::{self, Timeline};
use crate::engine::transport::PULSES_PER_BEAT;
use crate::sample::MAX_FRAMES;
use crate::stream::BLOCK;
use crate::warp::stretch::{self, MAX_SEMITONES, RATIOS};
use crate::warp::tune::{self, Shift, Tuning};
use crate::warp::{Part, Progress, Stopped};
use crate::wav::{FileWriter, SampleFormat};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

/// Seconds of the file on each side of the clip that are reworked too, so
/// its ends can still be moved out that far.
pub const HANDLE_SECONDS: u64 = 1;

/// What is done to a clip's audio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Work {
    /// That many times as long.
    Stretch(f64),
    Transpose(Interval),
    Tune(Tuning),
}

impl Work {
    /// What its file is named after, and what is said of it once done.
    pub fn done(&self) -> &'static str {
        match self {
            Work::Stretch(_) => "stretched",
            Work::Transpose(_) => "transposed",
            Work::Tune(_) => "tuned",
        }
    }

    /// While it goes on.
    pub fn doing(&self) -> &'static str {
        match self {
            Work::Stretch(_) => "STRETCH",
            Work::Transpose(_) => "TRANSPOSE",
            Work::Tune(_) => "TUNE",
        }
    }

    /// Its undo step.
    pub fn step(&self) -> &'static str {
        match self {
            Work::Stretch(_) => "stretch clip",
            Work::Transpose(_) => "transpose clip",
            Work::Tune(_) => "tune clip",
        }
    }

    /// How many times as long it makes a clip.
    pub fn ratio(&self) -> f64 {
        if let Work::Stretch(r) = self { *r } else { 1.0 }
    }

    /// How many times what comes of it is held on the way there.
    fn held(&self) -> f64 {
        match self {
            Work::Transpose(i) if !i.voice => (i.semitones / 12.0).exp2().max(1.0),
            _ => 1.0,
        }
    }

    /// Does it to `x`, whose frames `exact` stay exactly in time.
    fn run(
        &self,
        x: &[Vec<f32>],
        rate: u32,
        exact: &[usize],
        out: usize,
        part: &Part,
    ) -> Result<Vec<Vec<f32>>, Stopped> {
        match *self {
            Work::Stretch(ratio) => stretch::stretch(x, rate, (ratio, 0.0), exact, out, part),
            Work::Transpose(i) if i.voice => tune::shift(x, rate, Shift::By(i.semitones), part),
            Work::Transpose(i) => stretch::stretch(x, rate, (1.0, i.semitones), exact, out, part),
            Work::Tune(t) => tune::shift(x, rate, Shift::Tune(t), part),
        }
    }
}

/// How far a clip's pitch is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub semitones: f64,
    /// It is one voice, whose character stays.
    pub voice: bool,
}

impl Interval {
    /// Reads semitones (`+3`, `-0.5`), with `voice` or not.
    pub fn parse(text: &str) -> Result<Self, String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let (number, voice) = match words[..] {
            [n] => (n, false),
            [n, v] | [v, n] if v.eq_ignore_ascii_case("voice") => (n, true),
            _ => return Err("give semitones, as in +3, -0.5 or 2 voice".into()),
        };
        let n = number.parse::<f64>().ok().filter(|n| n.is_finite());
        let semitones = n.ok_or_else(|| format!("{number} is no number of semitones"))?;
        if semitones == 0.0 || semitones.abs() > MAX_SEMITONES {
            return Err(format!("a clip moves up to {MAX_SEMITONES} semitones up or down"));
        }
        Ok(Self { semitones, voice })
    }
}

/// How long a clip is made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    /// Quarter notes of the song.
    Beats(f64),
    /// As long as the song takes for the beats it holds at this tempo.
    Tempo(f64),
    /// So many times its length.
    Times(f64),
}

impl Length {
    /// Reads `8` (beats), `96bpm` or `110%`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().to_ascii_lowercase();
        let number = |s: &str| {
            let n = s.trim().parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0);
            n.ok_or_else(|| "give a length in beats (8), its own tempo (96bpm) or a percentage (110%)".to_string())
        };
        if let Some(n) = text.strip_suffix("bpm") {
            Ok(Length::Tempo(number(n)?))
        } else if let Some(n) = text.strip_suffix('%') {
            Ok(Length::Times(number(n)? / 100.0))
        } else {
            Ok(Length::Beats(number(&text)?))
        }
    }

    /// How many times as long that makes clip `c`, which plays `a`.
    pub fn ratio(self, tl: &Timeline, c: &ClipData, a: &ClipAudio) -> Result<f64, String> {
        let seconds = clipview::played(c, a) as f64 / f64::from(a.sample_rate());
        if seconds <= 0.0 {
            return Err("the clip plays nothing of its file".into());
        }
        let beats = match self {
            Length::Times(times) => return checked_ratio(times),
            Length::Beats(beats) => beats,
            Length::Tempo(bpm) => seconds * bpm / 60.0,
        };
        let start = tl.seconds(usize::from(c.entry), f64::from(c.pulse));
        let end = tl.seconds_at(tl.pulses_at(start) + beats * f64::from(PULSES_PER_BEAT));
        checked_ratio((end - start) / seconds)
    }
}

/// `ratio`, unless a length cannot change by that much.
pub fn checked_ratio(ratio: f64) -> Result<f64, String> {
    if RATIOS.contains(&ratio) {
        return Ok(ratio);
    }
    let (least, most) = (100.0 * RATIOS.start(), 100.0 * RATIOS.end());
    Err(format!("that is {:.0}% of its length, and {least}% to {most}% is possible", 100.0 * ratio))
}

/// How many beats of the song clip `c`, which plays `a`, lasts.
pub fn beats(tl: &Timeline, c: &ClipData, a: &ClipAudio) -> f64 {
    let start = tl.seconds(usize::from(c.entry), f64::from(c.pulse));
    let end = start + clipview::played(c, a) as f64 / f64::from(a.sample_rate());
    (tl.pulses_at(end) - tl.pulses_at(start)) / f64::from(PULSES_PER_BEAT)
}

/// What to rework: `len` frames of `audio` from `start`, for a new file at
/// `to`.
#[derive(Clone, Debug)]
pub struct Order {
    pub audio: Arc<ClipAudio>,
    pub start: u64,
    pub len: u64,
    pub work: Work,
    pub to: PathBuf,
}

/// A reworked clip: its file, not yet in place, and the frames of it that
/// are the clip.
pub struct Made {
    pub writer: FileWriter,
    pub start: u64,
    pub len: u64,
}

/// Why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    Stopped,
    Why(String),
}

impl From<Stopped> for Failure {
    fn from(_: Stopped) -> Self {
        Failure::Stopped
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Failure::Why(why)
    }
}

/// Does what `order` says.
pub fn run(order: &Order, progress: &Progress) -> Result<Made, Failure> {
    let part = progress.whole();
    let (audio, rate) = (&order.audio, order.audio.sample_rate());
    let frames = audio.frames() as u64;
    let (start, end) = (order.start.min(frames), order.start.saturating_add(order.len).min(frames));
    if start >= end {
        return Err(Failure::Why("the clip plays nothing of its file".into()));
    }
    let handle = HANDLE_SECONDS * u64::from(rate);
    let (from, to) = (start.saturating_sub(handle), (end + handle).min(frames));
    let ratio = order.work.ratio();
    let scaled = |n: u64| (n as f64 * ratio).round() as u64;
    let (head, len, tail) = (scaled(start - from), scaled(end - start).max(1), scaled(to - end));
    let out = head + len + tail;
    let held = order.work.held();
    if ((to - from) as f64).max(out as f64 * held) > MAX_FRAMES as f64 {
        let minutes = MAX_FRAMES as f64 / held / f64::from(rate) / 60.0;
        return Err(Failure::Why(format!("it is longer than the {minutes:.1} minutes that can be: split it first")));
    }
    // A folder it cannot be written to is found before the work.
    let mut writer = FileWriter::create(&order.to, audio.channels() as u16, rate, SampleFormat::Float32)?;
    let x = read(audio, from, to, &part.part(0.0, 0.03))?;
    let exact = [(start - from) as usize, (end - from) as usize];
    let y = order.work.run(&x, rate, &exact, out as usize, &part.part(0.03, 0.95))?;
    drop(x);
    let mut block = Vec::with_capacity(BLOCK * y.len());
    for first in (0..out as usize).step_by(BLOCK) {
        part.part(0.95, 1.0).at(first, out as usize)?;
        block.clear();
        for i in first..(first + BLOCK).min(out as usize) {
            block.extend(y.iter().map(|y| y[i]));
        }
        writer.write(&block)?;
    }
    Ok(Made { writer, start: head, len })
}

/// Frames `from` to `to` of `audio`, a channel at a time.
fn read(audio: &ClipAudio, from: u64, to: u64, part: &Part) -> Result<Vec<Vec<f32>>, Failure> {
    let total = (to - from) as usize;
    let mut x = vec![Vec::with_capacity(total); audio.channels()];
    let mut block = vec![0.0; BLOCK * audio.channels()];
    for first in (0..total).step_by(BLOCK) {
        part.at(first, total)?;
        let n = BLOCK.min(total - first);
        audio.copy(from + first as u64, n, &mut block, BLOCK)?;
        for (x, block) in x.iter_mut().zip(block.chunks_exact(BLOCK)) {
            x.extend_from_slice(&block[..n]);
        }
    }
    Ok(x)
}

/// An order being worked on.
pub struct Job {
    progress: Arc<Progress>,
    thread: Option<JoinHandle<Result<Made, Failure>>>,
}

impl Job {
    pub fn start(order: Order) -> Result<Self, String> {
        let progress = Arc::new(Progress::new());
        let shared = Arc::clone(&progress);
        let thread = std::thread::Builder::new().name("clip rework".into()).spawn(move || run(&order, &shared));
        Ok(Self { progress, thread: Some(thread.map_err(|e| e.to_string())?) })
    }

    /// How much is done, from 0 to 1.
    pub fn done(&self) -> f32 {
        self.progress.done()
    }

    /// Asks it to end; [`Job::finish`] soon gives [`Failure::Stopped`].
    pub fn stop(&self) {
        self.progress.stop();
    }

    pub fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// What came of it, waiting until it ends.
    pub fn finish(mut self) -> Result<Made, Failure> {
        match self.thread.take().map(JoinHandle::join) {
            Some(Ok(made)) => made,
            _ => Err(Failure::Why("the work failed".into())),
        }
    }
}

/// Stops the work and waits for it, so its temporary file is gone.
impl Drop for Job {
    fn drop(&mut self) {
        self.progress.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Project;
    use crate::stream::Streamer;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tinvo-rework-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ramp(n: usize) -> Vec<f32> {
        (0..n).map(|i| i as f32 / n as f32).collect()
    }

    #[test]
    fn lengths_and_intervals_are_read() {
        assert_eq!(Length::parse(" 8 "), Ok(Length::Beats(8.0)));
        assert_eq!(Length::parse("96.5 BPM"), Ok(Length::Tempo(96.5)));
        assert_eq!(Length::parse("110%"), Ok(Length::Times(1.1)));
        for bad in ["", "x", "-4", "0", "nan", "inf%", "bpm", "4 beats"] {
            assert!(Length::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Interval::parse("+3"), Ok(Interval { semitones: 3.0, voice: false }));
        assert_eq!(Interval::parse("voice -0.5"), Ok(Interval { semitones: -0.5, voice: true }));
        assert_eq!(Interval::parse("2 Voice"), Ok(Interval { semitones: 2.0, voice: true }));
        for bad in ["", "0", "25", "-24.1", "voice", "3 loud", "NaN", "1 2 voice"] {
            assert!(Interval::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lengths_follow_the_songs_tempo() {
        let mut p = Project::new();
        p.song = vec![0, 0];
        p.tempo = 120.0;
        // Two seconds, a beat into the song: four beats.
        let a = ClipAudio::new(vec![ramp(96_000)], 48_000).unwrap();
        let c = ClipData::new("a.wav".into(), 0, 24, 96_000);
        let tl = Timeline::new(&p, 6);
        assert!((beats(&tl, &c, &a) - 4.0).abs() < 1e-6);
        let ratio = |l: Length, tl: &Timeline| l.ratio(tl, &c, &a).unwrap();
        assert!((ratio(Length::Beats(6.0), &tl) - 1.5).abs() < 1e-6);
        // Played at 90, it holds three beats, which take 1.5 s at 120.
        assert!((ratio(Length::Tempo(90.0), &tl) - 0.75).abs() < 1e-6);
        assert_eq!(ratio(Length::Times(1.1), &tl), 1.1);
        // Into an entry at half the tempo: three beats at 120, two at 60.
        p.tempo_points[1] = Some(60.0);
        let slow = Timeline::new(&p, 6);
        let got = ratio(Length::Beats(5.0), &slow);
        let want = (slow.seconds_at(24.0 * 6.0) - slow.seconds_at(24.0)) / 2.0;
        assert!((got - want).abs() < 1e-6 && got > 1.5, "{got} {want}");
        assert!(Length::Beats(400.0).ratio(&tl, &c, &a).is_err());
        assert!(Length::Times(0.2).ratio(&tl, &c, &a).is_err());
    }

    #[test]
    fn a_rework_holds_the_clip_and_a_second_around_it() {
        let dir = folder("handles");
        let audio = Arc::new(ClipAudio::new(vec![ramp(240_000), ramp(240_000)], 48_000).unwrap());
        for (start, len, ratio, want) in [
            // From the start: a second only after it.
            (0, 48_000, 1.5, (0, 72_000, 144_000)),
            (96_000, 48_000, 0.5, (24_000, 24_000, 72_000)),
            (12_345, 227_655, 1.1, (13_580, 250_421, 264_001)),
            // Past the file's end, what there is.
            (192_000, 96_000, 1.0, (48_000, 48_000, 96_000)),
        ] {
            let order = Order { audio: audio.clone(), start, len, work: Work::Stretch(ratio), to: dir.join("out.wav") };
            let made = run(&order, &Progress::new()).unwrap();
            assert_eq!((made.start, made.len, made.writer.frames()), want, "{start} {len} {ratio}");
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "what is dropped leaves nothing");
        let order = Order { audio, start: 240_000, len: 5, work: Work::Stretch(2.0), to: dir.join("out.wav") };
        assert!(matches!(run(&order, &Progress::new()), Err(Failure::Why(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hit_before_the_clip_leaves_its_start_and_its_hits_in_time() {
        let dir = folder("start");
        // Clicks 10 ms before the clip, and half a second into it.
        let mut x = vec![0.0f32; 144_000];
        for at in [47_520, 72_000] {
            for (i, v) in x[at..at + 200].iter_mut().enumerate() {
                *v = if i % 2 == 0 { 0.8 } else { -0.8 } * (-(i as f32) / 40.0).exp();
            }
        }
        let audio = Arc::new(ClipAudio::new(vec![x], 48_000).unwrap());
        for ratio in [0.5, 2.0, 4.0] {
            let to = dir.join("out.wav");
            let order = Order { audio: audio.clone(), start: 48_000, len: 48_000, work: Work::Stretch(ratio), to };
            let made = run(&order, &Progress::new()).unwrap();
            let start = made.start as usize;
            let (_, path) = made.writer.finish_new().unwrap();
            let y = crate::wav::decode(&std::fs::read(&path).unwrap()).unwrap().samples;
            std::fs::remove_file(&path).unwrap();
            assert_eq!(start, (48_000.0 * ratio) as usize);
            let loud = |from: usize, to: usize| y[from..to].iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let hit = start + (24_000.0 * ratio) as usize;
            assert!(loud(hit - 96, hit + 200) > 0.4, "{ratio}: {}", loud(hit - 96, hit + 200));
            assert!(loud(start, hit - 480) < 0.05, "{ratio}: {}", loud(start, hit - 480));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_voice_is_transposed_as_one() {
        let dir = folder("voice");
        let x = crate::warp::pitch::tests::voice(48_000, 0.5, |_| 150.0);
        let audio = Arc::new(ClipAudio::new(vec![x.clone()], 48_000).unwrap());
        let mut made = Vec::new();
        for voice in [false, true] {
            let work = Work::Transpose(Interval { semitones: 5.0, voice });
            let order = Order { audio: audio.clone(), start: 0, len: 24_000, work, to: dir.join("out.wav") };
            let (_, path) = run(&order, &Progress::new()).unwrap().writer.finish_new().unwrap();
            made.push(crate::wav::decode(&std::fs::read(&path).unwrap()).unwrap().samples);
        }
        let want = tune::shift(&[x], 48_000, Shift::By(5.0), &Progress::new().whole()).unwrap();
        assert!(made[1] == want[0] && made[0] != want[0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_held_on_the_way_is_bounded_too() {
        let audio = Arc::new(ClipAudio::new(vec![vec![0.0; MAX_FRAMES / 4 + 100]], 48_000).unwrap());
        let len = audio.frames() as u64;
        let up = Work::Transpose(Interval { semitones: 24.0, voice: false });
        let to = std::env::temp_dir().join("tinvo-none").join("out.wav");
        let why = run(&Order { audio, start: 0, len, work: up, to }, &Progress::new());
        assert!(matches!(why, Err(Failure::Why(w)) if w.contains("2.9 minutes")));
    }

    #[test]
    fn a_streamed_file_is_read_as_one_in_memory_is() {
        let dir = folder("streamed");
        let path = dir.join("long.wav");
        let x: Vec<f32> = (0..400_000).map(|i| (i as f32 * 0.01).sin()).collect();
        crate::wav::write_file(&path, &x, 2, 48_000, SampleFormat::Float32).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        let info = crate::wav::read_info(&mut file).unwrap();
        let streamed = ClipAudio::streamed(&path, file, info, &Streamer::manual()).unwrap();
        let channel = |c: usize| x.iter().skip(c).step_by(2).copied().collect::<Vec<f32>>();
        let whole = ClipAudio::new(vec![channel(0), channel(1)], 48_000).unwrap();
        let p = Progress::new();
        let get = |a: &ClipAudio| read(a, 1000, 150_000, &p.whole()).unwrap();
        assert_eq!(get(&streamed), get(&whole));
        assert_eq!(get(&whole)[1], channel(1)[1000..150_000]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_job_dropped_stops_and_leaves_nothing() {
        let dir = folder("dropped");
        let audio = Arc::new(ClipAudio::new(vec![ramp(2_000_000)], 48_000).unwrap());
        let order = Order { audio, start: 0, len: 2_000_000, work: Work::Stretch(3.0), to: dir.join("out.wav") };
        let job = Job::start(order.clone()).unwrap();
        assert!(!job.is_finished());
        drop(job);
        assert_eq!(Arc::strong_count(&order.audio), 1, "the thread has ended");
        let job = Job::start(order.clone()).unwrap();
        while job.done() < 0.05 {
            std::thread::yield_now();
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "its file, under its temporary name");
        job.stop();
        assert!(matches!(job.finish(), Err(Failure::Stopped)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Where no file can be written, nothing is worked out first.
        let order = Order { to: dir.join("none").join("out.wav"), ..order };
        let p = Progress::new();
        assert!(matches!(run(&order, &p), Err(Failure::Why(_))));
        assert_eq!(p.done(), 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
