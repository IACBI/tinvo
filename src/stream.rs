//! Clip files streamed from disk: long ones are not loaded whole but read
//! a block at a time, ahead of where they play.
//!
//! A [`Source`] is such a file, kept open from when it was loaded, so it
//! plays as it was then even if another file takes its name. Each clip on
//! one keeps its first [`HEAD`] frames in memory (a [`Head`], read when
//! the engine's clip list is built), so a clip reached by playback starts
//! on its frame whatever the disk does. The rest comes through a
//! [`StreamPort`], the engine's end of a [`Streamer`]: a voice asks for
//! its clip from a block on, the streamer's reader thread reads blocks into
//! buffers and hands them over, and the voice hands each back once it has
//! played past it. Buffers change hands only through the wait-free queues
//! of [`crate::rt::spsc`], so each is the reader's or the engine's alone,
//! and the audio thread never touches a file, locks or allocates. A block
//! not there when it is due plays silence and counts as a dropout.
//!
//! An offline render reads each block itself when it needs it
//! ([`StreamPort::offline`]), so it hears every frame.

use crate::engine::{MAX_FADING, MAX_TRACKS};
use crate::rt::spsc::{self, Consumer, Producer};
use crate::sample::clean;
use crate::wav;
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

/// A clip file holding more values than this (frames times channels, about
/// 44 s of stereo at 48 kHz) streams; smaller ones load whole.
pub const STREAM_VALUES: u64 = 1 << 22;
/// Frames of a clip a block holds, besides its margins.
pub const BLOCK: usize = 8192;
/// Frames read on either side of a block or a head: every frame the
/// interpolation or the low-pass takes for one inside it, for a file of up
/// to 57 times the output's rate (192 kHz played at 3.4 kHz; at 8 kHz it
/// takes 214). Further apart than that, the frames past the margin play as
/// silence.
pub const MARGIN: usize = 512;
/// The blocks of each clip's start it keeps in memory.
pub const HEAD_BLOCKS: u64 = 8;
/// The frames of each clip's start it keeps in memory.
pub const HEAD: usize = HEAD_BLOCKS as usize * BLOCK;
/// Blocks read ahead of a voice at most.
pub const AHEAD: usize = 32;
/// Seconds of its file read ahead of a voice at most: a file at a low rate
/// plays its blocks, and so gives their buffers back, slowly.
const AHEAD_SECONDS: usize = 6;
/// Blocks one engine's buffers hold together.
pub const BUFFERS: usize = 256;
/// The blocks a lane may always read ahead, out of [`RESERVE`] if need be.
const FIRST: usize = 2;
/// Buffers kept for lanes reading their first blocks.
const RESERVE: usize = 8 * FIRST;
/// Voices one engine streams at most: a clip playing and one fading out on
/// each track and each track fading out.
pub const LANES: usize = 2 * (MAX_TRACKS + MAX_FADING);
/// Frames each channel of a block's buffer holds.
pub const STRIDE: usize = BLOCK + 2 * MARGIN;
/// Frames each channel of a head holds.
pub const HEAD_STRIDE: usize = HEAD + 2 * MARGIN;

