//! Audio clips: what an audio track plays on the song. A clip is a WAV
//! file placed at a song entry and a pulse into it, with trims, a gain and
//! fades that leave the file as it is.
//!
//! [`ClipData`] is a clip as the project keeps it. [`ClipAudio`] is a
//! file's audio, mono or stereo, with a coarse overview for drawing:
//! loaded whole on the UI thread, or, for a long file, streamed from disk
//! ([`crate::stream`]). [`ClipList`] is a track's clips as the
//! engine plays them, built on the UI thread, and [`Player`] plays them on
//! the audio thread without allocating: one clip at a time, the one that
//! started last, with a short fade wherever playback cuts one off.

use crate::sample::{self, Sample, clean};
use crate::stream::{self, Fetch, Head, Source, StreamPort, Streamer};
use crate::wav;
use std::io::{Read, Seek};
use std::path::Path;
use std::sync::Arc;

/// Most clips on one track.
pub const MAX_CLIPS: usize = 256;
/// Most takes one track keeps.
pub const MAX_TAKES: usize = 256;
/// Clip anchors lie before this pulse of their entry: the longest entry,
/// 64 steps of 1/8, is 768 pulses.
pub const MAX_PULSE: u16 = 768;
/// The furthest frame of its file a clip may reach, start and length
/// together.
pub const MAX_CLIP_FRAMES: u64 = 1 << 36;
/// Frames of audio each value of a clip's overview covers.
pub const OVERVIEW_FRAMES: usize = 1024;
/// How long the fade is where playback cuts a clip off or starts one
/// partway through, in seconds.
const DECLICK_SECONDS: f64 = 0.003;

/// A clip as the project keeps it.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipData {
    /// The WAV file. Absolute in memory; written relative to the project
    /// file when it sits inside the project's directory, as sample paths
    /// are.
    pub path: String,
    /// The song entry it starts in, and the pulse into that entry
    /// ([`crate::engine::transport::PULSES_PER_BEAT`] to a quarter note).
    /// One at or past the entry's end, as after the entry got shorter,
    /// does not play.
    pub entry: u16,
    pub pulse: u16,
    /// The first frame of the file it plays, and how many frames, in the
    /// file's own frames.
    pub start: u64,
    pub len: u64,
    pub gain_db: f32,
    /// Fade-in and fade-out lengths, in the file's frames.
    pub fade_in: u64,
    pub fade_out: u64,
}

impl ClipData {
    /// A clip of `frames` frames of the file at `path`, from its start, at
    /// unity gain without fades.
    pub fn new(path: String, entry: u16, pulse: u16, frames: u64) -> Self {
        Self { path, entry, pulse, start: 0, len: frames, gain_db: 0.0, fade_in: 0, fade_out: 0 }
    }

    /// Whether it plays the same frames of the same file as `other`.
    pub fn plays_as(&self, other: &Self) -> bool {
        (&self.path, self.start, self.len) == (&other.path, other.start, other.len)
    }

    /// What makes it a clip no project may hold, if anything does.
    pub fn problem(&self) -> Option<String> {
        // As a sample's path: whatever a line holds, with what the project
        // writes checked when it saves.
        // No system opens a path holding a NUL.
        if self.path.is_empty() || self.path.contains(['\n', '\r', '\0']) {
            return Some("a clip's path is one line, not empty, without NUL characters".into());
        }
        if self.path.len() > sample::MAX_PATH_BYTES {
            return Some(format!("a clip path is at most {} bytes long", sample::MAX_PATH_BYTES));
        }
        if self.pulse >= MAX_PULSE {
            return Some(format!("a clip starts before pulse {MAX_PULSE} of its entry"));
        }
        if self.len == 0 {
            return Some("a clip is at least one frame long".into());
        }
        if self.start.checked_add(self.len).is_none_or(|end| end > MAX_CLIP_FRAMES) {
            return Some(format!("a clip reaches at most frame {MAX_CLIP_FRAMES} of its file"));
        }
        if self.fade_in > self.len || self.fade_out > self.len {
            return Some("a clip's fades are no longer than the clip".into());
        }
        let volume = &crate::engine::VOLUME;
        if !self.gain_db.is_finite() || volume.clamp(self.gain_db) != self.gain_db {
            return Some(format!("a clip's gain is {} to {} dB", volume.min, volume.max));
        }
        None
    }

    /// Where it starts, in song order.
    pub fn at(&self) -> (u16, u16) {
        (self.entry, self.pulse)
    }
}

/// Why a track cannot hold `clips`, if it cannot: too many, one a project
/// may not hold, or two not in song order or starting together.
pub fn list_problem(clips: &[ClipData]) -> Option<String> {
    if clips.len() > MAX_CLIPS {
        return Some(format!("a track holds at most {MAX_CLIPS} clips"));
    }
    if let Some(why) = clips.iter().find_map(ClipData::problem) {
        return Some(why);
    }
    if clips.windows(2).any(|w| w[0].at() >= w[1].at()) {
        return Some("a track's clips start one after another, in song order".into());
    }
    None
}

/// A file's audio as a clip plays it: one channel or two, in memory or
/// streamed.
#[derive(Debug)]
pub struct ClipAudio {
    /// In memory; none when streamed.
    channels: Box<[Sample]>,
    stream: Option<Arc<Source>>,
    frames: usize,
    rate: u32,
    count: usize,
    /// The loudest absolute value of each [`OVERVIEW_FRAMES`] frames,
    /// over both channels.
    overview: Box<[f32]>,
}

impl PartialEq for ClipAudio {
    fn eq(&self, other: &Self) -> bool {
        let stream = match (&self.stream, &other.stream) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        stream && self.channels == other.channels && self.overview == other.overview
    }
}

impl ClipAudio {
    /// Audio from one channel or two, all of the same length.
    pub fn new(channels: Vec<Vec<f32>>, sample_rate: u32) -> Result<Self, String> {
        if !(1..=2).contains(&channels.len()) || channels.iter().any(|c| c.len() != channels[0].len()) {
            return Err("a clip is one or two channels of the same length".into());
        }
        if sample_rate > MAX_RATE {
            return Err(format!("a clip's file is at most {MAX_RATE} Hz, and this one is {sample_rate} Hz"));
        }
        kernel();
        let overview = overview(&channels);
        let channels = channels.iter().map(|c| Sample::from_mono(c, sample_rate)).collect::<Result<Vec<_>, _>>()?;
        let (frames, count) = (channels[0].frames(), channels.len());
        Ok(Self { channels: channels.into_boxed_slice(), stream: None, frames, rate: sample_rate, count, overview })
    }

    /// The WAV file `file` (at `path`, with header `info`), streamed by
    /// `streamer`: read through once here for its overview.
    pub fn streamed(
        path: &Path,
        mut file: std::fs::File,
        info: wav::Info,
        streamer: &Streamer,
    ) -> Result<Self, String> {
        let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", crate::fsutil::shown(path));
        if info.frames == 0 {
            return Err(fail(&"the file contains no audio"));
        }
        if info.channels > 2 {
            return Err(fail(&format!("a clip is mono or stereo, and the file has {} channels", info.channels)));
        }
        if info.sample_rate > MAX_RATE {
            return Err(fail(&format!(
                "a clip's file is at most {MAX_RATE} Hz, and this one is {} Hz",
                info.sample_rate
            )));
        }
        let frames = usize::try_from(info.frames).map_err(|_| fail(&"too long"))?;
        let ch = usize::from(info.channels);
        let mut overview = Vec::with_capacity(frames.div_ceil(OVERVIEW_FRAMES));
        let (mut peak, mut n) = (0.0f32, 0);
        let mut r = std::io::BufReader::new(&mut file);
        wav::read_samples(&mut r, &info, |block| {
            for f in block.chunks_exact(ch) {
                peak = f.iter().fold(peak, |m, &x| m.max(clean(x).abs()));
                n += 1;
                if n == OVERVIEW_FRAMES {
                    overview.push(peak);
                    (peak, n) = (0.0, 0);
                }
            }
        })
        .map_err(|e| fail(&e))?;
        drop(r);
        if n > 0 {
            overview.push(peak);
        }
        // Built here: the audio thread only reads them.
        kernel();
        sample::init();
        let rate = info.sample_rate;
        let source = streamer.source(crate::fsutil::shown(path), file, info);
        Ok(Self { channels: Box::new([]), stream: Some(source), frames, rate, count: ch, overview: overview.into() })
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.count
    }