static NEXT_SOURCE: AtomicU64 = AtomicU64::new(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a streamer has seen go wrong, for the UI to show.
#[derive(Debug, Default)]
pub struct Stats {
    dropouts: AtomicU32,
    errors: AtomicU32,
    /// The last error, with the file it was about.
    last: Mutex<Option<String>>,
}

impl Stats {
    /// Times a voice that was playing found its next block not read yet.
    pub fn dropouts(&self) -> u32 {
        self.dropouts.load(Ordering::Relaxed)
    }

    /// Times a file it streams failed to read, or its reader to start.
    pub fn errors(&self) -> u32 {
        self.errors.load(Ordering::Relaxed)
    }

    /// The last of those errors, with why.
    pub fn last_error(&self) -> Option<String> {
        lock(&self.last).clone()
    }

    fn fail(&self, why: String) {
        *lock(&self.last) = Some(why);
        self.errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// A WAV file clips stream from.
#[derive(Debug)]
pub struct Source {
    id: u64,
    path: String,
    info: wav::Info,
    file: Mutex<File>,
    /// Each clip's head by where in the file the clip starts, while a clip
    /// list holds it.
    heads: Mutex<HashMap<u64, Weak<Head>>>,
    error: Mutex<Option<String>>,
    stats: Arc<Stats>,
}

impl Source {
    pub fn frames(&self) -> u64 {
        self.info.frames
    }

    pub fn sample_rate(&self) -> u32 {
        self.info.sample_rate
    }

    pub fn channels(&self) -> usize {
        usize::from(self.info.channels)
    }

    /// The first read of it that failed, with why.
    pub fn error(&self) -> Option<String> {
        lock(&self.error).clone()
    }

    fn fail(&self, why: String) {
        let mut e = lock(&self.error);
        if e.is_none() {
            *e = Some(why.clone());
        }
        self.stats.fail(why);
    }

    /// Reads `frames` frames of the file from frame `from` into `out`,
    /// each channel `stride` values after the one before, cleaned as a
    /// loaded clip's are; frames before its start or past its end are
    /// zeros. A failure is also kept for [`Source::error`].
    pub fn read(&self, from: i64, frames: usize, out: &mut [f32], stride: usize) -> Result<(), String> {
        self.read_within(from, frames, out, stride, (i64::MIN, i64::MAX))
    }

    /// [`Source::read`], reading only the frames in `within` (from, to):
    /// the others are zeros too.
    pub fn read_within(
        &self,
        from: i64,
        frames: usize,
        out: &mut [f32],
        stride: usize,
        within: (i64, i64),
    ) -> Result<(), String> {
        let ch = self.channels();
        assert!(frames <= stride && out.len() >= ch * stride, "room for what is read");
        for c in 0..ch {
            out[c * stride..c * stride + frames].fill(0.0);
        }
        let total = i64::try_from(self.info.frames).unwrap_or(i64::MAX);
        let (lo, hi) = (within.0.max(0), within.1.min(total));
        let (a, b) = (from.clamp(lo, hi.max(lo)), from.saturating_add(frames as i64).clamp(lo, hi.max(lo)));
        if a >= b {
            return Ok(());
        }
        let mut at = (a - from) as usize;
        let mut file = lock(&self.file);
        let read = wav::read_range(&mut *file, &self.info, a as u64, (b - a) as u64, |block| {
            for f in block.chunks_exact(ch) {
                for (c, &x) in f.iter().enumerate() {
                    out[c * stride + at] = clean(x);
                }
                at += 1;
            }
        });
        read.map_err(|e| {
            let why = format!("{}: {e}", self.path);
            self.fail(why.clone());
            why
        })
    }

    /// The head of a clip starting at frame `start` of the file, read now
    /// unless a clip list still holds it. Reads the file: never on the
    /// audio thread.
    pub fn head(&self, start: u64) -> Result<Arc<Head>, String> {
        let mut heads = lock(&self.heads);
        if let Some(h) = heads.get(&start).and_then(Weak::upgrade) {
            return Ok(h);
        }
        heads.retain(|_, w| w.strong_count() > 0);
        let mut data = vec![0.0; self.channels() * HEAD_STRIDE];
        let from = i64::try_from(start).unwrap_or(i64::MAX) - MARGIN as i64;
        self.read(from, HEAD_STRIDE, &mut data, HEAD_STRIDE)?;
        let h = Arc::new(Head { data: data.into_boxed_slice() });
        heads.insert(start, Arc::downgrade(&h));
        Ok(h)
    }
}

/// A streamed clip's first [`HEAD`] frames, and [`MARGIN`] on either
/// side, each channel [`HEAD_STRIDE`] frames long.
#[derive(Debug, PartialEq)]
pub struct Head {
    data: Box<[f32]>,
}

impl Head {
    pub fn data(&self) -> &[f32] {
        &self.data
    }
}

/// What the values of a head take of the project's budget: frames times
/// channels.
pub fn head_cost(channels: usize) -> usize {
    HEAD_STRIDE * channels
}

/// Block buffers, each of them the reader's or the engine's: whoever holds
/// its index, which passes between them only through spsc queues.
struct Buffers(Box<[UnsafeCell<Vec<f32>>]>);

// SAFETY: a buffer is touched only by the side holding its index. Indices
// move between the reader and the engine only through spsc queues, whose
// release/acquire pairs make everything one side did to a buffer happen
// before the other side gets it.
unsafe impl Sync for Buffers {}
unsafe impl Send for Buffers {}

impl Buffers {
    fn new() -> Arc<Self> {
        Arc::new(Self((0..BUFFERS).map(|_| UnsafeCell::new(Vec::new())).collect()))
    }

    /// SAFETY: the caller holds buffer `i`, for as long as the slice lives.
    unsafe fn read(&self, i: u16) -> &[f32] {
        // SAFETY: as the caller promises.
        unsafe { &*self.0[usize::from(i)].get() }
    }

    /// SAFETY: the caller holds buffer `i`, and nothing else borrows it.
    #[allow(clippy::mut_from_ref)]
    unsafe fn write(&self, i: u16) -> &mut Vec<f32> {
        // SAFETY: as the caller promises.
        unsafe { &mut *self.0[usize::from(i)].get() }
    }
}

/// A voice's call for its clip's blocks from `first` on, or (`source` 0)
/// for none.
#[derive(Clone, Copy, Debug, Default)]
struct Request {
    lane: u16,
    epoch: u64,
    source: u64,
    start: u64,
    /// The clip's frames from `start`: no block past them is read.
    len: u64,
    first: u64,
    /// Only a new `len` for the request `epoch` names.
    resize: bool,
}

/// A block read for a lane's request.
#[derive(Clone, Copy, Debug)]
struct Filled {
    lane: u16,
    epoch: u64,
    block: u64,
    buf: u16,
    failed: bool,
}

/// A buffer given back.
#[derive(Clone, Copy, Debug)]
struct Returned {
    lane: u16,
    epoch: u64,
    buf: u16,
}

/// A block a lane holds.
#[derive(Clone, Copy, Debug)]
struct Held {
    block: u64,
    buf: u16,
    failed: bool,
}

/// A voice's blocks on the engine's side: what it asked for last (`epoch`
/// 0 for nothing), and the blocks of that it holds, by block modulo
/// [`AHEAD`]: the reader never has more than that many of a request out.
#[derive(Clone, Copy, Debug)]
struct Lane {
    epoch: u64,
    window: [Option<Held>; AHEAD],
    /// A request the queue had no room for, sent again next callback.
    pending: Option<Request>,
}

const IDLE: Lane = Lane { epoch: 0, window: [None; AHEAD], pending: None };

struct Live {
    requests: Producer<Request>,
    filled: Consumer<Filled>,
    returns: Producer<Returned>,
    buffers: Arc<Buffers>,
    lanes: Box<[Lane]>,
}

impl Live {
    fn give_back(&mut self, lane: usize) {
        let l = &mut self.lanes[lane];
        for h in l.window.iter_mut().filter_map(Option::take) {
            // Room for every buffer there is: none is lost.
            let pushed = self.returns.push(Returned { lane: lane as u16, epoch: l.epoch, buf: h.buf });
            debug_assert!(pushed.is_ok(), "the return queue holds every buffer");
        }
    }

    fn send(&mut self, lane: usize, r: Request) {
        self.lanes[lane].pending = self.requests.push(r).err();
    }
}

/// A lane of an offline port: the one block it read last.
#[derive(Debug, Default)]
struct OfflineLane {
    epoch: u64,
    source: Option<Arc<Source>>,
    start: u64,
    len: u64,
    block: Option<u64>,
    failed: bool,
    data: Vec<f32>,
}

enum Kind {
    /// No streamer: only heads play.
    None,
    Live(Box<Live>),
    Offline(Box<[OfflineLane]>, Option<String>),
}

/// What a voice finds of a block.
pub enum Fetch<'a> {
    /// Each channel [`STRIDE`] frames, from the clip's frame [`MARGIN`]
    /// before the block.
    Ready(&'a [f32]),
    /// Not read yet.
    Missing,
    /// Its file could not be read there.
    Failed,
}

/// The engine's end of a [`Streamer`]: lanes for the voices that stream,
/// each identified by its index (below [`LANES`]). Every method is
/// real-time safe for a live port; an offline one reads files.
pub struct StreamPort {
    kind: Kind,
    next_epoch: u64,
    stats: Arc<Stats>,
}

impl std::fmt::Debug for StreamPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.kind {
            Kind::None => "none",
            Kind::Live(_) => "live",
            Kind::Offline(..) => "offline",
        };
        f.debug_struct("StreamPort").field("kind", &kind).field("next_epoch", &self.next_epoch).finish()
    }
}

impl Default for StreamPort {
    fn default() -> Self {
        Self::none()
    }
}

impl StreamPort {
    /// A port with no streamer: streamed clips play their heads only.
    pub fn none() -> Self {
        Self { kind: Kind::None, next_epoch: 0, stats: Arc::default() }
    }

    /// A port for an offline render, which reads each block when it is
    /// first needed, on the thread rendering.
    pub fn offline() -> Self {
        let lanes = (0..LANES).map(|_| OfflineLane::default()).collect();
        Self { kind: Kind::Offline(lanes, None), next_epoch: 0, stats: Arc::default() }
    }

    /// The first read an offline port could not make, with why.
    pub fn error(&self) -> Option<&str> {
        match &self.kind {
            Kind::Offline(_, e) => e.as_deref(),
            _ => None,
        }
    }

    /// Takes in what the reader read; once each callback, before any voice
    /// reads.
    pub fn begin(&mut self) {
        let Kind::Live(live) = &mut self.kind else { return };
        // Requests first, so the reader stops reading for what they replace.
        for i in 0..live.lanes.len() {
            if let Some(r) = live.lanes[i].pending {
                live.send(i, r);
            }
        }
        // At most a pool's worth: the reader may fill a buffer again while
        // this gives back others.
        for _ in 0..BUFFERS {
            let Some(f) = live.filled.pop() else { break };
            let lane = &mut live.lanes[usize::from(f.lane)];
            if f.epoch == lane.epoch && lane.epoch != 0 {
                let slot = &mut lane.window[f.block as usize % AHEAD];
                if slot.is_none() {
                    *slot = Some(Held { block: f.block, buf: f.buf, failed: f.failed });
                    continue;
                }
            }
            let pushed = live.returns.push(Returned { lane: f.lane, epoch: f.epoch, buf: f.buf });
            debug_assert!(pushed.is_ok(), "the return queue holds every buffer");
        }
    }

    /// What lane `lane` asked for last, or 0.
    pub fn epoch(&self, lane: usize) -> u64 {
        match &self.kind {
            Kind::None => 0,
            Kind::Live(live) => live.lanes[lane].epoch,
            Kind::Offline(lanes, _) => lanes[lane].epoch,
        }
    }

    /// Asks for the blocks of a clip `len` frames long from frame `start`
    /// of `source`, from block `first` of the clip on, in place of what
    /// lane `lane` asked for before. Returns the request's epoch (never 0).
    pub fn start(&mut self, lane: usize, source: &Arc<Source>, start: u64, len: u64, first: u64) -> u64 {
        self.next_epoch += 1;
        let epoch = self.next_epoch;
        match &mut self.kind {
            Kind::None => {}
            Kind::Live(live) => {
                live.give_back(lane);
                live.lanes[lane].epoch = epoch;
                live.send(
                    lane,
                    Request { lane: lane as u16, epoch, source: source.id, start, len, first, resize: false },
                );
            }
            Kind::Offline(lanes, _) => {
                let l = &mut lanes[lane];
                (l.epoch, l.start, l.len, l.block) = (epoch, start, len, None);
                // Cloned on the render thread: offline.
                l.source = Some(Arc::clone(source));
            }
        }
        epoch
    }

    /// The clip lane `lane` streams for request `epoch` is `len` frames long
    /// now (its end trimmed while it plays): the reader reads up to its new
    /// end, keeping what it has read.
    pub fn resize(&mut self, lane: usize, epoch: u64, len: u64) {
        match &mut self.kind {
            Kind::None => {}
            Kind::Live(live) => {
                let l = &mut live.lanes[lane];
                if l.epoch != epoch || epoch == 0 {
                    return;
                }
                // A request still to send carries the length itself.
                if let Some(p) = l.pending.as_mut().filter(|p| p.epoch == epoch) {
                    p.len = len;
                    return;
                }
                let r = Request { lane: lane as u16, epoch, len, resize: true, ..Request::default() };
                live.send(lane, r);
            }
            Kind::Offline(lanes, _) => {
                let l = &mut lanes[lane];
                if l.epoch == epoch && epoch != 0 {
                    (l.len, l.block) = (len, None);
                }
            }
        }
    }

    /// Lets go of what lane `lane` asked for.
    pub fn stop(&mut self, lane: usize) {
        match &mut self.kind {
            Kind::None => {}
            Kind::Live(live) => {
                if live.lanes[lane].epoch == 0 {
                    return;
                }
                live.give_back(lane);
                self.next_epoch += 1;
                live.lanes[lane].epoch = 0;
                live.send(lane, Request { lane: lane as u16, epoch: self.next_epoch, ..Request::default() });
            }
            Kind::Offline(lanes, _) => {
                if lanes[lane].epoch != 0 {
                    let l = &mut lanes[lane];
                    (l.epoch, l.block) = (0, None);
                    l.source = None;
                }
            }
        }
    }

    /// Gives back the blocks of request `epoch` on lane `lane` before
    /// `block`: its voice has played past them.
    pub fn advance(&mut self, lane: usize, epoch: u64, block: u64) {
        let Kind::Live(live) = &mut self.kind else { return };
        let l = &mut live.lanes[lane];
        if l.epoch != epoch || epoch == 0 {
            return;
        }
        for slot in &mut l.window {
            if let Some(h) = slot.filter(|h| h.block < block) {
                *slot = None;
                let pushed = live.returns.push(Returned { lane: lane as u16, epoch, buf: h.buf });
                debug_assert!(pushed.is_ok(), "the return queue holds every buffer");
            }
        }
    }

    /// Block `block` of request `epoch` on lane `lane`.
    pub fn get(&mut self, lane: usize, epoch: u64, block: u64) -> Fetch<'_> {
        match &mut self.kind {
            Kind::None => Fetch::Missing,
            Kind::Live(live) => {
                let l = &live.lanes[lane];
                match l.window[block as usize % AHEAD] {
                    Some(h) if l.epoch == epoch && epoch != 0 && h.block == block => {
                        if h.failed {
                            Fetch::Failed
                        } else {
                            // SAFETY: the lane holds the buffer until it gives it
                            // back, which takes `&mut self`.
                            Fetch::Ready(unsafe { live.buffers.read(h.buf) })
                        }
                    }
                    _ => Fetch::Missing,
                }
            }
            Kind::Offline(lanes, error) => {
                let l = &mut lanes[lane];
                let Some(s) = l.source.as_ref().filter(|_| l.epoch == epoch && epoch != 0) else {
                    return Fetch::Missing;
                };
                if l.block != Some(block) {
                    l.data.resize(s.channels() * STRIDE, 0.0);
                    let from = (l.start + block * BLOCK as u64) as i64 - MARGIN as i64;
                    l.failed = match s.read_within(from, STRIDE, &mut l.data, STRIDE, clip_frames(l.start, l.len)) {
                        Ok(()) => false,
                        Err(e) => {
                            error.get_or_insert(e);
                            true
                        }
                    };
                    l.block = Some(block);
                }
                if l.failed { Fetch::Failed } else { Fetch::Ready(&l.data) }
            }
        }
    }

    /// Whether it reads each block when it is asked for it (offline), so a
    /// voice needs no head.
    pub fn reads_itself(&self) -> bool {
        matches!(self.kind, Kind::Offline(..))
    }

    /// Counts a dropout: a voice playing found its next block not read.
    pub fn dropout(&self) {
        self.stats.dropouts.fetch_add(1, Ordering::Relaxed);
    }
}

/// A lane on the reader's side: what it reads, and how far.
#[derive(Debug, Default)]
struct ReadLane {
    epoch: u64,
    source: Option<Arc<Source>>,
    start: u64,
    len: u64,
    /// The next block to read, and the clip's blocks up to its end or its
    /// file's.
    next: u64,
    end: u64,
    /// Blocks of this request read and not given back.
    out: usize,
}

impl ReadLane {
    /// The most blocks it reads ahead, buffers allowing.
    fn ahead(&self) -> usize {
        let rate = self.source.as_ref().map_or(0, |s| s.sample_rate() as usize);
        (AHEAD_SECONDS * rate).div_ceil(BLOCK).clamp(FIRST, AHEAD)
    }

    /// The clip's blocks, up to its end or its file's.
    fn blocks(&self) -> u64 {
        let frames = self.source.as_ref().map_or(0, |s| s.frames().saturating_sub(self.start).min(self.len));
        frames.div_ceil(BLOCK as u64)
    }
}

/// The frames of its file a clip `len` frames long from frame `start` may
/// take, margins included: an offline read reaches no further.
fn clip_frames(start: u64, len: u64) -> (i64, i64) {
    let start = i64::try_from(start).unwrap_or(i64::MAX);
    let end = start.saturating_add(i64::try_from(len).unwrap_or(i64::MAX));
    (start.saturating_sub(MARGIN as i64), end.saturating_add(MARGIN as i64))
}