    /// The file it streams from, if it is not in memory.
    pub fn stream(&self) -> Option<&Arc<Source>> {
        self.stream.as_ref()
    }

    /// What it keeps in memory, in values the size of a sample frame: when
    /// streamed its overview, beside which each clip's head counts ([`cost`]).
    pub fn cost(&self) -> usize {
        if self.stream.is_some() { self.overview.len() } else { self.frames * self.count }
    }

    /// Copies `frames` frames from frame `from` on (all within it) into
    /// `out`, each channel `stride` values after the one before. Reads a
    /// streamed file: never on the audio thread.
    pub fn copy(&self, from: u64, frames: usize, out: &mut [f32], stride: usize) -> Result<(), String> {
        match &self.stream {
            Some(s) => s.read(i64::try_from(from).unwrap_or(i64::MAX), frames, out, stride),
            None => {
                for (c, out) in self.channels.iter().zip(out.chunks_mut(stride)) {
                    out[..frames].copy_from_slice(&c.audio()[from as usize..][..frames]);
                }
                Ok(())
            }
        }
    }

    /// The loudest absolute value of frames `from..to`, as the overview has
    /// it (to the nearest [`OVERVIEW_FRAMES`]).
    pub fn peak(&self, from: usize, to: usize) -> f32 {
        let n = self.overview.len();
        let a = (from / OVERVIEW_FRAMES).min(n);
        let b = to.div_ceil(OVERVIEW_FRAMES).clamp(a, n);
        self.overview[a..b].iter().fold(0.0f32, |m, &x| m.max(x))
    }

    /// Channel `c` (the first again for a mono clip) at frame `pos`
    /// (`0 <= pos < frames`), read `step` frames apart: as it is on a whole
    /// frame and interpolated between frames, or, further apart than one,
    /// through a low-pass as far below the file's Nyquist frequency, which
    /// takes frames outside `trim` (from, to) for silence.
    #[inline]
    fn at(&self, c: usize, pos: f64, step: f64, trim: (i64, i64)) -> f32 {
        let s = &self.channels[c.min(self.channels.len() - 1)];
        let i = pos as usize;
        if step > 1.0 {
            lowpassed(s, pos, step, trim)
        } else if i as f64 == pos {
            s.at(i)
        } else {
            s.sinc(pos)
        }
    }
}

/// Half the width of the low-pass kernel, in zero crossings.
const KERNEL_HALF: usize = 8;
/// Its cutoff as a fraction of the output's Nyquist frequency: what lies
/// above the output's Nyquist frequency is turned down, not cut off, so
/// some folds back, most of it from just above that frequency.
const CUTOFF: f64 = 0.9;
/// The highest sample rate a clip's file may have: reading one far above
/// the output's takes a tap of the low-pass for each of its frames.
pub const MAX_RATE: u32 = 192_000;
/// Values of the kernel tabulated per zero crossing.
const KERNEL_STEPS: usize = 512;

/// A Blackman-windowed sinc, from its centre to [`KERNEL_HALF`] crossings
/// out (one value past them), built once, before any clip plays.
fn kernel() -> &'static [f32] {
    static TABLE: std::sync::OnceLock<Box<[f32]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let half = KERNEL_HALF as f64;
        (0..=KERNEL_HALF * KERNEL_STEPS + 1)
            .map(|i| {
                let x = i as f64 / KERNEL_STEPS as f64;
                if x >= half {
                    return 0.0;
                }
                let a = std::f64::consts::PI * x;
                let sinc = if x == 0.0 { 1.0 } else { a.sin() / a };
                let w = 0.42 + 0.5 * (a / half).cos() + 0.08 * (2.0 * a / half).cos();
                (sinc * w) as f32
            })
            .collect()
    })
}

/// `s` at `pos` through a low-pass a little below its Nyquist frequency over `step`,
/// for reading it `step` (`> 1`) frames apart. Frames outside `trim` are
/// silence; the weights are normalised, so a constant stays as it is.
fn lowpassed(s: &Sample, pos: f64, step: f64, trim: (i64, i64)) -> f32 {
    let table = kernel();
    let reach = KERNEL_HALF as f64 * step / CUTOFF;
    let scale = KERNEL_STEPS as f64 * CUTOFF / step;
    let (lo, hi) = ((pos - reach).ceil() as i64, (pos + reach).floor() as i64);
    let (from, to) = (trim.0.max(0), trim.1.min(s.frames() as i64));
    let (mut acc, mut sum) = (0.0f32, 0.0f32);
    for i in lo..=hi {
        let x = (i as f64 - pos).abs() * scale;
        let k = x as usize;
        let Some(&a) = table.get(k) else { continue };
        let b = table.get(k + 1).copied().unwrap_or(0.0);
        let w = a + (b - a) * (x - k as f64) as f32;
        sum += w;
        if (from..to).contains(&i) {
            acc += s.at(i as usize) * w;
        }
    }
    if sum > 0.0 { acc / sum } else { 0.0 }
}

fn overview(channels: &[Vec<f32>]) -> Box<[f32]> {
    let frames = channels.first().map_or(0, Vec::len);
    (0..frames.div_ceil(OVERVIEW_FRAMES))
        .map(|k| {
            let r = k * OVERVIEW_FRAMES..((k + 1) * OVERVIEW_FRAMES).min(frames);
            channels.iter().flat_map(|c| &c[r.clone()]).fold(0.0f32, |m, &x| m.max(clean(x).abs()))
        })
        .collect()
}

/// Reads the WAV file at `path` as a clip's audio: one holding more than
/// [`stream::STREAM_VALUES`] is streamed by `streamer`, any other loaded
/// whole, refused from its header if it holds more than `max_values`
/// (frames times channels: what is left of the project's budget) or more
/// than [`sample::MAX_FRAMES`] frames. Either way, one with more than two
/// channels is refused.
pub fn load_within(path: &Path, max_values: usize, streamer: &Streamer) -> Result<ClipAudio, String> {
    load_with(path, max_values, streamer, true)
}

/// [`load_within`], counting a streamed file's head against `max_values`
/// only if `heads`: an offline render reads every block itself.
pub fn load_with(path: &Path, max_values: usize, streamer: &Streamer, heads: bool) -> Result<ClipAudio, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", crate::fsutil::shown(path));
    let mut file = sample::open_plain(path).map_err(|e| fail(&e))?;
    let info = wav::read_info(&mut std::io::BufReader::new(&mut file)).map_err(|e| fail(&e))?;
    if info.frames.saturating_mul(u64::from(info.channels)) > stream::STREAM_VALUES {
        // Refused from its header before it is read through.
        let head = if heads { stream::head_cost(usize::from(info.channels).clamp(1, 2)) } else { 0 };
        let overview = usize::try_from(info.frames.div_ceil(OVERVIEW_FRAMES as u64)).unwrap_or(usize::MAX);
        let kept = head.saturating_add(overview);
        // One no clip can play is refused below, saying why.
        let playable = info.channels <= 2 && info.sample_rate <= MAX_RATE;
        if playable && kept > max_values {
            return Err(fail(&format!(
                "what a clip of it keeps in memory ({kept} values) is more than the {max_values} left of the {} a project's audio may hold",
                sample::PROJECT_FRAMES
            )));
        }
        return ClipAudio::streamed(path, file, info, streamer);
    }
    read_limited(&mut std::io::BufReader::new(file), max_values).map_err(|e| fail(&e))
}

/// What `clips` take of the project's budget with the audio `bank` holds:
/// each file in memory, and each streamed file's overview, once, and each
/// head of a streamed file once (by file and where in it the clip starts).
pub fn cost<'a>(clips: impl IntoIterator<Item = &'a ClipData>, bank: &ClipBank) -> usize {
    cost_with(clips, bank, true)
}