/// A port on the reader's side.
struct ReaderPort {
    requests: Consumer<Request>,
    filled: Producer<Filled>,
    returns: Consumer<Returned>,
    buffers: Arc<Buffers>,
    free: Vec<u16>,
    lanes: Vec<ReadLane>,
    /// The lane to look at first when lanes have as many blocks out.
    turn: usize,
}

impl ReaderPort {
    /// Whether its engine has let go of it.
    fn gone(&self) -> bool {
        Arc::strong_count(&self.buffers) == 1
    }

    fn take_messages(&mut self, sources: &HashMap<u64, Weak<Source>>) {
        while let Some(r) = self.returns.pop() {
            self.free.push(r.buf);
            let l = &mut self.lanes[usize::from(r.lane)];
            if l.epoch == r.epoch {
                l.out = l.out.saturating_sub(1);
            }
        }
        while let Some(q) = self.requests.pop() {
            let l = &mut self.lanes[usize::from(q.lane)];
            if q.resize {
                if l.epoch == q.epoch {
                    l.len = q.len;
                    l.end = l.blocks();
                }
                continue;
            }
            let source = sources.get(&q.source).and_then(Weak::upgrade);
            *l = ReadLane { epoch: q.epoch, source, start: q.start, len: q.len, next: q.first, end: 0, out: 0 };
            l.end = l.blocks();
        }
    }