/// [`cost`], counting the heads of streamed files only if `with_heads`.
pub fn cost_with<'a>(clips: impl IntoIterator<Item = &'a ClipData>, bank: &ClipBank, with_heads: bool) -> usize {
    let mut files = std::collections::HashSet::new();
    let mut heads = std::collections::HashSet::new();
    let mut total = 0;
    for c in clips {
        let Some(a) = bank.get(&c.path) else { continue };
        if files.insert(c.path.as_str()) {
            total += a.cost();
        }
        if a.stream.is_some() && with_heads && heads.insert((c.path.as_str(), c.start)) {
            total += stream::head_cost(a.channels());
        }
    }
    total
}

/// Reads a WAV stream as a clip's audio, like [`load_within`].
pub fn read_limited<R: Read + Seek>(r: &mut R, max_values: usize) -> Result<ClipAudio, String> {
    let info = wav::read_info(r).map_err(|e| e.to_string())?;
    if info.frames == 0 {
        return Err("the file contains no audio".into());
    }
    if info.channels > 2 {
        return Err(format!("a clip is mono or stereo, and the file has {} channels", info.channels));
    }
    if info.sample_rate > MAX_RATE {
        return Err(format!("a clip's file is at most {MAX_RATE} Hz, and this one is {} Hz", info.sample_rate));
    }
    if info.frames > sample::MAX_FRAMES as u64 {
        return Err(format!("longer than {} frames", sample::MAX_FRAMES));
    }
    let values = info.frames.saturating_mul(u64::from(info.channels));
    if values > max_values as u64 {
        return Err(format!(
            "{} frames of {} channels, more than the {max_values} values left of the {} a project's audio may hold",
            info.frames,
            info.channels,
            sample::PROJECT_FRAMES
        ));
    }
    let ch = usize::from(info.channels);
    let mut channels = vec![Vec::with_capacity(info.frames as usize); ch];
    wav::read_samples(r, &info, |block| {
        for f in block.chunks_exact(ch) {
            for (c, &x) in channels.iter_mut().zip(f) {
                c.push(clean(x));
            }
        }
    })
    .map_err(|e| e.to_string())?;
    ClipAudio::new(channels, info.sample_rate)
}

/// Loaded clip audio by the path it was loaded from.
pub type ClipBank = std::collections::HashMap<String, Arc<ClipAudio>>;

/// A clip as the engine plays it.
#[derive(Debug, PartialEq)]
pub struct Placed {
    /// `None` while its file is not loaded: it plays silence, though it
    /// still cuts off the clip before it.
    pub audio: Option<Arc<ClipAudio>>,
    /// A streamed clip's first frames, unless they could not be read.
    head: Option<Arc<Head>>,
    pub entry: u16,
    pub pulse: u16,
    /// In the file's frames; `len` no longer than the file has from `start`.
    start: f64,
    len: f64,
    gain: f32,
    fade_in: f64,
    fade_out: f64,
}

impl Placed {
    pub fn at(&self) -> (u16, u16) {
        (self.entry, self.pulse)
    }

    /// Its length in the file's frames.
    pub fn frames(&self) -> f64 {
        self.len
    }

    /// Whether `other` plays the same frames of the same file from the same
    /// place, so a voice playing one plays on in the other.
    fn same_as(&self, other: &Placed) -> bool {
        let audio = match (&self.audio, &other.audio) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        audio && self.at() == other.at() && self.start == other.start
    }
}

/// A track's clips as the engine plays them, in song order. Edits that
/// insert or remove song entries move them in place; the ones a removed
/// entry takes stay at the end, past `live`, until the list goes back to
/// be freed.
#[derive(Debug, PartialEq)]
pub struct ClipList {
    clips: Box<[Placed]>,
    live: usize,
}

impl ClipList {
    /// The engine's list for `clips` (in song order), with the audio
    /// `audio` finds for each path. Allocates: never on the audio thread.
    pub fn build(clips: &[ClipData], audio: impl Fn(&str) -> Option<Arc<ClipAudio>>) -> Box<Self> {
        Self::build_with(clips, audio, true)
    }

    /// [`ClipList::build`], giving clips on streamed files their heads only
    /// if `heads`: an offline render, which reads every block itself, needs
    /// none.
    pub fn build_with(clips: &[ClipData], audio: impl Fn(&str) -> Option<Arc<ClipAudio>>, heads: bool) -> Box<Self> {
        let volume = &crate::engine::VOLUME;
        let placed: Vec<Placed> = clips
            .iter()
            .map(|c| {
                let audio = audio(&c.path);
                let have = audio.as_ref().map_or(0, |a| a.frames() as u64);
                let len = c.len.min(have.saturating_sub(c.start));
                // Read now, or still held by a list: a failure is kept for the
                // UI, and the clip then waits for the reader to start.
                let head = audio.as_ref().and_then(|a| a.stream()).filter(|_| heads).and_then(|s| s.head(c.start).ok());
                Placed {
                    audio,
                    head,
                    entry: c.entry,
                    pulse: c.pulse,
                    start: c.start as f64,
                    len: len as f64,
                    gain: crate::engine::fader_gain(volume.clamp(c.gain_db)),
                    fade_in: c.fade_in.min(c.len) as f64,
                    fade_out: c.fade_out.min(c.len) as f64,
                }
            })
            .collect();
        debug_assert!(placed.windows(2).all(|w| w[0].at() < w[1].at()), "clips in song order");
        let live = placed.len();
        Box::new(Self { clips: placed.into_boxed_slice(), live })
    }

    /// The clips that play, in song order.
    pub fn clips(&self) -> &[Placed] {
        &self.clips[..self.live]
    }

    /// The index of the first clip at or after `(entry, pulse)`.
    pub fn first_from(&self, entry: u16, pulse: u16) -> usize {
        self.clips().partition_point(|c| c.at() < (entry, pulse))
    }

    /// A song entry was inserted at `index`: the clips from there on move
    /// one entry on.
    pub fn insert_entry(&mut self, index: u16) {
        for c in &mut self.clips[..self.live] {
            if c.entry >= index {
                c.entry += 1;
            }
        }
    }

    /// Song entry `index` was removed: its clips stop playing, and the
    /// ones after it move one entry back. Nothing is freed; `moved` hears
    /// of every two clips that swap places.
    pub fn remove_entry(&mut self, index: u16, moved: &mut impl FnMut(usize, usize)) {
        let mut kept = 0;
        for i in 0..self.live {
            if self.clips[i].entry != index {
                if kept != i {
                    self.clips.swap(kept, i);
                    moved(kept, i);
                }
                kept += 1;
            }
        }
        self.live = kept;
        for c in &mut self.clips[..self.live] {
            if c.entry > index {
                c.entry -= 1;
            }
        }
    }
}

/// A clip playing: `pos` frames of the file into it, moving `inc` a frame.
#[derive(Clone, Copy, Debug)]
struct Voice {
    clip: usize,
    /// It plays from the list being let go of (`Player::old`).
    old: bool,
    pos: f64,
    inc: f64,
    /// Frames left of its fade in, started partway through.
    ramp: u32,
    /// Frames left of its fade out, once cut off.
    fade: u32,
    /// Nothing of it has been heard yet: a voice cut off now leaves no
    /// fade, and a fade new clips cut off (not Stop) is taken back by new
    /// clips holding it again.
    fresh: bool,
    /// Which of its player's two lanes a streamed clip comes through (the
    /// other one's, while another voice plays), and what it asked for
    /// there (0: nothing yet).
    lane: u8,
    stream: u64,
    /// The block it asked for its clip from, and the clip's length it gave.
    asked: u64,
    len: u64,
    /// It has played a frame of its streamed file: a block missing after
    /// that is a dropout.
    sounded: bool,
    /// The frames it is at are missing: it ramps in again when they come.
    gap: bool,
}

/// Plays an audio track's clips: at most one at a time, and one being
/// cut off. Real-time safe: lists come and go through the caller.
#[derive(Debug)]
pub struct Player {
    rate: f64,
    declick: u32,
    list: Option<Box<ClipList>>,
    /// A list replaced while a voice from it still fades out.
    old: Option<Box<ClipList>>,
    voice: Option<Voice>,
    tail: Option<Voice>,
}

impl Player {
    pub fn new(sample_rate: f32) -> Self {
        let declick = (f64::from(sample_rate) * DECLICK_SECONDS).round().max(1.0) as u32;
        Self { rate: f64::from(sample_rate), declick, list: None, old: None, voice: None, tail: None }
    }

    pub fn list(&self) -> Option<&ClipList> {
        self.list.as_deref()
    }

    pub fn list_mut(&mut self) -> Option<&mut ClipList> {
        self.list.as_deref_mut()
    }

    /// Whether anything sounds or fades.
    pub fn is_active(&self) -> bool {
        self.voice.is_some() || self.tail.is_some()
    }

    /// The clip playing and how far into it, in the file's frames.
    pub fn playing(&self) -> Option<(usize, f64)> {
        self.voice.filter(|v| !v.old).map(|v| (v.clip, v.pos))
    }

    /// Puts `new` in place of the track's clips. The clip playing plays on
    /// if `new` holds it (the same frames of the same file from the same
    /// place) and still reaches where it has got to; otherwise it fades out.
    /// A fade under way goes on. `retire` gets the lists nothing plays from
    /// any more.
    pub fn replace(&mut self, new: Option<Box<ClipList>>, retire: &mut impl FnMut(Box<ClipList>)) {
        let cur = self.list.take();
        // Where `new` holds what `v` plays from `list`, still reaching `v`'s place.
        let held = |list: Option<&ClipList>, v: &Voice| {
            let was = list?.clips.get(v.clip)?;
            let n = new.as_deref()?;
            n.clips().iter().position(|c| c.same_as(was)).filter(|&k| v.pos < n.clips()[k].len)
        };
        if let Some(v) = self.voice {
            if let Some(k) = held(cur.as_deref(), &v) {
                self.voice = Some(Voice { clip: k, ..v });
            } else if v.fresh {
                self.voice = None;
            } else {
                // It fades from here, in place of a fade there was: one at a time.
                self.voice = None;
                self.tail = Some(Voice { old: true, fade: self.declick, fresh: true, ..v });
                if let Some(l) = self.old.take() {
                    retire(l);
                }
                self.old = cur;
                self.list = new;
                return;
            }
        } else if let Some(t) = self.tail.filter(|t| t.old && t.fresh) {
            // Cut off by a list replaced since the last callback, and no fade
            // of it heard yet: it plays on if this list holds it again.
            if let Some(k) = held(self.old.as_deref(), &t) {
                self.voice = Some(Voice { clip: k, old: false, fade: 0, fresh: false, ..t });
                self.tail = None;
            }
        }
        // No voice reads `cur` now; a fade from it goes on from it.
        match &mut self.tail {
            Some(t) if !t.old => {
                t.old = true;
                if let Some(l) = self.old.take() {
                    retire(l);
                }
                self.old = cur;
            }
            _ => {
                if let Some(l) = cur {
                    retire(l);
                }
            }
        }
        if self.tail.is_some_and(|t| t.old) && self.old.is_none() {
            self.tail = None;
        }
        self.list = new;
    }

    /// Plays clip `k` from `pos` frames of the file into it, cutting off what
    /// plays, unless it already plays there.
    pub fn play(&mut self, k: usize, pos: f64) {
        let Some(c) = self.list.as_ref().and_then(|l| l.clips().get(k)) else { return };
        let inc = c.audio.as_ref().map_or(1.0, |a| f64::from(a.sample_rate()) / self.rate);
        if self.voice.is_some_and(|v| !v.old && v.clip == k && (v.pos - pos).abs() <= v.inc) {
            return;
        }
        self.silence();
        let ramp = if pos > 0.0 { self.declick } else { 0 };
        let lane = self.tail.map_or(0, |t| t.lane ^ 1);
        self.voice = Some(Voice {
            clip: k,
            old: false,
            pos,
            inc,
            ramp,
            fade: 0,
            fresh: true,
            lane,
            stream: 0,
            asked: 0,
            len: 0,
            sounded: false,
            gap: false,
        });
    }

    /// Song entry `index` was inserted: the clips from there on move one
    /// entry on.
    pub fn insert_entry(&mut self, index: u16) {
        if let Some(l) = &mut self.list {
            l.insert_entry(index);
        }
    }

    /// Song entry `index` was removed: its clips stop playing, fading out
    /// if one was, and the ones after it move one entry back.
    pub fn remove_entry(&mut self, index: u16) {
        let Some(l) = &mut self.list else { return };
        let (mut voice, mut tail) = (self.voice, self.tail.filter(|t| !t.old));
        l.remove_entry(index, &mut |a, b| {
            for v in [&mut voice, &mut tail].into_iter().flatten() {
                if v.clip == a {
                    v.clip = b;
                } else if v.clip == b {
                    v.clip = a;
                }
            }
        });
        let live = l.live;
        self.voice = voice;
        if let Some(t) = tail {
            self.tail = Some(t);
        }
        if self.voice.is_some_and(|v| v.clip >= live) {
            self.silence();
        }
    }

    /// Cuts off what plays.
    pub fn silence(&mut self) {
        if let Some(v) = self.voice.take().filter(|v| !v.fresh) {
            self.tail = Some(Voice { fade: self.declick, fresh: false, ..v });
        }
        // Stopped, no new clips take back what fades.
        if let Some(t) = &mut self.tail {
            t.fresh = false;
        }
    }

    /// Takes back the list a faded voice played from, once nothing does.
    pub fn take_old(&mut self) -> Option<Box<ClipList>> {
        if self.tail.is_some_and(|t| t.old) { None } else { self.old.take() }
    }

    /// Takes every list it holds, cutting everything off at once.
    pub fn take_all(&mut self) -> [Option<Box<ClipList>>; 2] {
        self.voice = None;
        self.tail = None;
        [self.list.take(), self.old.take()]
    }

    /// Asks `port`, through lanes `2 * pair` and the one after, for the
    /// blocks its streamed voices need, and lets go of a lane no voice
    /// streams through. Real-time safe.
    pub fn sync(&mut self, port: &mut StreamPort, pair: usize) {
        let Self { voice, tail, list, old, .. } = self;
        debug_assert!(voice.zip(*tail).is_none_or(|(v, t)| v.lane != t.lane), "a lane each");
        let mut used = [false; 2];
        for v in [voice.as_mut(), tail.as_mut()].into_iter().flatten() {
            let l = if v.old { old.as_deref() } else { list.as_deref() };
            let Some(c) = l.and_then(|l| l.clips.get(v.clip)) else { continue };
            let Some(s) = c.audio.as_ref().and_then(|a| a.stream.as_ref()) else { continue };
            let lane = 2 * pair + usize::from(v.lane);
            used[usize::from(v.lane)] = true;
            let block = (v.pos / stream::BLOCK as f64) as u64;
            // Missing past the block it asked from, it asks again from where
            // it is: a reader that stalled then reads what comes next, not
            // what has gone by.
            let head = c.head.is_some() && !port.reads_itself();
            let behind = v.gap
                && block > v.asked
                && !(head && v.pos < stream::HEAD as f64)
                && matches!(port.get(lane, v.stream, block), Fetch::Missing);
            let len = c.len.ceil() as u64;
            if v.stream == 0 || port.epoch(lane) != v.stream || behind {
                let first = if head { block.max(stream::HEAD_BLOCKS) } else { block };
                v.stream = port.start(lane, s, c.start as u64, len, first);
                (v.asked, v.len) = (first, len);
            } else if v.len != len {
                // New clips holding it with another end: read on to that.
                port.resize(lane, v.stream, len);
                v.len = len;
            }
        }
        for (k, _) in used.iter().enumerate().filter(|(_, u)| !**u) {
            port.stop(2 * pair + k);
        }
    }