    /// Reads a block for the lane with fewest read ahead; whether it had one
    /// to read and a buffer to read it into. While many lanes want blocks,
    /// each reads ahead less, so the buffers go round them all: one lane
    /// that starts while the others hold every buffer gets those they give
    /// back.
    fn read_one(&mut self) -> bool {
        let Some(&buf) = self.free.last() else { return false };
        // Lanes reading or holding blocks share the pool, with room kept for
        // one more; past its first blocks, a lane leaves the last few
        // buffers to lanes that have none yet.
        let active = self.lanes.iter().filter(|l| l.source.is_some() && (l.next < l.end || l.out > 0)).count();
        let cap = (BUFFERS / (active + 1)).clamp(FIRST, AHEAD);
        let free = self.free.len();
        let ready = |l: &&ReadLane| {
            l.source.is_some() && l.next < l.end && l.out < cap.min(l.ahead()) && (l.out < FIRST || free > RESERVE)
        };
        // Fewest out first, and among those, round from the lane after the
        // last one read for: no lane waits on others for good.
        let n = self.lanes.len();
        let turn = self.turn;
        let Some(i) = self
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| ready(l))
            .min_by_key(|&(i, l)| (l.out, (i + n - turn) % n))
            .map(|(i, _)| i)
        else {
            return false;
        };
        self.turn = (i + 1) % n;
        self.free.pop();
        let l = &mut self.lanes[i];
        let s = l.source.as_ref().expect("a lane with blocks to read has a source");
        // SAFETY: the buffer was on the free list: the reader's alone.
        let data = unsafe { self.buffers.write(buf) };
        data.resize(s.channels() * STRIDE, 0.0);
        let from = i64::try_from(l.start + l.next * BLOCK as u64).unwrap_or(i64::MAX) - MARGIN as i64;
        // The whole block, whatever the clip's end: new clips may move its end
        // on while what is read here is still to play.
        let failed = s.read(from, STRIDE, data, STRIDE).is_err();
        let filled = Filled { lane: i as u16, epoch: l.epoch, block: l.next, buf, failed };
        let pushed = self.filled.push(filled);
        debug_assert!(pushed.is_ok(), "the filled queue holds every buffer");
        l.next += 1;
        l.out += 1;
        true
    }

    fn busy(&self) -> bool {
        self.lanes.iter().any(|l| l.source.is_some())
    }
}

struct Inner {
    sources: Mutex<HashMap<u64, Weak<Source>>>,
    /// The reader's ports, locked through a pass and its reads.
    ports: Mutex<Vec<ReaderPort>>,
    /// Ports given out since, which the next pass takes in: giving one out
    /// never waits for a read.
    incoming: Mutex<Vec<ReaderPort>>,
    stats: Arc<Stats>,
    stop: AtomicBool,
    started: AtomicBool,
}

impl Inner {
    /// One pass: takes in the engines' messages, then reads up to `blocks`
    /// blocks round the ports. Returns whether it read any, and whether a
    /// voice is streaming.
    fn pass(&self, blocks: usize) -> (bool, bool) {
        let mut ports = lock(&self.ports);
        ports.append(&mut lock(&self.incoming));
        ports.retain(|p| !p.gone());
        {
            let sources = lock(&self.sources);
            for p in ports.iter_mut() {
                p.take_messages(&sources);
            }
        }
        let mut read = 0;
        while read < blocks {
            let before = read;
            for p in ports.iter_mut() {
                // A port let go of, or the streamer, between two reads.
                if read < blocks && !self.stop.load(Ordering::Relaxed) && !p.gone() && p.read_one() {
                    read += 1;
                }
            }
            if read == before {
                break;
            }
        }
        (read > 0, ports.iter().any(ReaderPort::busy))
    }
}

/// Reads streamed clip files for the engines given its ports, on a thread
/// of its own started with the first file it streams.
pub struct Streamer {
    inner: Arc<Inner>,
    /// Whether it starts a reader thread (otherwise [`Streamer::step`]
    /// does its reading).
    spawn: bool,
}

impl std::fmt::Debug for Streamer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Streamer").field("spawn", &self.spawn).finish_non_exhaustive()
    }
}

impl Default for Streamer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Streamer {
    fn drop(&mut self) {
        // Not joined: it may be inside a slow read. It ends after it.
        self.inner.stop.store(true, Ordering::Relaxed);
    }
}

impl Streamer {
    /// A streamer whose reader thread starts with the first file it streams.
    pub fn new() -> Self {
        Self::with_thread(true)
    }

    /// One that reads only when [`Streamer::step`] is called.
    pub fn manual() -> Self {
        Self::with_thread(false)
    }

    fn with_thread(spawn: bool) -> Self {
        let inner = Inner {
            sources: Mutex::default(),
            ports: Mutex::default(),
            incoming: Mutex::default(),
            stats: Arc::default(),
            stop: AtomicBool::new(false),
            started: AtomicBool::new(false),
        };
        Self { inner: Arc::new(inner), spawn }
    }

    pub fn stats(&self) -> &Arc<Stats> {
        &self.inner.stats
    }

    /// A port for an engine to stream through.
    pub fn port(&self) -> StreamPort {
        let (requests, requests_rx) = spsc::channel(4 * LANES);
        let (filled_tx, filled) = spsc::channel(BUFFERS);
        let (returns, returns_rx) = spsc::channel(BUFFERS);
        let buffers = Buffers::new();
        let mut incoming = lock(&self.inner.incoming);
        // Those no reader took in, let go of since.
        incoming.retain(|p| !p.gone());
        incoming.push(ReaderPort {
            requests: requests_rx,
            filled: filled_tx,
            returns: returns_rx,
            buffers: Arc::clone(&buffers),
            free: (0..BUFFERS as u16).rev().collect(),
            lanes: (0..LANES).map(|_| ReadLane::default()).collect(),
            turn: 0,
        });
        let live = Live { requests, filled, returns, buffers, lanes: vec![IDLE; LANES].into_boxed_slice() };
        StreamPort { kind: Kind::Live(Box::new(live)), next_epoch: 0, stats: Arc::clone(&self.inner.stats) }
    }

    /// Streams the WAV file `file` (at `path`, with header `info`).
    pub fn source(&self, path: String, file: File, info: wav::Info) -> Arc<Source> {
        let id = NEXT_SOURCE.fetch_add(1, Ordering::Relaxed);
        let s = Arc::new(Source {
            id,
            path,
            info,
            file: Mutex::new(file),
            heads: Mutex::default(),
            error: Mutex::default(),
            stats: Arc::clone(&self.inner.stats),
        });
        let mut sources = lock(&self.inner.sources);
        sources.retain(|_, w| w.strong_count() > 0);
        sources.insert(id, Arc::downgrade(&s));
        drop(sources);
        if self.spawn && !self.inner.started.swap(true, Ordering::Relaxed) {
            let inner = Arc::clone(&self.inner);
            let spawned = std::thread::Builder::new().name("clip reader".into()).spawn(move || read_on(&inner));
            if let Err(e) = spawned {
                self.inner.started.store(false, Ordering::Relaxed);
                self.inner.stats.fail(format!("the clip reader could not start: {e}"));
            }
        }
        s
    }

    /// Takes in the engines' messages and reads every block they wait for
    /// that there are buffers for. Returns whether it read any.
    pub fn step(&self) -> bool {
        let mut any = false;
        while self.inner.pass(usize::MAX).0 {
            any = true;
        }
        any
    }
}