    /// Adds what plays into `out`, interleaved stereo, streamed clips
    /// through lanes `2 * pair` and the one after of `port`.
    pub fn render(&mut self, out: &mut [f32], port: &mut StreamPort, pair: usize) {
        self.sync(port, pair);
        let declick = self.declick;
        for (slot, tail) in [(&mut self.voice, false), (&mut self.tail, true)] {
            let Some(v) = slot else { continue };
            let list = if v.old { self.old.as_deref() } else { self.list.as_deref() };
            let alive = list.and_then(|l| l.clips.get(v.clip)).is_some_and(|c| {
                if c.audio.as_ref().is_some_and(|a| a.stream.is_some()) {
                    sound_stream(c, v, out, declick, tail, port, 2 * pair + usize::from(v.lane))
                } else {
                    sound(c, v, out, declick, tail)
                }
            });
            if !alive {
                *slot = None;
            }
        }
    }
}

/// Plays `v` of clip `c` into `out`; whether it plays on after.
fn sound(c: &Placed, v: &mut Voice, out: &mut [f32], declick: u32, tail: bool) -> bool {
    let Some(a) = &c.audio else { return false };
    let frames = a.frames() as f64;
    let d = declick as f32;
    v.fresh &= out.is_empty();
    for f in out.chunks_exact_mut(2) {
        let src = c.start + v.pos;
        if v.pos >= c.len || src >= frames {
            return false;
        }
        let mut g = c.gain;
        if v.pos < c.fade_in {
            g *= (v.pos / c.fade_in) as f32;
        }
        let left = c.len - v.pos;
        if left < c.fade_out {
            g *= (left / c.fade_out) as f32;
        }
        if v.ramp > 0 {
            g *= (declick - v.ramp) as f32 / d;
            v.ramp -= 1;
        }
        if tail {
            if v.fade == 0 {
                return false;
            }
            g *= v.fade as f32 / d;
            v.fade -= 1;
        }
        let trim = (c.start as i64, (c.start + c.len).ceil() as i64);
        f[0] += a.at(0, src, v.inc, trim) * g;
        f[1] += a.at(1, src, v.inc, trim) * g;
        v.pos += v.inc;
    }
    true
}

/// Frames of a streamed file around a place, each channel `stride` long
/// from frame `base` of the file.
struct Window<'a> {
    data: &'a [f32],
    stride: usize,
    channels: usize,
    base: i64,
}

impl Window<'_> {
    /// [`ClipAudio::at`] on these frames: as it reads its memory, so the
    /// same frames give the same values. `range` is the trim, within the
    /// file. Frames outside the window are silence: never one taken, at
    /// file rates up to 24 times the output's.
    #[inline]
    fn at(&self, c: usize, pos: f64, step: f64, range: (i64, i64)) -> f32 {
        let c = c.min(self.channels - 1);
        let Some(d) = self.data.get(c * self.stride..(c + 1) * self.stride) else { return 0.0 };
        let frame = |n: i64| usize::try_from(n - self.base).ok().and_then(|k| d.get(k)).copied().unwrap_or(0.0);
        let i = pos as usize;
        if step > 1.0 {
            lowpassed_with(frame, pos, step, range)
        } else if i as f64 == pos {
            frame(i as i64)
        } else {
            // As Sample::sinc: frames i-3 ..= i+4.
            let k = usize::try_from(i as i64 - 3 - self.base).ok();
            match k.and_then(|k| d.get(k..k + sample::SINC_TAPS)).and_then(|t| t.try_into().ok()) {
                Some(taps) => sample::sinc_taps(taps, pos - i as f64),
                None => 0.0,
            }
        }
    }
}

/// [`lowpassed`], frame `i` being `frame(i)`, those outside `from..to`
/// silence.
fn lowpassed_with(frame: impl Fn(i64) -> f32, pos: f64, step: f64, (from, to): (i64, i64)) -> f32 {
    let table = kernel();
    let reach = KERNEL_HALF as f64 * step / CUTOFF;
    let scale = KERNEL_STEPS as f64 * CUTOFF / step;
    let (lo, hi) = ((pos - reach).ceil() as i64, (pos + reach).floor() as i64);
    let (mut acc, mut sum) = (0.0f32, 0.0f32);
    for i in lo..=hi {
        let x = (i as f64 - pos).abs() * scale;
        let k = x as usize;
        let Some(&a) = table.get(k) else { continue };
        let b = table.get(k + 1).copied().unwrap_or(0.0);
        let w = a + (b - a) * (x - k as f64) as f32;
        sum += w;
        if (from..to).contains(&i) {
            acc += frame(i) * w;
        }
    }
    if sum > 0.0 { acc / sum } else { 0.0 }
}

/// [`sound`] for a streamed clip, its blocks through lane `lane` of
/// `port`. A frame whose block is not there plays silence (a dropout, if
/// the voice was playing), and the voice ramps in again when its blocks
/// come; with them there it plays what [`sound`] would.
fn sound_stream(
    c: &Placed,
    v: &mut Voice,
    out: &mut [f32],
    declick: u32,
    tail: bool,
    port: &mut StreamPort,
    lane: usize,
) -> bool {
    let Some(a) = &c.audio else { return false };
    let frames = a.frames() as f64;
    let d = declick as f32;
    v.fresh &= out.is_empty();
    // The blocks it has played past go back.
    port.advance(lane, v.stream, (v.pos / stream::BLOCK as f64) as u64);
    let start = c.start as i64;
    let range = (start.max(0), ((c.start + c.len).ceil() as i64).min(a.frames() as i64));
    for f in out.chunks_exact_mut(2) {
        let src = c.start + v.pos;
        if v.pos >= c.len || src >= frames {
            return false;
        }
        // Offline, every block is read when it is needed: the head is not.
        let head = c.head.as_deref().filter(|_| v.pos < stream::HEAD as f64 && !port.reads_itself());
        let window = match head {
            Some(h) => Some(Window {
                data: h.data(),
                stride: stream::HEAD_STRIDE,
                channels: a.channels(),
                base: start - stream::MARGIN as i64,
            }),
            None => {
                let block = (v.pos / stream::BLOCK as f64) as u64;
                match port.get(lane, v.stream, block) {
                    Fetch::Ready(data) => Some(Window {
                        data,
                        stride: stream::STRIDE,
                        channels: a.channels(),
                        base: start + (block * stream::BLOCK as u64) as i64 - stream::MARGIN as i64,
                    }),
                    Fetch::Missing => {
                        if v.sounded && !v.gap {
                            port.dropout();
                        }
                        None
                    }
                    Fetch::Failed => None,
                }
            }
        };
        let Some(w) = window else {
            v.gap = true;
            if tail {
                if v.fade == 0 {
                    return false;
                }
                v.fade -= 1;
            }
            v.pos += v.inc;
            continue;
        };
        if v.gap {
            v.gap = false;
            v.ramp = declick;
        }
        let mut g = c.gain;
        if v.pos < c.fade_in {
            g *= (v.pos / c.fade_in) as f32;
        }
        let left = c.len - v.pos;
        if left < c.fade_out {
            g *= (left / c.fade_out) as f32;
        }
        if v.ramp > 0 {
            g *= (declick - v.ramp) as f32 / d;
            v.ramp -= 1;
        }
        if tail {
            if v.fade == 0 {
                return false;
            }
            g *= v.fade as f32 / d;
            v.fade -= 1;
        }
        f[0] += w.at(0, src, v.inc, range) * g;
        f[1] += w.at(1, src, v.inc, range) * g;
        v.sounded = true;
        v.pos += v.inc;
    }
    true
}