/// The reader thread: reads while there is reading to do, and waits a
/// little between passes otherwise, less while a voice streams.
fn read_on(inner: &Inner) {
    while !inner.stop.load(Ordering::Relaxed) {
        let (read, busy) = inner.pass(8);
        if !read {
            std::thread::sleep(if busy { Duration::from_millis(2) } else { Duration::from_millis(20) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV file of `channels` (frame `i` of channel `c` is `c * 0.5 +
    /// i / 2^20`), streamed by `streamer`.
    fn source(name: &str, frames: usize, channels: u16, streamer: &Streamer) -> Arc<Source> {
        source_at(name, frames, channels, 48_000, streamer)
    }

    /// [`source`], the file at `rate`.
    fn source_at(name: &str, frames: usize, channels: u16, rate: u32, streamer: &Streamer) -> Arc<Source> {
        let dir = std::env::temp_dir().join(format!("tinvo-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let data: Vec<f32> = (0..frames).flat_map(|i| (0..channels).map(move |c| value(c, i as i64))).collect();
        wav::write_file(&path, &data, channels, rate, wav::SampleFormat::Float32).unwrap();
        let mut file = File::open(&path).unwrap();
        let info = wav::read_info(&mut file).unwrap();
        streamer.source(path.display().to_string(), file, info)
    }

    fn value(c: u16, i: i64) -> f32 {
        f32::from(c) * 0.5 + i as f32 / (1 << 20) as f32
    }

    /// Whether `d` holds the block of a clip from frame `start`, each of
    /// `channels` frames of a file `frames` long, zeros outside it.
    fn holds(d: &[f32], start: u64, block: u64, channels: u16, frames: i64) -> bool {
        let from = (start + block * BLOCK as u64) as i64 - MARGIN as i64;
        (0..channels).all(|c| {
            (0..STRIDE).all(|k| {
                let i = from + k as i64;
                let want = if (0..frames).contains(&i) { value(c, i) } else { 0.0 };
                d[usize::from(c) * STRIDE + k] == want
            })
        })
    }

    #[test]
    fn a_source_reads_its_frames_with_zeros_around_them() {
        let streamer = Streamer::manual();
        let s = source("edges.wav", 10, 2, &streamer);
        assert_eq!((s.frames(), s.channels(), s.sample_rate()), (10, 2, 48_000));
        let mut out = vec![9.0; 2 * 20];
        s.read(-3, 16, &mut out, 20).unwrap();
        for c in 0..2u16 {
            let ch = &out[usize::from(c) * 20..][..20];
            assert_eq!(&ch[..3], &[0.0; 3]);
            assert!((0..10).all(|i| ch[3 + i] == value(c, i as i64)));
            assert_eq!(&ch[13..16], &[0.0; 3]);
            // Past what was asked for, left alone.
            assert_eq!(&ch[16..], &[9.0; 4]);
        }
        s.read(50, 4, &mut out, 20).unwrap();
        assert_eq!(&out[..4], &[0.0; 4]);
        assert_eq!(s.error(), None);
    }

    #[test]
    fn a_clip_s_head_is_read_once_while_a_list_holds_it() {
        let streamer = Streamer::manual();
        let s = source("head.wav", 3 * BLOCK, 1, &streamer);
        let (a, b) = (s.head(100).unwrap(), s.head(100).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        let d = a.data();
        assert_eq!(d.len(), HEAD_STRIDE);
        // From MARGIN frames before the clip, the file's start a zero.
        assert!((0..HEAD_STRIDE).all(|k| {
            let i = 100 + k as i64 - MARGIN as i64;
            d[k] == if (0..3 * BLOCK as i64).contains(&i) { value(0, i) } else { 0.0 }
        }));
        assert!(!Arc::ptr_eq(&a, &s.head(101).unwrap()));
        assert_eq!(head_cost(2), 2 * HEAD_STRIDE);
    }

    #[test]
    fn the_reader_reads_ahead_of_a_voice_and_takes_back_what_it_played() {
        let streamer = Streamer::manual();
        let frames = (AHEAD + 10) * BLOCK + 77;
        let s = source("ahead.wav", frames, 2, &streamer);
        let mut port = streamer.port();
        let epoch = port.start(3, &s, 40, u64::MAX, 0);
        assert_eq!(port.epoch(3), epoch);
        assert!(matches!(port.get(3, epoch, 0), Fetch::Missing), "nothing read yet");
        assert!(streamer.step());
        port.begin();
        for j in 0..AHEAD as u64 {
            let Fetch::Ready(d) = port.get(3, epoch, j) else { panic!("block {j} read") };
            assert!(holds(d, 40, j, 2, frames as i64), "block {j}");
        }
        assert!(matches!(port.get(3, epoch, AHEAD as u64), Fetch::Missing), "no further than it may");
        assert!(!streamer.step(), "nothing more to read until blocks come back");
        // Played past five blocks: five more come, up to the file's end.
        port.advance(3, epoch, 5);
        assert!(matches!(port.get(3, epoch, 4), Fetch::Missing), "given back");
        streamer.step();
        port.begin();
        assert!((5..AHEAD as u64 + 5).all(|j| matches!(port.get(3, epoch, j), Fetch::Ready(_))));
        port.advance(3, epoch, 1000);
        streamer.step();
        port.begin();
        let last = (frames - 40).div_ceil(BLOCK) as u64 - 1;
        let Fetch::Ready(d) = port.get(3, epoch, last) else { panic!("the last block") };
        assert!(holds(d, 40, last, 2, frames as i64));
        assert!(matches!(port.get(3, epoch, last + 1), Fetch::Missing), "nothing past the file");
        // Another lane's request is another epoch.
        assert!(matches!(port.get(4, epoch, last), Fetch::Missing));
    }

    #[test]
    fn a_new_request_lets_go_of_the_blocks_of_the_last() {
        let streamer = Streamer::manual();
        let s = source("again.wav", 20 * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let first = port.start(0, &s, 0, u64::MAX, 0);
        streamer.step();
        port.begin();
        assert!(matches!(port.get(0, first, 2), Fetch::Ready(_)));
        let second = port.start(0, &s, 0, u64::MAX, 7);
        assert!(second > first);
        assert!(matches!(port.get(0, first, 2), Fetch::Missing), "the old request's blocks are gone");
        streamer.step();
        port.begin();
        assert!(matches!(port.get(0, second, 6), Fetch::Missing));
        let Fetch::Ready(d) = port.get(0, second, 7) else { panic!("from block 7") };
        assert!(holds(d, 0, 7, 1, 20 * BLOCK as i64));
        // Let go of, every buffer goes home.
        port.stop(0);
        assert_eq!(port.epoch(0), 0);
        streamer.step();
        let ports = lock(&streamer.inner.ports);
        assert_eq!(ports[0].free.len(), BUFFERS);
        assert!(!ports[0].busy());
    }

    #[test]
    fn buffers_go_round_the_voices_that_stream() {
        // More voices than buffers for each to read all it may ahead.
        let streamer = Streamer::manual();
        let s = source("shared.wav", 4 * AHEAD * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let lanes = BUFFERS / AHEAD * 2;
        let epochs: Vec<u64> = (0..lanes).map(|l| port.start(l, &s, 0, u64::MAX, 0)).collect();
        streamer.step();
        port.begin();
        let held: Vec<usize> = (0..lanes)
            .map(|l| (0..AHEAD as u64).take_while(|&j| matches!(port.get(l, epochs[l], j), Fetch::Ready(_))).count())
            .collect();
        assert!(held.iter().all(|&n| n == BUFFERS / (lanes + 1)), "{held:?}");
    }

    #[test]
    fn a_voice_starting_while_others_read_ahead_gets_blocks_at_once() {
        let streamer = Streamer::manual();
        let s = source("ninth.wav", 4 * AHEAD * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let ready = |port: &mut StreamPort, l: usize, e: u64| {
            (0..AHEAD as u64).take_while(|&j| matches!(port.get(l, e, j), Fetch::Ready(_))).count()
        };
        let epochs: Vec<u64> = (0..8).map(|l| port.start(l, &s, 0, u64::MAX, 0)).collect();
        streamer.step();
        port.begin();
        assert!((0..8).all(|l| ready(&mut port, l, epochs[l]) == BUFFERS / 9));
        // None of the eight has played past a block, and a ninth starts.
        let ninth = port.start(8, &s, 0, u64::MAX, 0);
        streamer.step();
        port.begin();
        // All but the buffers kept for voices that have none yet.
        assert_eq!(ready(&mut port, 8, ninth), BUFFERS - 8 * (BUFFERS / 9) - RESERVE);
    }

    #[test]
    fn a_voice_starting_after_others_filled_the_pool_gets_its_first_blocks() {
        // Each starts once the one before has read all it will.
        let streamer = Streamer::manual();
        let s = source("one-by-one.wav", AHEAD * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        for l in 0..9 {
            port.start(l, &s, 0, u64::MAX, 0);
            streamer.step();
        }
        let tenth = port.start(9, &s, 0, u64::MAX, 0);
        streamer.step();
        port.begin();
        assert!((0..FIRST as u64).all(|j| matches!(port.get(9, tenth, j), Fetch::Ready(_))));
    }

    #[test]
    fn a_slow_file_holds_no_more_than_a_few_seconds_of_blocks() {
        // Eight at 8 kHz, whose blocks last a second each: they would hold
        // the pool for half a minute.
        let streamer = Streamer::manual();
        let s = source_at("slow.wav", 2 * AHEAD * BLOCK, 1, 8_000, &streamer);
        let mut port = streamer.port();
        let epochs: Vec<u64> = (0..8).map(|l| port.start(l, &s, 0, u64::MAX, 0)).collect();
        streamer.step();
        port.begin();
        let ready = |port: &mut StreamPort, l: usize, e: u64| {
            (0..AHEAD as u64).take_while(|&j| matches!(port.get(l, e, j), Fetch::Ready(_))).count()
        };
        let most = (AHEAD_SECONDS * 8_000).div_ceil(BLOCK);
        assert!((0..8).all(|l| ready(&mut port, l, epochs[l]) == most));
        // Fast ones that start then read as far ahead as their share.
        let fast = source_at("fast.wav", 2 * AHEAD * BLOCK, 1, 192_000, &streamer);
        let e = port.start(8, &fast, 0, u64::MAX, 0);
        streamer.step();
        port.begin();
        assert_eq!(ready(&mut port, 8, e), BUFFERS / 10);
    }

    #[test]
    fn a_clip_lengthened_is_read_to_its_new_end() {
        let streamer = Streamer::manual();
        let s = source("resized.wav", 20 * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let e = port.start(0, &s, 0, BLOCK as u64, 0);
        streamer.step();
        port.resize(0, e, 3 * BLOCK as u64);
        streamer.step();
        port.begin();
        assert!((0..3).all(|j| matches!(port.get(0, e, j), Fetch::Ready(_))));
        assert!(matches!(port.get(0, e, 3), Fetch::Missing));
        // Another request's length is not changed.
        port.resize(0, e + 1, 10 * BLOCK as u64);
        streamer.step();
        port.begin();
        assert!(matches!(port.get(0, e, 3), Fetch::Missing));
    }

    #[test]
    fn lanes_with_as_many_blocks_out_take_turns() {
        let streamer = Streamer::manual();
        let s = source("turns.wav", 4 * AHEAD * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let epochs: Vec<u64> = (0..3).map(|l| port.start(l, &s, 0, u64::MAX, 0)).collect();
        // One block a pass, each played as soon as it comes: the lanes take
        // turns, not the first again and again.
        let mut got = Vec::new();
        for _ in 0..6 {
            streamer.inner.pass(1);
            port.begin();
            for (l, &e) in epochs.iter().enumerate() {
                if let Some(j) = (0..AHEAD as u64).find(|&j| matches!(port.get(l, e, j), Fetch::Ready(_))) {
                    got.push(l);
                    port.advance(l, e, j + 1);
                }
            }
        }
        assert_eq!(got, [0, 1, 2, 0, 1, 2]);
    }

    #[test]
    fn nothing_past_a_clip_s_end_is_read() {
        let streamer = Streamer::manual();
        let s = source("short-clip.wav", 20 * BLOCK, 1, &streamer);
        let mut port = streamer.port();
        let e = port.start(0, &s, 100, 2 * BLOCK as u64 + 1, 0);
        streamer.step();
        port.begin();
        assert!((0..3).all(|j| matches!(port.get(0, e, j), Fetch::Ready(_))));
        assert!(matches!(port.get(0, e, 3), Fetch::Missing));
    }

    #[test]
    fn an_offline_port_reads_when_asked_and_keeps_the_first_error() {
        let streamer = Streamer::manual();
        let s = source("offline.wav", 3 * BLOCK, 2, &streamer);
        let mut port = StreamPort::offline();
        let epoch = port.start(5, &s, 10, u64::MAX, 0);
        let Fetch::Ready(d) = port.get(5, epoch, 2) else { panic!("read when asked") };
        assert!(holds(d, 10, 2, 2, 3 * BLOCK as i64));
        assert_eq!(port.error(), None);
        // A file shorter than its header said when it was loaded.
        let path = std::env::temp_dir().join(format!("tinvo-stream-{}", std::process::id())).join("short.wav");
        wav::write_file(&path, &[0.25; 100], 1, 48_000, wav::SampleFormat::Float32).unwrap();
        let mut file = File::open(&path).unwrap();
        let mut info = wav::read_info(&mut file).unwrap();
        info.frames = 10 * BLOCK as u64;
        let short = streamer.source(path.display().to_string(), file, info);
        let epoch = port.start(6, &short, 0, u64::MAX, 0);
        assert!(matches!(port.get(6, epoch, 1), Fetch::Failed));
        assert!(port.error().is_some_and(|e| e.contains("short.wav")), "{:?}", port.error());
        assert!(short.error().is_some());
        assert_eq!(streamer.stats().errors(), 1);
        // A failed block is not read again and again.
        assert!(matches!(port.get(6, epoch, 1), Fetch::Failed));
        assert_eq!(streamer.stats().errors(), 1);
    }

    #[test]
    fn a_port_let_go_of_is_dropped_by_the_reader() {
        let streamer = Streamer::manual();
        let port = streamer.port();
        streamer.step();
        assert_eq!(lock(&streamer.inner.ports).len(), 1);
        drop(port);
        streamer.step();
        assert!(lock(&streamer.inner.ports).is_empty());
        assert!(matches!(StreamPort::none().get(0, 0, 0), Fetch::Missing));
    }
}