/// Clip audio for tests elsewhere.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A file of `channels` at `rate`, written to a temporary folder as
    /// `name`, as a streamed clip's audio and as a loaded one's.
    pub(crate) fn both(
        name: &str,
        channels: Vec<Vec<f32>>,
        rate: u32,
        streamer: &Streamer,
    ) -> (Arc<ClipAudio>, Arc<ClipAudio>) {
        let dir = std::env::temp_dir().join(format!("tinvo-clip-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let n = channels[0].len();
        let frames: Vec<f32> = (0..n).flat_map(|i| channels.iter().map(move |c| c[i])).collect();
        wav::write_file(&path, &frames, channels.len() as u16, rate, wav::SampleFormat::Float32).unwrap();
        let mut file = std::fs::File::open(&path).unwrap();
        let info = wav::read_info(&mut file).unwrap();
        let streamed = ClipAudio::streamed(&path, file, info, streamer).unwrap();
        (Arc::new(streamed), Arc::new(ClipAudio::new(channels, rate).unwrap()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(p: &mut Player, out: &mut [f32]) {
        p.render(out, &mut StreamPort::none(), 0);
    }

    use testing::both;

    fn noise(n: usize, seed: u64) -> Vec<f32> {
        let mut rng = crate::dsp::noise::Rng::new(seed);
        (0..n).map(|_| rng.bipolar() * 0.5).collect()
    }

    /// What a player plays of `clip` on `a` from `pos`, `total` frames in
    /// callbacks of `sizes` in turn, through a port of `streamer`, which
    /// reads after each callback while `reads` says so.
    #[allow(clippy::too_many_arguments)]
    fn played(
        clip: &ClipData,
        rate: f32,
        a: &Arc<ClipAudio>,
        pos: f64,
        total: usize,
        sizes: &[usize],
        streamer: &Streamer,
        reads: impl Fn(usize) -> bool,
    ) -> Vec<f32> {
        let mut port = streamer.port();
        let mut p = Player::new(rate);
        p.replace(Some(ClipList::build(std::slice::from_ref(clip), |_| Some(Arc::clone(a)))), &mut |_| {});
        p.play(0, pos);
        let mut out = vec![0.0; 2 * total];
        let (mut at, mut k) = (0, 0);
        while at < total {
            let n = sizes[k % sizes.len()].min(total - at);
            port.begin();
            p.render(&mut out[2 * at..2 * (at + n)], &mut port, 0);
            if reads(at) {
                streamer.step();
            }
            (at, k) = (at + n, k + 1);
        }
        out
    }

    #[test]
    fn a_streamed_clip_plays_what_the_file_loaded_whole_plays() {
        let streamer = Streamer::manual();
        let sizes = [1, 7, 64, 333, 1024, 4096, 8192];
        // At the output's rate, between its frames (sinc), and from twice its
        // rate (low-passed), mono and stereo, trimmed and faded.
        for (rate, channels) in [(48_000, 1), (44_100, 2), (96_000, 2), (48_000, 2)] {
            let n = 2 * stream::HEAD + 12 * stream::BLOCK + 123;
            let data: Vec<Vec<f32>> = (0..channels).map(|c| noise(n, 3 + c as u64)).collect();
            let (st, mem) = both(&format!("both-{rate}-{channels}.wav"), data, rate, &streamer);
            assert!(st.stream().is_some() && mem.stream().is_none());
            assert_eq!(
                (st.frames(), st.channels(), st.sample_rate()),
                (mem.frames(), mem.channels(), mem.sample_rate())
            );
            assert_eq!(st.peak(0, n), mem.peak(0, n), "the same overview");
            let clip = ClipData {
                start: 1000,
                len: (n - 3000) as u64,
                fade_in: 500,
                fade_out: 700,
                gain_db: -3.0,
                ..ClipData::new("a".into(), 0, 0, 0)
            };
            let total = ((n - 2000) as f64 * 48_000.0 / f64::from(rate)) as usize;
            let whole = played(&clip, 48_000.0, &mem, 0.0, total, &sizes, &streamer, |_| false);
            assert!(whole.iter().any(|&x| x != 0.0));
            let streamed = played(&clip, 48_000.0, &st, 0.0, total, &sizes, &streamer, |_| true);
            assert!(whole == streamed, "{rate} Hz, {channels} channel(s)");
        }
        // A 192 kHz file at 6 kHz takes 285 frames either side of each.
        let n = stream::HEAD + 3 * stream::BLOCK;
        let (st, mem) = both("far.wav", vec![noise(n, 8)], 192_000, &streamer);
        let clip = ClipData::new("a".into(), 0, 0, n as u64);
        let whole = played(&clip, 6_000.0, &mem, 0.0, n / 32, &[64], &streamer, |_| false);
        assert!(whole == played(&clip, 6_000.0, &st, 0.0, n / 32, &[64], &streamer, |_| true));
        assert_eq!((streamer.stats().dropouts(), streamer.stats().errors()), (0, 0));
    }

    #[test]
    fn a_streamed_clip_lengthened_while_it_plays_plays_on_to_its_new_end() {
        let streamer = Streamer::manual();
        let n = stream::HEAD + 4 * stream::BLOCK;
        let (st, mem) = both("longer.wav", vec![noise(n, 12)], 48_000, &streamer);
        let play = |a: &Arc<ClipAudio>| {
            let mut port = streamer.port();
            let mut p = Player::new(48_000.0);
            let list = |len: u64| ClipList::build(&[ClipData::new("a".into(), 0, 0, len)], |_| Some(Arc::clone(a)));
            // Into its first block past the head, which is read ahead, then,
            // a second in, two blocks longer.
            p.replace(Some(list(stream::HEAD as u64 + 1000)), &mut |_| {});
            p.play(0, 0.0);
            let mut out = vec![0.0; 2 * n];
            for (k, chunk) in out.chunks_mut(2 * 512).enumerate() {
                if k == 100 {
                    p.replace(Some(list((stream::HEAD + 2 * stream::BLOCK) as u64)), &mut |_| {});
                }
                port.begin();
                p.render(chunk, &mut port, 0);
                streamer.step();
            }
            out
        };
        let whole = play(&mem);
        assert!(whole[2 * (stream::HEAD + stream::BLOCK)] != 0.0, "the new frames play");
        assert!(whole == play(&st));
        assert_eq!(streamer.stats().dropouts(), 0);
    }

    #[test]
    fn a_slow_reader_makes_a_dropout_and_the_clip_ramps_back_in() {
        let streamer = Streamer::manual();
        let n = stream::HEAD + 6 * stream::BLOCK;
        let (st, mem) = both("slow.wav", vec![vec![0.5; n]], 48_000, &streamer);
        let clip = ClipData::new("a".into(), 0, 0, n as u64);
        let whole = played(&clip, 48_000.0, &mem, 0.0, n, &[256], &streamer, |_| false);
        // The reader does nothing until a block past the head is due: the
        // head plays, then silence, counted once, until the reader catches up.
        let late = stream::HEAD + 1000;
        let out = played(&clip, 48_000.0, &st, 0.0, n, &[256], &streamer, |at| at + 256 >= late);
        let declick = (48_000.0 * DECLICK_SECONDS).round() as usize;
        assert!(out[..2 * stream::HEAD] == whole[..2 * stream::HEAD], "the head on time");
        let back = out[2 * stream::HEAD..].iter().position(|&x| x != 0.0).unwrap() / 2 + stream::HEAD;
        assert_eq!(back, late.div_ceil(256) * 256 + 1, "back in a callback after the reader read");
        assert_eq!(streamer.stats().dropouts(), 1);
        assert!(out[2 * (back + declick)..] == whole[2 * (back + declick)..], "ramped in, then as it was");
        assert!(out[2 * back] < whole[2 * back], "ramping in");
        // A reader stalled for longer than it reads ahead reads on from where
        // the clip has got to, not from where it stalled.
        let n = stream::HEAD + (stream::AHEAD + 8) * stream::BLOCK;
        let (st, _) = both("stalled.wav", vec![vec![0.5; n]], 48_000, &streamer);
        let clip = ClipData::new("a".into(), 0, 0, n as u64);
        let late = stream::HEAD + (stream::AHEAD + 3) * stream::BLOCK;
        let out = played(&clip, 48_000.0, &st, 0.0, n, &[256], &streamer, |at| at + 256 >= late);
        let back = out[2 * stream::HEAD..].iter().position(|&x| x != 0.0).unwrap() / 2 + stream::HEAD;
        assert_eq!(back, late.div_ceil(256) * 256 + 1, "back in a callback after the reader read");
        assert_eq!(streamer.stats().dropouts(), 2);
    }

    #[test]
    fn a_clip_started_past_its_head_waits_for_the_reader_and_ramps_in() {
        let streamer = Streamer::manual();
        let n = stream::HEAD + 6 * stream::BLOCK;
        let (st, mem) = both("partway.wav", vec![noise(n, 9)], 48_000, &streamer);
        let clip = ClipData::new("a".into(), 0, 0, n as u64);
        let from = (stream::HEAD + 3 * stream::BLOCK) as f64 + 0.5;
        let whole = played(&clip, 48_000.0, &mem, from, 4000, &[100], &streamer, |_| false);
        let out = played(&clip, 48_000.0, &st, from, 4000, &[100], &streamer, |_| true);
        assert!(out[..200].iter().all(|&x| x == 0.0), "nothing read in the first callback");
        let declick = (48_000.0 * DECLICK_SECONDS).round() as usize;
        assert!(out[200..].iter().take(4).any(|&x| x != 0.0) && out[200].abs() < 1e-9, "a ramp from silence");
        assert!(out[2 * (100 + declick)..] == whole[2 * (100 + declick)..], "then the clip where it is");
        // Waiting to start is not a dropout.
        assert_eq!(streamer.stats().dropouts(), 0);
    }

    #[test]
    fn a_streamed_voice_cut_off_and_taken_back_keeps_its_blocks() {
        let streamer = Streamer::manual();
        let n = stream::HEAD + 8 * stream::BLOCK;
        let (st, _) = both("kept.wav", vec![noise(n, 4)], 48_000, &streamer);
        let mut port = streamer.port();
        let mut p = Player::new(48_000.0);
        let list = |len: u64| ClipList::build(&[ClipData::new("a".into(), 0, 0, len)], |_| Some(Arc::clone(&st)));
        p.replace(Some(list(n as u64)), &mut |_| {});
        p.play(0, (stream::HEAD + stream::BLOCK) as f64);
        p.sync(&mut port, 0);
        streamer.step();
        port.begin();
        let mut out = vec![0.0; 2 * 64];
        p.render(&mut out, &mut port, 0);
        let lane = usize::from(p.voice.unwrap().lane);
        let asked = port.epoch(lane);
        assert!(asked != 0 && out.iter().any(|&x| x != 0.0));
        // New clips holding it: it plays on through the same lane and request.
        p.replace(Some(list(n as u64 - 10)), &mut |_| {});
        p.render(&mut out, &mut port, 0);
        assert_eq!((usize::from(p.voice.unwrap().lane), port.epoch(lane)), (lane, asked));
        // Cut off, it fades through its lane while the next clip takes the
        // other one; once both are gone the lanes are let go of.
        p.play(0, 0.0);
        let (v, t) = (p.voice.unwrap(), p.tail.unwrap());
        assert_eq!((usize::from(t.lane), t.stream), (lane, asked));
        assert_ne!(v.lane, t.lane);
        p.silence();
        p.render(&mut vec![0.0; 2 * 1000], &mut port, 0);
        p.sync(&mut port, 0);
        assert_eq!((port.epoch(0), port.epoch(1)), (0, 0));
    }

    fn audio(frames: usize) -> Arc<ClipAudio> {
        Arc::new(ClipAudio::new(vec![vec![0.5; frames]], 48_000).unwrap())
    }

    fn list(at: &[(u16, u16)]) -> Box<ClipList> {
        let clips: Vec<ClipData> = at.iter().map(|&(e, p)| ClipData::new(format!("{e}.{p}"), e, p, 1000)).collect();
        let a = audio(1000);
        ClipList::build(&clips, |_| Some(Arc::clone(&a)))
    }

    #[test]
    fn a_clip_a_project_may_not_hold_says_why() {
        let ok = ClipData::new("a.wav".into(), 0, 0, 10);
        assert_eq!(ok.problem(), None);
        for bad in [
            ClipData { pulse: MAX_PULSE, ..ok.clone() },
            ClipData { len: 0, ..ok.clone() },
            ClipData { start: MAX_CLIP_FRAMES, ..ok.clone() },
            ClipData { start: u64::MAX, ..ok.clone() },
            ClipData { fade_in: 11, ..ok.clone() },
            ClipData { fade_out: 11, ..ok.clone() },
            ClipData { gain_db: f32::NAN, ..ok.clone() },
            ClipData { gain_db: 1000.0, ..ok.clone() },
            ClipData { path: String::new(), ..ok.clone() },
            ClipData { path: "a\nb.wav".into(), ..ok.clone() },
        ] {
            assert!(bad.problem().is_some(), "{bad:?}");
        }
        let b = ClipData::new("b.wav".into(), 0, 1, 10);
        assert_eq!(list_problem(&[ok.clone(), b.clone()]), None);
        assert!(list_problem(&[b.clone(), ok.clone()]).is_some(), "out of order");
        assert!(list_problem(&[ok.clone(), ok.clone()]).is_some(), "in one place");
        assert!(list_problem(&vec![ok; MAX_CLIPS + 1]).is_some(), "too many");
    }

    #[test]
    fn a_wav_file_loads_as_a_clip_within_its_budget() {
        let (stereo, _) = wav::encode(&[0.5, -0.5, 0.25, -0.25], 2, 44_100, wav::SampleFormat::Float32, 0).unwrap();
        let a = read_limited(&mut std::io::Cursor::new(&stereo), 4).unwrap();
        assert_eq!((a.frames(), a.channels(), a.sample_rate(), a.cost()), (2, 2, 44_100, 4));
        assert_eq!((a.at(0, 1.0, 1.0, (0, 2)), a.at(1, 1.0, 1.0, (0, 2))), (0.25, -0.25));
        assert!(read_limited(&mut std::io::Cursor::new(&stereo), 3).unwrap_err().contains("values left"));
        let (three, _) = wav::encode(&[0.0; 6], 3, 48_000, wav::SampleFormat::Pcm16, 0).unwrap();
        assert!(read_limited(&mut std::io::Cursor::new(&three), 100).unwrap_err().contains("3 channels"));
        let mono = ClipAudio::new(vec![vec![0.0, 0.5, -1.0]], 48_000).unwrap();
        assert_eq!(mono.at(1, 2.0, 1.0, (0, 3)), -1.0, "a mono clip plays on both sides");
        assert_eq!(mono.peak(0, 3), 1.0);
        assert!(ClipAudio::new(vec![vec![0.0; 3], vec![0.0; 2]], 48_000).is_err());
    }

    #[test]
    fn a_list_finds_its_clips_and_follows_song_entries() {
        let mut l = list(&[(0, 0), (0, 10), (2, 5)]);
        assert_eq!([l.first_from(0, 0), l.first_from(0, 1), l.first_from(1, 0), l.first_from(3, 0)], [0, 1, 2, 3]);
        l.insert_entry(1);
        assert_eq!(l.clips().iter().map(Placed::at).collect::<Vec<_>>(), [(0, 0), (0, 10), (3, 5)]);
        let mut swaps = Vec::new();
        l.remove_entry(0, &mut |a, b| swaps.push((a, b)));
        assert_eq!(l.clips().iter().map(Placed::at).collect::<Vec<_>>(), [(2, 5)]);
        assert_eq!(swaps, [(0, 2)]);
        assert_eq!(l.clips.len(), 3, "nothing freed");
    }

    #[test]
    fn a_voice_follows_its_clip_when_an_entry_before_goes() {
        let mut p = Player::new(48_000.0);
        p.replace(Some(list(&[(0, 0), (1, 0), (2, 0)])), &mut |_| panic!("nothing to give back"));
        p.play(2, 0.0);
        // Heard, so a cut fades.
        render(&mut p, &mut [0.0; 2 * 10]);
        p.remove_entry(0);
        assert_eq!(p.playing().map(|(k, _)| k), Some(1));
        assert_eq!(p.list().unwrap().clips()[1].at(), (1, 0));
        // Its own entry going cuts it off, fading.
        p.remove_entry(1);
        assert_eq!(p.playing(), None);
        assert!(p.is_active());
        let mut out = vec![0.0; 2 * 200];
        render(&mut p, &mut out);
        assert!(out[0] > 0.0 && out[2 * 150..].iter().all(|&x| x == 0.0));
        assert!(!p.is_active());
    }

    #[test]
    fn a_list_replaced_mid_fade_goes_back_once_the_fade_is_over() {
        let mut p = Player::new(48_000.0);
        p.replace(Some(list(&[(0, 0)])), &mut |_| panic!("nothing to give back"));
        p.play(0, 0.0);
        render(&mut p, &mut [0.0; 2 * 10]);
        let mut back = 0;
        p.replace(Some(list(&[(0, 5)])), &mut |_| back += 1);
        assert_eq!(back, 0, "the old list plays on while it fades");
        assert!(p.take_old().is_none());
        let mut out = vec![0.0; 2 * 200];
        render(&mut p, &mut out);
        assert!(p.take_old().is_some());
        assert!(p.take_old().is_none());
        let [list, old] = p.take_all();
        assert!(list.is_some() && old.is_none());
    }

    #[test]
    fn playing_where_it_already_plays_changes_nothing() {
        let mut p = Player::new(48_000.0);
        p.replace(Some(list(&[(0, 0)])), &mut |_| {});
        p.play(0, 0.0);
        let mut out = vec![0.0; 2 * 100];
        render(&mut p, &mut out);
        p.play(0, 100.0);
        assert!(p.tail.is_none(), "no cut");
        p.play(0, 500.0);
        assert!(p.tail.is_some(), "a jump is a cut");
    }

    #[test]
    fn a_file_read_further_apart_than_its_frames_is_low_passed_first() {
        // 30 kHz and 5 kHz tones at 96 kHz, played at 48 kHz: the first
        // would fold back to 18 kHz.
        let tone = |f: f32| -> Vec<f32> {
            (0..9600).map(|i| (std::f32::consts::TAU * f * i as f32 / 96_000.0).sin() * 0.5).collect()
        };
        let rms = |f: f32| {
            let a = Arc::new(ClipAudio::new(vec![tone(f)], 96_000).unwrap());
            let mut p = Player::new(48_000.0);
            p.replace(
                Some(ClipList::build(&[ClipData::new("t".into(), 0, 0, 9600)], |_| Some(Arc::clone(&a)))),
                &mut |_| {},
            );
            p.play(0, 0.0);
            let mut out = vec![0.0; 2 * 4800];
            render(&mut p, &mut out);
            let mid = &out[2 * 1000..2 * 3800];
            (mid.iter().map(|x| x * x).sum::<f32>() / mid.len() as f32).sqrt()
        };
        assert!(rms(30_000.0) < 0.01, "{}", rms(30_000.0));
        assert!((rms(5_000.0) - 0.5 / 2f32.sqrt()).abs() < 0.01, "{}", rms(5_000.0));
    }

    #[test]
    fn a_fade_under_way_goes_on_when_the_clips_are_taken_away_again() {
        let mut p = Player::new(48_000.0);
        p.replace(Some(list(&[(0, 0)])), &mut |_| {});
        p.play(0, 0.0);
        let mut out = vec![0.0; 2 * 48];
        render(&mut p, &mut out);
        let mut back = 0;
        p.replace(None, &mut |_| back += 1);
        let mut out = vec![0.0; 2 * 48];
        render(&mut p, &mut out);
        p.replace(None, &mut |_| back += 1);
        assert_eq!(back, 0, "the fading list is kept");
        let mut out = vec![0.0; 2 * 200];
        render(&mut p, &mut out);
        assert!(out[0] > 0.0 && out[0] < 0.5 * 0.7, "it fades on: {}", out[0]);
        // 3 ms is 144 frames, 48 of them gone.
        assert!(out[2 * 90] > 0.0 && out[2 * 96..].iter().all(|&x| x == 0.0));
        assert!(p.take_old().is_some() && !p.is_active());
    }

    #[test]
    fn new_clips_holding_the_clip_playing_leave_a_fade_under_way_alone() {
        let a = audio(1000);
        let two = || {
            let clips = [ClipData::new("a".into(), 0, 0, 1000), ClipData::new("b".into(), 0, 5, 1000)];
            ClipList::build(&clips, |_| Some(Arc::clone(&a)))
        };
        let render = |again: bool| {
            let mut p = Player::new(48_000.0);
            p.replace(Some(two()), &mut |_| {});
            p.play(0, 0.0);
            let mut out = vec![0.0; 2 * 300];
            render(&mut p, &mut out[..2 * 100]);
            p.play(1, 0.0);
            render(&mut p, &mut out[2 * 100..2 * 172]);
            if again {
                let mut back = 0;
                p.replace(Some(two()), &mut |_| back += 1);
                assert_eq!(back, 0, "the fade reads the list before");
            }
            render(&mut p, &mut out[2 * 172..]);
            out
        };
        assert_eq!(render(true), render(false));
    }

    #[test]
    fn a_file_read_through_the_low_pass_plays_nothing_outside_the_trim() {
        let mut audio = vec![0.0; 2000];
        audio[99] = 1.0;
        let a = Arc::new(ClipAudio::new(vec![audio], 96_000).unwrap());
        let mut p = Player::new(48_000.0);
        let c = ClipData { start: 100, ..ClipData::new("t".into(), 0, 0, 1000) };
        p.replace(Some(ClipList::build(&[c], |_| Some(Arc::clone(&a)))), &mut |_| {});
        p.play(0, 0.0);
        let mut out = vec![0.0; 2 * 100];
        render(&mut p, &mut out);
        assert!(out.iter().all(|&x| x == 0.0), "{:?}", &out[..8]);
    }

    #[test]
    fn a_clip_s_file_is_at_most_192_khz() {
        assert!(ClipAudio::new(vec![vec![0.0; 4]], MAX_RATE).is_ok());
        assert!(ClipAudio::new(vec![vec![0.0; 4]], MAX_RATE + 1).unwrap_err().contains("192000 Hz"));
        let (wav, _) = wav::encode(&[0.0; 4], 1, 384_000, wav::SampleFormat::Pcm16, 0).unwrap();
        assert!(read_limited(&mut std::io::Cursor::new(&wav), 100).unwrap_err().contains("384000 Hz"));
    }

    #[test]
    fn a_clip_cut_and_given_back_before_it_is_heard_fading_plays_on() {
        let a = audio(1000);
        let one = || ClipList::build(&[ClipData::new("a".into(), 0, 0, 1000)], |_| Some(Arc::clone(&a)));
        let render = |again: bool| {
            let mut p = Player::new(48_000.0);
            p.replace(Some(one()), &mut |_| {});
            p.play(0, 0.0);
            let mut out = vec![0.0; 2 * 300];
            render(&mut p, &mut out[..2 * 100]);
            if again {
                p.replace(None, &mut |_| {});
                p.replace(Some(one()), &mut |_| {});
            }
            render(&mut p, &mut out[2 * 100..]);
            out
        };
        assert_eq!(render(true), render(false));
    }

    #[test]
    fn a_clip_cut_before_it_is_heard_leaves_no_fade() {
        let mut p = Player::new(48_000.0);
        p.replace(Some(list(&[(0, 0)])), &mut |_| {});
        p.play(0, 0.0);
        p.silence();
        let mut out = vec![0.0; 2 * 300];
        render(&mut p, &mut out);
        assert!(out.iter().all(|&x| x == 0.0));
        assert!(!p.is_active());
    }

    #[test]
    fn new_clips_never_take_back_what_stop_cut_off() {
        let a = audio(1000);
        let one = |len| ClipList::build(&[ClipData::new("a".into(), 0, 0, len)], |_| Some(Arc::clone(&a)));
        let mut p = Player::new(48_000.0);
        p.replace(Some(one(1000)), &mut |_| {});
        p.play(0, 0.0);
        render(&mut p, &mut [0.0; 2 * 100]);
        p.silence();
        p.replace(None, &mut |_| {});
        p.replace(Some(one(1000)), &mut |_| {});
        assert_eq!(p.playing(), None, "stopped stays stopped");
        let mut out = vec![0.0; 2 * 300];
        render(&mut p, &mut out);
        assert!(out[0] > 0.0 && out[2 * 150..].iter().all(|&x| x == 0.0), "the fade Stop began");
    }
}
