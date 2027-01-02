//! The interactive application: keyboard handling, drawing and the main loop.
//!
//! `App` is a plain state machine over [`Key`]s with no terminal or audio
//! dependency, so its behaviour is unit-tested directly. Every document
//! change goes through [`App::edit`], which records how to undo it, applies
//! it to the project and forwards the exact applied edit to the engine.

use crate::arp;
use crate::audio::{self, AudioCallback, CallbackClock, Device, Stream, StreamConfig};
use crate::autosave::{self, Autosave};
use crate::clap::PluginRef;
use crate::clap::ffi::{CLAP_PARAM_CLEAR_ALL, CLAP_PARAM_CLEAR_AUTOMATIONS};
use crate::clap::host::{Instance, ParamInfo, PluginHandle, Request, Role as PluginRole};
use crate::clip::{ClipBank, ClipData, ClipList};
use crate::clipview::{self, Nudge, Timeline};
use crate::dsp::gain_to_db;
use crate::dsp::loudness::ExportMeter;
use crate::dsp::wavetable::{self, Wavetable};
use crate::engine::{
    ChainId, Command, Division, Edit, Engine, HELD_FOR_GOOD, LIVE_QUEUE, LaneTarget, MAX_CHORD, MAX_LANES, MAX_OFFSET,
    MAX_PATTERNS, MAX_RATCHET, MAX_STEPS, MAX_TRACKS, MIDI_OUT_QUEUE, Meter, Metronome, Part, PlayPosition, PluginAt,
    RETIRE_QUEUE, Retired, Shared, Step, TAKE_QUEUE, Take as TakeEvent, part_position, unpack_take,
};
use crate::group::{MAX_GROUPS, group_param};
use crate::insert::{EffectKind, Insert, MAX_SLOTS};
use crate::instrument::{InstrumentKind, ParamScale, ParamSpec, SampleMap};
use crate::keymap::{Action, Context, Keymap};
use crate::lock::{self, Lock};
use crate::midi::schedule::{self, OutSlot, OutputThread};
use crate::midi::{self, Message};
use crate::mix;
use crate::note_take::{MAX_TAKE_NOTES, NoteTake, follow_track};
use crate::plugins::Plugins;
use crate::project::{
    self, Control, FILE_EXTENSION, Marker, PAN, PluginPlace, Project, SlotData, TrackData, VOLUME, ZoneData,
    pattern_name,
};
use crate::record::{self as record_mod, Recorder};
use crate::render::{self, RenderOptions, Source};
use crate::rework::{self, Work};
use crate::rt::mailbox::Mailbox;
use crate::rt::spsc::{self, Consumer, Producer};
use crate::sample::{self as sample_mod, Bank, Sample};
use crate::scale::Scale;
use crate::settings::{self as settings_mod, MidiOut, OPTIONS, Recording, Settings};
use crate::sounds;
use crate::stream::{StreamPort, Streamer};
use crate::strip::{self, track_param};
use crate::tap::{self, Taps};
use crate::theme::{self as theme_mod, Role, Theme};
use crate::tui::term::Wake;
use crate::tui::{Button, Color, Event, Key, Mouse, MouseKind, Screen, Style, Terminal, screen, term};
use crate::wav::{self, SampleFormat};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const COMMAND_QUEUE: usize = 4096;
const AUDITION_SECONDS: f32 = 0.25;
const STATUS_SECONDS: u64 = 5;
/// The news read in [`STATUS_SECONDS`], in columns; longer news stays a
/// second more for every [`NEWS_COLUMNS_A_SECOND`] past them.
const NEWS_COLUMNS: usize = 60;
const NEWS_COLUMNS_A_SECOND: usize = 12;
/// The most lines news takes over the panel; the rest is cut.
const NEWS_LINES: usize = 3;
const LEFT: u16 = 36;
/// Where the song view's entry columns start, after the row labels.
const SONG_LEFT: u16 = 15;
const CELL: u16 = 3;
/// The fewest rows the piano roll and the automation view need to end
/// with the song line.
const SONG_LINE_ROWS: u16 = 8;
const PARAM_COL: u16 = 28;
/// Columns a text prompt keeps for what is typed.
const MIN_INPUT: usize = 24;
/// The column the key list's descriptions start in.
const HELP_TEXT: u16 = 20;
/// The most bytes a prompt takes, as many as a sample's path may have.
const MAX_PROMPT: usize = 4096;
/// Why an undo or redo is refused when its samples would not fit.
const TOO_MUCH_SAMPLE: &str = "Not done: the samples it brings back, as loaded now, hold more than a project's samples may; load shorter ones first";
/// How often the editor draws while something on the screen moves.
const FRAME: Duration = Duration::from_millis(16);
/// How often it draws when nothing has moved for [`IDLE_AFTER`].
const IDLE_FRAME: Duration = Duration::from_millis(50);
/// Idle with plugins playing: CLAP asks for their requests to be served
/// within about 30 ms.
const PLUGIN_IDLE_FRAME: Duration = Duration::from_millis(25);
const IDLE_AFTER: Duration = Duration::from_secs(2);
/// Rows the grid keeps however many parameters the panel has.
const MIN_GRID_ROWS: u16 = 3;
const MIN_W: u16 = 64;
/// Columns the top bar keeps beside its controls before it shortens their
/// labels: the master meter, and some of the file's name and the news.
const HEADER_ROOM: u16 = 28;
/// Columns of a section's name the export prompt shows.
const EXPORT_NAME: usize = 20;
/// Columns of the file's name the top bar's news gives way to.
const HEADER_NAME: usize = 10;
const MIN_H: u16 = 16;
const HISTORY_LIMIT: usize = 1000;
/// The bytes of plugin states the history may keep beyond the project's
/// own: as much as a project file may hold.
const HISTORY_STATE_BYTES: usize = 256 << 20;
/// Chord shapes that `c` cycles through, as intervals above the root, and
/// whether it does without a scale too: the others are those some notes of a
/// scale have instead.
const CHORDS: [(&str, [u8; MAX_CHORD - 1], bool); 13] = [
    ("", [0, 0, 0], true),
    ("maj", [4, 7, 0], true),
    ("min", [3, 7, 0], true),
    ("dim", [3, 6, 0], false),
    ("aug", [4, 8, 0], false),
    ("7", [4, 7, 10], true),
    ("m7", [3, 7, 10], true),
    ("maj7", [4, 7, 11], true),
    ("mMaj7", [3, 7, 11], false),
    ("m7b5", [3, 6, 10], false),
    ("dim7", [3, 6, 9], false),
    ("augMaj7", [4, 8, 11], false),
    ("sus4", [5, 7, 0], true),
];
/// Repeated nudges of one value within this window undo as a single change.
const COALESCE_WINDOW: Duration = Duration::from_secs(1);

/// UI-side end of the command queue. Commands that do not fit are kept in
/// order and retried, so the engine never misses an edit. It also receives
/// the samples, effects and plugin instances the engine has released and
/// frees them here, on the UI thread, and keeps the instances lent out to
/// be restarted for their owner ([`EngineLink::take_lent`]).
///
/// Every sample, effect or instance the engine holds or releases arrived in
/// a `SetSample`, `SetSlot`, `SetPlugin` or `Return` command (or was built
/// with the engine) and is released at most once, so the retirement queue
/// never holds more than those sent and not yet received back (an effect
/// with an instance in it counts as two, as they can come back apart).
/// Keeping that count at most the queue's capacity means the engine's push
/// into the queue cannot fail; a command carrying one waits in the backlog
/// until there is room.
pub struct EngineLink {
    tx: Producer<Command>,
    backlog: VecDeque<Command>,
    shared: Arc<Shared>,
    retired: Option<Consumer<Retired>>,
    in_flight: usize,
    /// Instances the engine lent out, waiting for their owner.
    // Boxed as the engine holds and returns them, so none is moved.
    #[allow(clippy::vec_box)]
    lent: Vec<Box<Instance>>,
    /// The tokens of the instances that came back and were destroyed.
    gone: Vec<u64>,
    takes: Option<Consumer<TakeEvent>>,
    /// [`Command::RecordNotes`] commands sent, to compare with the count
    /// the engine has handled.
    record_sent: u32,
    /// The output callbacks' times ([`EngineCallback::clock`]).
    clock: Option<Consumer<(Instant, u64)>>,
}

impl EngineLink {
    pub fn new(tx: Producer<Command>, shared: Arc<Shared>) -> Self {
        Self {
            tx,
            backlog: VecDeque::new(),
            shared,
            retired: None,
            in_flight: 0,
            lent: Vec::new(),
            gone: Vec::new(),
            takes: None,
            record_sent: 0,
            clock: None,
        }
    }

    /// Takes over the receiving end of the output callbacks' times.
    pub fn with_clock(mut self, clock: Consumer<(Instant, u64)>) -> Self {
        self.clock = Some(clock);
        self
    }

    /// The output callbacks' times since the last call.
    fn clock_times(&mut self) -> impl Iterator<Item = (Instant, u64)> + '_ {
        std::iter::from_fn(move || self.clock.as_mut()?.pop())
    }

    /// Takes over the receiving end of the engine's take queue.
    pub fn with_takes(mut self, takes: Consumer<TakeEvent>) -> Self {
        self.takes = Some(takes);
        self
    }

    /// Starts or stops recording notes.
    fn record_notes(&mut self, on: bool) {
        self.record_sent = self.record_sent.wrapping_add(1);
        self.send(Command::RecordNotes(on));
    }

    /// Whether the engine has handled every recording command sent, so the
    /// take queue holds everything it recorded.
    fn takes_complete(&self) -> bool {
        self.shared.record_commands.load(Ordering::Acquire) == self.record_sent
    }

    fn next_take(&mut self) -> Option<TakeEvent> {
        self.takes.as_mut()?.pop()
    }

    /// Takes over the receiving end of the engine's retirement queue.
    /// `held` is the number of samples and effects the engine was given
    /// before this link existed; they come back through the queue like any
    /// other. The queue needs room beyond [`HELD_FOR_GOOD`], for what is on
    /// its way back, or a change could wait for a place forever.
    pub fn with_retirement(mut self, retired: Consumer<Retired>, held: usize) -> Self {
        assert!(retired.capacity() > HELD_FOR_GOOD, "a retirement queue of {} places is too small", retired.capacity());
        debug_assert!(held <= HELD_FOR_GOOD, "the engine holds more than a project can");
        self.retired = Some(retired);
        self.in_flight = held;
        self
    }

    pub fn send(&mut self, cmd: Command) {
        self.flush();
        if !self.backlog.is_empty() {
            self.backlog.push_back(cmd);
        } else if let Err(cmd) = self.try_push(cmd) {
            self.backlog.push_back(cmd);
        }
    }

    pub fn flush(&mut self) {
        if let Some(rx) = &mut self.retired {
            while let Some(r) = rx.pop() {
                self.in_flight = self.in_flight.saturating_sub(r.count());
                match r {
                    Retired::Lent(i) => self.lent.push(i),
                    Retired::Plugin(i) => self.gone.push(i.token()),
                    Retired::Insert(mut i) => {
                        self.gone.extend(i.plugin_slot().and_then(|s| s.instance()).map(|i| i.token()))
                    }
                    Retired::Samples(_) | Retired::Clips(_) => {}
                }
            }
        }
        while let Some(cmd) = self.backlog.pop_front() {
            if let Err(cmd) = self.try_push(cmd) {
                self.backlog.push_front(cmd);
                break;
            }
        }
    }

    /// The instances the engine has lent out since the last call, stopped,
    /// for their owner to restart and send back ([`Command::Return`]).
    pub fn take_lent(&mut self) -> Vec<Box<Instance>> {
        self.flush();
        std::mem::take(&mut self.lent)
    }

    /// The tokens of the instances that came back since the last call, all
    /// destroyed by now.
    pub fn take_gone(&mut self) -> Vec<u64> {
        self.flush();
        std::mem::take(&mut self.gone)
    }

    fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
        let carries = match &cmd {
            _ if self.retired.is_none() => 0,
            Command::SetSamples { map: Some(_), .. }
            | Command::SetClips { clips: Some(_), .. }
            | Command::SetPlugin { .. }
            | Command::SetSlotPlugin { .. }
            | Command::Return(_) => 1,
            Command::SetSlot { insert: Some(i), .. } => 1 + usize::from(i.has_instance()),
            _ => 0,
        };
        if carries > 0 && self.in_flight + carries > self.retired.as_ref().map_or(0, Consumer::capacity) {
            return Err(cmd);
        }
        self.tx.push(cmd)?;
        self.in_flight += carries;
        Ok(())
    }
}

/// Wraps the engine for the audio thread and measures its CPU load.
struct EngineCallback {
    engine: Box<Engine>,
    shared: Arc<Shared>,
    sample_rate: f32,
    load: f32,
    /// When each buffer was asked for, and the engine's frame at its start,
    /// to put the output on the clock an input's takes are timed by.
    clock: Producer<(Instant, u64)>,
    began: CallbackClock,
}

impl AudioCallback for EngineCallback {
    fn begin(&mut self, frames: u32) {
        self.began.begin();
        self.engine.begin(frames);
    }

    fn process(&mut self, out: &mut [f32]) {
        let start = Instant::now();
        // A full ring drops the newest: the UI drains it every frame.
        if let Some(t) = self.began.tick() {
            let _ = self.clock.push((t, self.engine.now()));
        }
        self.engine.process(out);
        let frames = out.len() / 2;
        if frames > 0 {
            let budget = frames as f32 / self.sample_rate;
            let used = start.elapsed().as_secs_f32() / budget;
            self.load += 0.1 * (used - self.load);
            self.shared.load.store(self.load);
        }
    }
}

/// One track's part of a copied pattern: its steps and each lane's points.
type ClipTrack = ([Option<Step>; MAX_STEPS], [[Option<f32>; MAX_STEPS]; MAX_LANES]);

/// A copied pattern.
#[derive(Clone)]
struct Clip {
    len: u8,
    division: Division,
    meter: Meter,
    tracks: Vec<ClipTrack>,
}

/// A change to one clip, for merging quick repeats: what it changes, where
/// the clip started and where it starts now.
type ClipMerge = (u8, (u16, u16), (u16, u16));

/// The parts of a track that live outside the [`Edit`] stream.
#[derive(Clone, Debug, PartialEq)]
struct TrackMeta {
    name: String,
    sample: Option<String>,
    zones: Arc<[ZoneData]>,
    clips: Arc<[ClipData]>,
    takes: Arc<[ClipData]>,
}

impl TrackMeta {
    /// The sample files it plays, as [`TrackData::sample_paths`].
    fn sample_paths(&self) -> impl Iterator<Item = &str> {
        self.sample.as_deref().into_iter().chain(self.zones.iter().map(|z| z.path.as_str()))
    }

    /// The files its clips play, as [`TrackData::clip_paths`].
    fn clip_paths(&self) -> impl Iterator<Item = &str> {
        self.clips.iter().map(|c| c.path.as_str())
    }
}

/// Every file `project` names: samples, clips and takes.
fn files_of(project: &Project) -> Vec<String> {
    let mut files: Vec<String> = project
        .tracks
        .iter()
        .flat_map(|t| t.sample_paths().chain(t.clip_paths()).chain(t.take_paths()))
        .map(str::to_string)
        .collect();
    files.sort_unstable();
    files.dedup();
    files
}

/// What lives outside the [`Edit`] stream: each track's name and samples,
/// each group's name, the song's markers and controllers, its scale, the
/// plugins' states and the values they had yet to get.
#[derive(Clone, Debug, PartialEq)]
struct Meta {
    tracks: Vec<TrackMeta>,
    groups: Vec<String>,
    markers: Vec<Marker>,
    states: Vec<(PluginPlace, Arc<[u8]>)>,
    controls: Vec<Control>,
    scale: Option<Scale>,
    /// As [`App::carried`], which no state has yet.
    values: Vec<(PluginPlace, PluginRef, u32, f64)>,
}

impl Meta {
    fn of(project: &Project) -> Meta {
        Meta {
            tracks: project
                .tracks
                .iter()
                .map(|t| TrackMeta {
                    name: t.name.clone(),
                    sample: t.sample.clone(),
                    zones: Arc::clone(&t.zones),
                    clips: Arc::clone(&t.clips),
                    takes: Arc::clone(&t.takes),
                })
                .collect(),
            groups: project.groups.iter().map(|g| g.name.clone()).collect(),
            markers: project.markers.clone(),
            controls: project.controls.clone(),
            scale: project.scale,
            values: Vec::new(),
            states: project
                .plugin_places()
                .into_iter()
                .filter_map(|(place, _)| Some((place, project.plugin_state(place)?.clone())))
                .collect(),
        }
    }
}

/// Where a controller was last, and what it did.
#[derive(Clone, Copy)]
struct Turned {
    /// Its place, from 0 to 1.
    at: f32,
    /// The place it last set its parameter to. A parameter still there is
    /// held, wherever its track has moved meanwhile.
    set: Option<f32>,
}

/// The parameter waiting for the next controller moved.
struct Learning {
    track: Option<u8>,
    target: LaneTarget,
    label: String,
}

/// An instance the engine plays, by where; followed through every edit.
struct Live {
    place: PluginPlace,
    handle: PluginHandle,
    /// Its state is saved into the project: not for one playing at its
    /// defaults, whose saved state, which it could not load, is kept.
    saves: bool,
    /// The serial of the last value sent to it from the panel.
    sent: u64,
}

/// A plugin parameter set from the panel. The project does not hold it,
/// so undo and redo send back the value.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ParamChange {
    place: PluginPlace,
    plugin: PluginRef,
    id: u32,
    before: f64,
    after: f64,
}

/// A value sent to a plugin from the panel, shown until the plugin has it
/// (or refused it), and sent again to the instance a new engine gets.
struct Pending {
    token: u64,
    id: u32,
    value: f64,
    serial: u64,
}

/// What the editor knows of a parameter, to show and change it: a built-in
/// one's spec, or a plugin's as its playing instance describes it.
enum Knob<'a> {
    Spec(&'static ParamSpec),
    Plugin(ParamInfo, &'a PluginHandle),
}

impl Knob<'_> {
    fn label(&self) -> String {
        match self {
            Knob::Spec(s) => s.label.to_string(),
            Knob::Plugin(p, _) => p.name.clone(),
        }
    }

    fn format(&self, v: f32) -> String {
        match self {
            Knob::Spec(s) => s.format(v),
            Knob::Plugin(p, h) => h.text(p.id, f64::from(v)).unwrap_or_else(|| format!("{v:.2}")),
        }
    }

    /// Where `v` lies in its range, from 0 to 1.
    fn to_unit(&self, v: f32) -> f32 {
        match self {
            Knob::Spec(s) => s.to_unit(v),
            Knob::Plugin(p, _) if p.max > p.min => (((f64::from(v) - p.min) / (p.max - p.min)) as f32).clamp(0.0, 1.0),
            Knob::Plugin(..) => 0.0,
        }
    }

    fn nudge(&self, v: f32, steps: i32, coarse: bool) -> f32 {
        match self {
            Knob::Spec(s) => s.nudge(v, steps, coarse),
            Knob::Plugin(p, _) => plugin_nudge(p, f64::from(v), steps, coarse) as f32,
        }
    }

    /// The value `unit` of the way along its range.
    fn at_unit(&self, unit: f32) -> f64 {
        match self {
            Knob::Spec(s) => f64::from(s.from_unit(unit)),
            Knob::Plugin(p, _) => p.clamp(p.min + (p.max - p.min) * f64::from(unit)).unwrap_or(p.default),
        }
    }

    /// Whether its values are choices rather than a range.
    fn is_stepped(&self) -> bool {
        match self {
            Knob::Spec(s) => matches!(s.scale, ParamScale::Stepped(_)),
            Knob::Plugin(p, _) => p.is_stepped(),
        }
    }

    fn default(&self) -> f32 {
        match self {
            Knob::Spec(s) => s.default,
            Knob::Plugin(p, _) => p.default as f32,
        }
    }

    /// The value `lane` gives at the start of `step` of `pattern` (of
    /// length `len`), if a point is in force there.
    fn value_at(&self, lane: &project::LaneData, pattern: usize, len: usize, step: usize) -> Option<f32> {
        match self {
            Knob::Spec(s) => lane.value_at(s, pattern, len, step),
            Knob::Plugin(..) => lane.plain_value_at(pattern, len, step),
        }
    }
}

/// `value` of plugin parameter `p` moved `steps` hundredths of its range
/// (tenths, `coarse`), or `steps` whole values for a stepped one.
fn plugin_nudge(p: &ParamInfo, value: f64, steps: i32, coarse: bool) -> f64 {
    let n = f64::from(steps) * if coarse { 10.0 } else { 1.0 };
    let step = (p.max - p.min) / 100.0;
    let v = if p.is_stepped() {
        value.round() + n
    } else if step > 0.0 {
        p.min + (((value - p.min) / step).round() + n) * step
    } else {
        value
    };
    p.clamp(v).unwrap_or(p.default)
}

/// Whether a lane, whose values are `f32`, holds a plugin's `value` as it
/// is: a whole value it would round to another is not given to it.
fn lane_holds(stepped: bool, value: f64) -> bool {
    !stepped || f64::from(value as f32) == value
}

/// Where a plugin at `place` plays, as a lane names it from its track (any
/// track, for a group's or the master's).
fn plugin_at(place: PluginPlace) -> PluginAt {
    match place {
        PluginPlace::Track(_) => PluginAt::Instrument,
        PluginPlace::Slot(ChainId::Track(_), slot) => PluginAt::Slot(slot),
        PluginPlace::Slot(ChainId::Group(group), slot) => PluginAt::GroupSlot { group, slot },
        PluginPlace::Slot(ChainId::Master, slot) => PluginAt::MasterSlot(slot),
    }
}

/// One undoable user action.
struct Change {
    /// Edits that restore the state before the action, in order.
    undo: Vec<Edit>,
    /// Edits that reproduce the action.
    redo: Vec<Edit>,
    /// Track names, samples and markers are not part of [`Edit`], so they
    /// are restored wholesale.
    meta_before: Meta,
    meta_after: Meta,
    what: &'static str,
    /// Set when later nudges of the same value may merge into this change.
    key: Option<(u8, u8, u8, u8)>,
    at: Instant,
    /// A plugin parameter it set, besides its edits.
    param: Option<ParamChange>,
}

/// The command that hands `edit` to the engine. A new effect is built
/// here, since building one allocates and the engine must not.
pub fn engine_command(edit: Edit, sample_rate: u32) -> Command {
    match edit {
        Edit::SetSlot { chain, slot, kind } => {
            let insert = kind.map(|k| Box::new(Insert::new(k, sample_rate as f32, 120.0)));
            Command::SetSlot { chain, slot, insert }
        }
        e => Command::Edit(e),
    }
}

/// Whether applying `applied`, whose inverse is `inverse`, changed nothing:
/// its inverse puts back what it set. A swap of two slots is its own inverse
/// and still moves them.
fn unchanged(inverse: &[Edit], applied: &Edit) -> bool {
    inverse == [*applied] && !matches!(applied, Edit::SwapSlots { a, b, .. } if a != b)
}

/// Identifies the value an edit sets, for coalescing repeated nudges.
fn coalesce_key(e: &Edit) -> Option<(u8, u8, u8, u8)> {
    Some(match *e {
        Edit::SetTempo(_) => (0, 0, 0, 0),
        Edit::SetTempoPoint { index, .. } => (0, 1, (index >> 8) as u8, index as u8),
        Edit::SetSwing(_) => (1, 0, 0, 0),
        Edit::SetMasterGain(_) => (2, 0, 0, 0),
        Edit::SetPatternLength { pattern, .. } => (3, pattern, 0, 0),
        Edit::SetPatternDivision { pattern, .. } => (3, pattern, 1, 0),
        Edit::SetPatternMeter { pattern, .. } => (3, pattern, 2, 0),
        Edit::SetStep { track, pattern, step, .. } => (4, track, pattern, step),
        Edit::SetParam { track, index, .. } => (5, track, index, 0),
        Edit::SetGain { track, .. } => (6, track, 0, 0),
        Edit::SetPan { track, .. } => (7, track, 0, 0),
        Edit::SetSongEntry { index, .. } => (8, (index >> 8) as u8, index as u8, 0),
        Edit::SetPoint { track, lane, pattern, step, .. } => (9 + lane, track, pattern, step),
        Edit::SetMixParam { index, .. } => (9 + MAX_LANES as u8, index, 0, 0),
        Edit::SetPart { track, index, .. } => (10 + MAX_LANES as u8, track, (index >> 8) as u8, index as u8),
        Edit::SetGroupGain { group, .. } => (11 + MAX_LANES as u8, group, 0, 0),
        Edit::SetGroupPan { group, .. } => (11 + MAX_LANES as u8, group, 1, 0),
        Edit::SetGroupParam { group, index, .. } => (12 + MAX_LANES as u8, group, index, 0),
        Edit::SetSlotParam { chain, slot, index, .. } => {
            let c = match chain {
                ChainId::Track(t) => t,
                ChainId::Group(g) => MAX_TRACKS as u8 + g,
                ChainId::Master => u8::MAX,
            };
            (13 + MAX_LANES as u8, c, slot, index)
        }
        Edit::SetLaneBase { track, lane, .. } => (14 + MAX_LANES as u8, track, lane, 0),
        _ => return None,
    })
}

/// The part after (`up`) or before `p` in the order the song view steps
/// through: the entry's pattern, patterns A to P, a rest.
fn cycle_part(p: Part, up: bool) -> Part {
    const COUNT: usize = MAX_PATTERNS + 2;
    let i = match p {
        Part::Follow => 0,
        Part::Pattern(q) => 1 + usize::from(q),
        Part::Rest => COUNT - 1,
    };
    match (i + if up { 1 } else { COUNT - 1 }) % COUNT {
        0 => Part::Follow,
        j if j == COUNT - 1 => Part::Rest,
        j => Part::Pattern((j - 1) as u8),
    }
}

fn describe(e: &Edit) -> &'static str {
    match e {
        Edit::SetTempo(_) => "tempo",
        Edit::SetTempoPoint { .. } => "tempo point",
        Edit::SetTempoRamp(_) => "tempo ramp",
        Edit::SetSwing(_) => "swing",
        Edit::SetMasterGain(_) => "master level",
        Edit::SetPatternLength { .. } => "pattern length",
        Edit::SetPatternDivision { .. } => "step length",
        Edit::SetPatternMeter { .. } => "time signature",
        Edit::InsertSongEntry { .. } => "add song entry",
        Edit::RemoveSongEntry(_) => "remove song entry",
        Edit::SetSongEntry { .. } => "song entry",
        Edit::SetPart { .. } => "track part",
        Edit::SetLoop(_) => "loop region",
        Edit::SetLane { .. } => "automation lane",
        Edit::SetPoint { .. } => "automation point",
        Edit::SetLaneBase { .. } => "automation base",
        Edit::AddTrack(_) | Edit::InsertTrack { .. } => "add track",
        Edit::RemoveTrack(_) => "delete track",
        Edit::SetStep { .. } => "step",
        Edit::SetParam { .. } => "parameter",
        Edit::SetGain { .. } => "level",
        Edit::SetPan { .. } => "pan",
        Edit::SetMute { .. } => "mute",
        Edit::SetSolo { .. } => "solo",
        Edit::SetChannel { .. } => "MIDI channel",
        Edit::SetMidiOut { .. } => "MIDI out",
        Edit::SetMixParam { .. } => "bus or master setting",
        Edit::InsertGroup(_) => "add group",
        Edit::RemoveGroup(_) => "delete group",
        Edit::SetGroupGain { .. } => "group level",
        Edit::SetGroupPan { .. } => "group pan",
        Edit::SetGroupMute { .. } => "group mute",
        Edit::SetGroupParam { .. } => "group parameter",
        Edit::SetSlot { kind: Some(_), .. } => "insert effect",
        Edit::SetSlot { kind: None, .. } => "remove effect",
        Edit::SwapSlots { .. } => "move effect",
        Edit::SetSlotParam { .. } => "effect setting",
        Edit::SetTrackGroup { .. } => "track group",
    }
}

/// Pages of the parameter panel, in the order `f` steps through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Volume, pan and the instrument's parameters.
    Instrument,
    /// Volume, pan, the channel strip and the sends.
    Strip,
    /// Volume, pan and the arpeggiator, on a track that has one.
    Arp,
    /// The selected track's group: its volume, pan, strip and sends.
    Group,
    /// The buses and the master, shared by all tracks.
    Mix,
    /// An insert chain: the selected track's, its group's or the master's.
    Inserts,
    /// The parameters of the plugin in the insert slot
    /// [`App::plugin_page`].
    Plugin,
}

/// Which insert chain the inserts page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertsOf {
    Track,
    /// The selected track's group, or the track's own chain if it has none.
    Group,
    Master,
}

/// Panel index of the first bus and master parameter; lower indices are
/// volume, pan and the track's parameters.
const MIX_INDEX: usize = 1 << 10;
/// Panel index of group 0's volume. Group `g`'s settings, numbered as a
/// track's (volume, pan, then its parameters), start [`GROUP_STRIDE`] × `g`
/// after it.
const GROUP_INDEX: usize = 2 << 10;
const GROUP_STRIDE: usize = 64;

/// Panel index of the first parameter of slot 0 of the selected track's
/// insert chain; slot `k`'s parameter `i` is [`SLOT_STRIDE`] × `k` + `i`
/// after it. Group `g`'s chain starts [`CHAIN_STRIDE`] × `g` after
/// [`GROUP_SLOT_INDEX`], and the master's at [`MASTER_SLOT_INDEX`].
const SLOT_INDEX: usize = 3 << 10;
const GROUP_SLOT_INDEX: usize = 4 << 10;
const MASTER_SLOT_INDEX: usize = 5 << 10;
const SLOT_STRIDE: usize = 16;
const CHAIN_STRIDE: usize = MAX_SLOTS * SLOT_STRIDE;

/// Panel index of the first parameter of the plugin the panel shows (a
/// plugin track's instrument on the instrument page, an insert's on the
/// plugin page): its parameter `k`, in the order the plugin lists them, is
/// `PLUGIN_INDEX + k`.
const PLUGIN_INDEX: usize = 6 << 10;
const _: () = assert!(MASTER_SLOT_INDEX + CHAIN_STRIDE <= PLUGIN_INDEX);

/// The chain, slot and effect parameter of panel parameter `i`, if it is an
/// insert's; `track` is the selected track.
fn slot_of_param(i: usize, track: u8) -> Option<(ChainId, u8, u8)> {
    let (chain, j) = match i {
        PLUGIN_INDEX.. => return None,
        MASTER_SLOT_INDEX.. => (ChainId::Master, i - MASTER_SLOT_INDEX),
        GROUP_SLOT_INDEX.. => {
            let j = i - GROUP_SLOT_INDEX;
            (ChainId::Group((j / CHAIN_STRIDE) as u8), j % CHAIN_STRIDE)
        }
        SLOT_INDEX.. => (ChainId::Track(track), i - SLOT_INDEX),
        _ => return None,
    };
    Some((chain, (j / SLOT_STRIDE) as u8, (j % SLOT_STRIDE) as u8))
}

/// The panel index of parameter `index` of slot `slot` of `chain`.
fn param_of_slot(chain: ChainId, slot: u8, index: u8) -> usize {
    let first = match chain {
        ChainId::Track(_) => SLOT_INDEX,
        ChainId::Group(g) => GROUP_SLOT_INDEX + usize::from(g) * CHAIN_STRIDE,
        ChainId::Master => MASTER_SLOT_INDEX,
    };
    first + usize::from(slot) * SLOT_STRIDE + usize::from(index)
}

/// The lane target of panel parameter `i` (not an insert's or a plugin's).
fn target_of_param(i: usize) -> LaneTarget {
    if i >= GROUP_INDEX {
        let j = i - GROUP_INDEX;
        LaneTarget::Group { group: (j / GROUP_STRIDE) as u8, index: (j % GROUP_STRIDE) as u8 }
    } else if i >= MIX_INDEX {
        LaneTarget::Mix((i - MIX_INDEX) as u8)
    } else {
        LaneTarget::Track(i as u8)
    }
}

/// `c` as the editor names it.
fn control_name(c: &Control) -> String {
    format!("CC {} (channel {})", c.controller, c.channel + 1)
}

/// The edit that sets the parameter `target` names from track `track` to
/// `value`: none for a plugin's, which the plugin keeps.
fn edit_of_target(track: u8, target: LaneTarget, value: f32) -> Option<Edit> {
    if let Some((chain, slot, _, index)) = target.slot(track) {
        return Some(Edit::SetSlotParam { chain, slot, index, value });
    }
    Some(match target {
        LaneTarget::Track(0) => Edit::SetGain { track, db: value },
        LaneTarget::Track(1) => Edit::SetPan { track, pan: value },
        LaneTarget::Track(i) => Edit::SetParam { track, index: i - 2, value },
        LaneTarget::Mix(index) => Edit::SetMixParam { index, value },
        LaneTarget::Group { group, index: 0 } => Edit::SetGroupGain { group, db: value },
        LaneTarget::Group { group, index: 1 } => Edit::SetGroupPan { group, pan: value },
        LaneTarget::Group { group, index } => Edit::SetGroupParam { group, index: index - 2, value },
        _ => return None,
    })
}

/// The panel parameter a lane target controls.
fn param_of_target(t: LaneTarget) -> usize {
    match t {
        LaneTarget::Track(i) => usize::from(i),
        LaneTarget::Mix(i) => MIX_INDEX + usize::from(i),
        LaneTarget::Group { group, index } => GROUP_INDEX + usize::from(group) * GROUP_STRIDE + usize::from(index),
        LaneTarget::Slot { slot, index, .. } => param_of_slot(ChainId::Track(0), slot, index),
        LaneTarget::GroupSlot { group, slot, index, .. } => param_of_slot(ChainId::Group(group), slot, index),
        LaneTarget::MasterSlot { slot, index, .. } => param_of_slot(ChainId::Master, slot, index),
        // Not by index: see [`App::target_value`].
        LaneTarget::Plugin { .. } => 0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Grid,
    Params,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    Quit,
    DeleteTrack,
    /// Saving the selected track's sound over this file.
    SoundOver(PathBuf),
    /// Saving the project over this file, which is not the project's.
    SaveOver(PathBuf),
    /// Exporting over this file.
    ExportOver(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    SaveAs,
    Export,
    Rename,
    LoadSample,
    /// How to slice the selected sampler track's sample.
    Slice,
    /// The name of the marker on the song entry under the cursor.
    Marker,
    /// A colour role's style, on the settings page.
    Style(Role),
    /// The selected track's MIDI channel.
    Channel,
    /// The name of the selected track's group.
    RenameGroup,
    /// A WAV file to place on the selected audio track at the clip view's
    /// cursor.
    PlaceClip,
    /// How long the clip under the clip view's cursor is made.
    ClipStretch,
    /// How far its pitch is moved.
    ClipTranspose,
    /// The scale it is tuned to.
    ClipTune,
    /// The project's scale.
    Scale,
    /// The name or file to save the selected track's sound under.
    SaveSound,
    /// A sound file to put on it.
    LoadSound,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    Normal,
    /// The key list, scrolled to this line.
    Help(usize),
    AddTrack,
    Confirm(Confirm),
    Prompt(PromptKind, String),
    Devices(DevicePicker),
    MidiInputs(MidiPicker),
    /// The settings page; where it is lives in [`App::settings_page`].
    Settings,
    Plugins(PluginPicker),
    Sounds(SoundPicker),
}

/// What the plugin list picks a plugin for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginFor {
    /// A new track playing it.
    Track,
    /// An insert slot: the chain and the slot.
    Slot(ChainId, u8),
}

impl PluginFor {
    fn role(self) -> PluginRole {
        match self {
            PluginFor::Track => PluginRole::Instrument,
            PluginFor::Slot(..) => PluginRole::Effect,
        }
    }
}

/// The plugin list: the plugins that fit, then what could not play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginPicker {
    pub target: PluginFor,
    pub cursor: usize,
}

/// The list of sounds, after [`SOUND_ROWS`] of its own: the user's, then
/// TINVO's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundPicker {
    pub sounds: Vec<sounds::Entry>,
    pub cursor: usize,
    /// The row put on the track since the list opened.
    pub loaded: Option<usize>,
    /// The first line drawn, once it is. It moves only when the cursor leaves
    /// the view, so that a second click lands on the row of the first.
    pub top: Cell<Option<usize>>,
}

/// Rows before the first sound: save the track's, and name a file.
const SOUND_ROWS: usize = 2;

/// What the history calls putting a sound on a track.
const LOAD_SOUND: &str = "load sound";

/// The settings page's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Keys,
    Colours,
    Options,
}

impl SettingsTab {
    const ALL: [SettingsTab; 3] = [SettingsTab::Keys, SettingsTab::Colours, SettingsTab::Options];

    fn title(self) -> &'static str {
        match self {
            SettingsTab::Keys => " Keys ",
            SettingsTab::Colours => " Colours ",
            SettingsTab::Options => " Options ",
        }
    }
}

/// Where the settings page is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsPage {
    pub tab: SettingsTab,
    /// The cursor on each tab: an action, a row of colours (0 is the base
    /// theme), an option.
    pub cursor: [usize; 3],
    /// Waiting for the key to add to the action under the cursor.
    pub capture: bool,
}

impl Default for SettingsPage {
    fn default() -> Self {
        SettingsPage { tab: SettingsTab::Keys, cursor: [0; 3], capture: false }
    }
}

/// What the settings page asks when a colour is changed.
fn style_prompt(r: Role) -> String {
    format!("Colour of {} ([colour] [on colour] [bold], Esc keeps it): ", r.id())
}

/// The actions in the order the settings page and the key list show them:
/// by context.
fn actions_by_context() -> Vec<Action> {
    Context::ALL.iter().flat_map(|&c| Action::ALL.iter().copied().filter(move |a| a.context() == c)).collect()
}

/// The MIDI input list `M` shows, or the output list. Entry 0 turns it
/// off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MidiPicker {
    pub ports: Vec<midi::Port>,
    pub cursor: usize,
    pub output: bool,
}

/// The MIDI channel (0-15) a MIDI-out track's notes go on: 10 for drums,
/// as General MIDI has them, else its own or 1.
fn out_channel(t: &project::TrackData) -> u8 {
    if t.kind.is_drum() { crate::smf::DRUM_CHANNEL } else { t.channel.unwrap_or(0) }
}

/// Which MIDI input the editor opens at start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MidiStart {
    /// The first input present, if any.
    First,
    Off,
    /// The input with this id.
    Port(String),
}

/// The output device list `O` shows. Entry 0 is the system default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DevicePicker {
    pub devices: Vec<Device>,
    pub cursor: usize,
    pub low_latency: bool,
    /// The input page (←→ switches): devices to record from. Entry 0 is
    /// the system default.
    pub inputs: Vec<Device>,
    pub input_cursor: usize,
    pub input_page: bool,
}

/// Notes being recorded ([`Action::RecordNotes`]).
struct NoteRecording {
    take: NoteTake,
    /// Playback (or its count-in) has been seen running.
    started: bool,
    /// The engine was asked to stop recording.
    closing: bool,
    /// Recording starts again once this take is written.
    restart: bool,
    /// [`Shared::takes_lost`] when the recording started.
    lost: u32,
    /// [`Shared::layouts_lost`] when the recording started.
    layouts_lost: u32,
}

/// A clip being reworked into a new file.
struct Reworking {
    job: rework::Job,
    work: Work,
    /// The clip as it was, and its track, which follows track insertions
    /// and removals (`None` once that track is gone).
    clip: ClipData,
    track: Option<usize>,
    /// It is the only clip of its track that plays what it plays.
    only: bool,
    /// It was asked to stop.
    stopped: bool,
}

/// A recording into a sampler track, or onto an audio track.
struct Take {
    recorder: Recorder,
    /// The track it will load into; follows track insertions and removals
    /// (`None` once that track is gone).
    track: Option<usize>,
    /// Input level for the header, falling back like the meters.
    level: f32,
    /// Recording onto an audio track while the song plays.
    song: Option<SongTake>,
}

/// A take recorded onto an audio track while the song plays: what places
/// it on the song once it ends.
struct SongTake {
    /// Its id in the engine's reports ([`Command::RecordAudio`]).
    id: u16,
    /// The song entry it starts on.
    entry: u16,
    /// The commands that start the song have gone: they wait for the
    /// input's first buffer, so the input hears the song from its start.
    sent: bool,
    /// The user stopped it (or it reached its longest).
    stopping: bool,
    /// The recorder holds as much as a recording can: the input after that
    /// is not in the file.
    full: bool,
    /// The output frame the song's first frame was heard on, as the engine
    /// reported it.
    start: Option<u64>,
    /// Where it ended (`None`: the song never started), and whether the
    /// output's delay changed meanwhile; then, until when the input is
    /// waited for to hear the end.
    end: Option<(Option<u64>, bool)>,
    deadline: Option<Instant>,
    /// The output callbacks' times since it began, the output's rate and
    /// the round trip.
    out_times: record_mod::Times,
    out_rate: u32,
    round_trip_us: u32,
    /// The song in time, and its loop region, when it began: a take over a
    /// song changed in either meanwhile, even if changed back, is not placed.
    song: Timeline,
    region: Option<(u16, u16)>,
    changed: bool,
    /// A punch over song entries (first, last): the song plays from
    /// `entry`, the one before, and the take is placed from the first.
    punch: Option<(u16, u16)>,
}

impl SongTake {
    /// Whether `p`'s song is not as it was in time, or its loop region not,
    /// when the take began.
    fn differs(&self, p: &Project) -> bool {
        Timeline::new(p, 1) != self.song || p.active_loop() != self.region
    }

    /// Where the take is placed from: its punch's first entry, or the entry
    /// the song started from.
    fn anchor(&self) -> u16 {
        self.punch.map_or(self.entry, |p| p.0)
    }

    /// The input frame of `recorder` on which output frame `out` comes back.
    fn heard(&self, recorder: &Recorder, out: u64) -> Option<f64> {
        let (rate, trip) = (recorder.sample_rate(), f64::from(self.round_trip_us) / 1e6);
        record_mod::heard_near(&self.out_times, self.out_rate, recorder.times(), rate, trip, out)
    }
}

/// Whether clip `c` plays from within a take `secs` seconds long from
/// entry `entry`'s start on `tl`, its end rounded to output frames at
/// `rate`: the clip's start is rounded as the engine rounds it, so a take
/// that ends on an entry's start does not read as ending a little past it.
/// A clip that plays nowhere is not within it.
fn in_take(tl: &Timeline, entry: u16, secs: f64, rate: f64, c: &ClipData) -> bool {
    let (e, a) = (usize::from(c.entry), tl.seconds(usize::from(entry), 0.0));
    // A half frame is one whichever way its reckoning rounds.
    let frame = |s: f64| (s * rate + 1e-6).round();
    let onset = frame(tl.seconds(e, f64::from(c.pulse)) - a);
    e < tl.len() && u64::from(c.pulse) < tl.pulses(e) && (c.entry, c.pulse) >= (entry, 0) && onset < frame(secs)
}

/// When the input has been waited for long enough to hear a take's end:
/// once it should have delivered frame `heard`, at `rate` frames a second
/// from `delivered` now, and [`TAKE_TAIL`] more for one that stalls.
fn tail_deadline(now: Instant, heard: f64, delivered: u64, rate: u32) -> Instant {
    let left = ((heard - delivered as f64) / f64::from(rate.max(1))).clamp(0.0, 3600.0);
    now + Duration::from_secs_f64(left) + TAKE_TAIL
}

/// The header of the WAV file at `path`, with no limit on its length (a
/// long take streams).
fn wav_header(path: &Path) -> Result<crate::wav::Info, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", crate::fsutil::shown(path));
    let file = sample_mod::open_plain(path).map_err(|e| fail(&e))?;
    crate::wav::read_info(&mut std::io::BufReader::new(file)).map_err(|e| fail(&e))
}

/// The frames a clip fades in over where it takes over from one cut off:
/// as long as the cut's fade-out.
fn crossfade(rate: f64) -> u64 {
    ((rate * 0.003).round() as u64).max(1)
}

/// The least of a clip from inside a punch left past it, in seconds, that
/// plays on there: what a take ran on for into a crossfade is less.
const CARRIED_LEAST: f64 = 0.01;

/// How long the input is waited for, after a take ends, to hear the end.
const TAKE_TAIL: Duration = Duration::from_secs(2);

pub struct App {
    pub project: Project,
    /// Where the project is saved, absolute: the working folder may change
    /// under the session (a plugin's file dialog changes it).
    pub path: Option<PathBuf>,
    /// The working folder the session started in: an untitled session's
    /// audio files go there, and paths in it are named from it.
    home: PathBuf,
    pub dirty: bool,
    /// Counts edits; the autosave writes when it moves.
    pub revision: u64,
    /// Off until [`run`] (or a test) points it somewhere.
    pub autosave: Autosave,
    /// A failed autosave was reported; stays quiet until one succeeds.
    autosave_failed: bool,
    /// The files the project's saved file plays (as opened or last saved):
    /// no export or save writes over them, as opening it again plays them.
    saved_files: Vec<String>,
    /// Keeps other sessions off the project; `None` where it could not be
    /// taken (and in tests until a save takes one).
    lock: Option<Lock>,
    pub track: usize,
    pub step: usize,
    pub param: usize,
    pub focus: Focus,
    /// Piano-roll view of the selected (melodic) track instead of the grid.
    pub roll: bool,
    /// Pitch under the piano-roll cursor.
    pub roll_note: u8,
    pub mode: Mode,
    /// The pattern being edited; also the one `Play` starts with.
    pub pattern: usize,
    /// Song view instead of the step grid.
    pub song_view: bool,
    pub song_cursor: usize,
    /// The song view's row: 0 is the song itself, `1 + t` track `t`.
    pub song_row: usize,
    /// Automation lanes of the selected track instead of the step grid.
    pub auto_view: bool,
    /// The clip view instead of the step grid: the audio tracks' clips
    /// along the song.
    pub clip_view: bool,
    /// The clip view's cursor: a song entry and a pulse into it, on a
    /// column's start (kept inside the song where it is used).
    pub clip_cursor: (u16, u16),
    /// The clip view's column length, by its index in [`clipview::UNITS`].
    clip_unit: usize,
    /// The clip last reached or changed, by its track and where it starts:
    /// the one the keys act on while the cursor is on it, even where
    /// another starts in the same column.
    clip_pick: Option<(usize, (u16, u16))>,
    /// The last change to a clip: its track, what it changed and where the
    /// clip now starts. Only a quick repeat on that clip joins its step.
    clip_merge: Option<(usize, u8, (u16, u16))>,
    reworking: Option<Reworking>,
    /// What the tune prompt last took, offered again.
    tune_text: String,
    /// Lane under the cursor in the automation view.
    pub lane: usize,
    /// What the parameter panel shows.
    pub page: Page,
    pub inserts_of: InsertsOf,
    /// The insert slot whose plugin the plugin page shows, followed
    /// through every edit.
    plugin_page: (ChainId, u8),
    pub export_format: SampleFormat,
    pub export_loops: u32,
    /// What the slice prompt last took, offered again.
    slice_text: String,
    /// The prompt's cursor, as the characters after it.
    prompt_back: usize,
    /// Whether the last paste into the prompt was cut, until the next key:
    /// the prompt says so, as the status line is not shown under it.
    paste_cut: bool,
    /// What export plays; `Pattern` means the pattern being edited.
    pub export_source: Source,
    pub quit: bool,
    /// The quit was asked about first, with edits unsaved.
    quit_confirmed: bool,
    /// Per-track template for newly placed steps, parallel to `project.tracks`.
    brushes: Vec<Step>,
    /// A copied pattern: its length and each track's steps and lane points.
    clipboard: Option<Clip>,
    /// Every sample loaded this session, by absolute path. Undo can bring a
    /// sample back without reading the disk again.
    bank: HashMap<String, Arc<Sample>>,
    /// The clips' audio, by path; it shares the samples' budget.
    clip_bank: ClipBank,
    /// Reads the long clip files that stream, for the engine.
    streamer: Arc<Streamer>,
    /// The streamer's dropouts and read failures last reported.
    stream_seen: (u32, u32),
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    /// The bytes of plugin states the history keeps beyond the project's:
    /// [`HISTORY_STATE_BYTES`], less in tests.
    state_budget: usize,
    /// Stops the next edit merging into a change that was just undone/redone.
    sealed: bool,
    link: Option<EngineLink>,
    sample_rate: u32,
    audio_label: String,
    /// The output the user asked for (the run loop keeps it current).
    pub audio_config: StreamConfig,
    /// A device change the picker asked for, for the run loop to make.
    audio_request: Option<StreamConfig>,
    /// The open MIDI input's id and name.
    pub midi_input: Option<(String, String)>,
    /// A MIDI input change (`None`: off) the picker asked for.
    midi_request: Option<Option<String>>,
    /// The open MIDI output's id and name.
    pub midi_output: Option<(String, String)>,
    /// A MIDI output change (`None`: off) the picker asked for.
    midi_out_request: Option<Option<String>>,
    /// What else goes to the MIDI output (settings).
    pub midi_out: MidiOut,
    /// When the metronome clicks in this session.
    metronome: Metronome,
    /// What the settings have it start a session with.
    metronome_option: Metronome,
    /// The track the engine plays live notes on, as last sent.
    live_track_sent: Option<usize>,
    /// When the last MIDI note arrived, for the header's activity light.
    midi_seen: Option<Instant>,
    /// Every controller moved since the MIDI input opened, by channel and
    /// number.
    turned: HashMap<(u8, u8), Turned>,
    learning: Option<Learning>,
    /// While a controller sets a parameter.
    turning: bool,
    /// MIDI notes write steps at the cursor.
    pub step_entry: bool,
    /// The input device to record from (`None`: the system default).
    pub input_device: Option<String>,
    take: Option<Take>,
    /// Notes being recorded from the live track.
    note_rec: Option<NoteRecording>,
    /// The last id given a take onto an audio track.
    song_take_id: u16,
    /// How notes are recorded.
    pub recording: Recording,
    /// While counting in: the beat counted and the beats to count.
    count_in: Option<(u32, u32)>,
    /// Keys (channel, note) held during step entry, and the notes of the
    /// step they write.
    entry_held: Vec<(u8, u8)>,
    entry_notes: Vec<(u8, u8)>,
    /// The undo step the chord being entered is building (its time and
    /// latest edit), so more keys extend it instead of adding steps.
    entry_change: Option<(Instant, Edit)>,
    taps: Taps,
    /// When the undo step the run of taps is building was made.
    tap_change: Option<Instant>,
    status: Option<(String, Instant)>,
    meters: [f32; MAX_TRACKS],
    master_meter: [f32; 2],
    /// Compressor gain reduction per track and the limiter's, in dB (>= 0),
    /// falling back slowly like the level meters.
    reduction: [f32; MAX_TRACKS],
    /// Level and compressor gain reduction per group bus, likewise.
    group_meters: [f32; MAX_GROUPS],
    group_reduction: [f32; MAX_GROUPS],
    limiter_reduction: f32,
    /// Momentary, short-term and integrated loudness in LUFS (NaN: none).
    loudness: [f32; 3],
    cpu: f32,
    playing: bool,
    play_pos: Option<PlayPosition>,
    /// The pattern and step each track played last.
    track_play: [Option<(u8, u8)>; MAX_TRACKS],
    pub keys: Keymap,
    pub theme: Theme,
    /// The built-in theme the colours start from.
    theme_base: &'static str,
    /// Whether the editor takes the mouse.
    pub mouse: bool,
    /// A change of [`App::mouse`] for the run loop to make in the terminal.
    mouse_request: Option<bool>,
    /// The settings file the settings page writes (`None`: there is none).
    settings_path: Option<PathBuf>,
    last_sound: Option<sounds::Source>,
    /// The names tracks took from sounds, which the next sound's may replace.
    sound_names: BTreeSet<String>,
    settings_page: SettingsPage,
    /// The settings page changed something not yet written.
    settings_changed: bool,
    /// The settings as loaded or last written: what the page's changes are
    /// measured from when they are merged into the file.
    settings_saved: Settings,
    /// How many lines of the key list the last frame showed, so scrolling
    /// stops where the end is in view.
    help_rows: Cell<usize>,
    /// The columns the key list was last drawn in, which its lines wrap to.
    help_width: Cell<u16>,
    /// What the last frame drew where, for the mouse.
    hits: RefCell<Vec<Hit>>,
    /// The last frame was too small to show the editor: what is typed or
    /// clicked waits until it is not, since nothing it did could be seen.
    hidden: Cell<bool>,
    /// The highest pitch the piano roll showed; it scrolls only when the
    /// cursor leaves the view, so a click does not move what is under the
    /// pointer. `None` centres the cursor.
    roll_top: Cell<Option<u8>>,
    /// The drag the left button started, if it is still held.
    stroke: Option<Stroke>,
    /// The undo step the drag is building, so each cell it crosses joins it.
    stroke_at: Option<Instant>,
    /// The catalog of installed plugins and the host of the engine's
    /// instances.
    plugins: Plugins,
    /// An instance made before the edit that needs it, so a plugin that
    /// cannot load leaves the project as it was.
    ready: Option<(PluginRef, Instance)>,
    /// The engine's instances by where they play, to show and set their
    /// parameters and save their states into the project.
    live: Vec<Live>,
    /// Values sent to plugins from the panel that they may not have yet.
    pending: Vec<Pending>,
    /// Values a plugin had yet to get when its engine went: the plugin
    /// place, the plugin, the parameter and the value, sent again to the
    /// instance made for that place, until every place has been given one.
    carried: Vec<(PluginPlace, PluginRef, u32, f64)>,
    /// The serial of the last value sent to a plugin from the panel.
    serial: u64,
    /// The engine's [`Shared::latency_over`] as last seen.
    late: bool,
    /// A state was saved into the project before its plugin had every
    /// value sent to it from the panel: once it has, the project is
    /// unsaved again.
    unsettled: bool,
    /// While undo or redo applies its edits: the plugin places they made,
    /// given instances once the states they had are back.
    created: Option<Vec<(PluginPlace, PluginRef)>>,
}

/// Something on screen the mouse can point at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    /// Shown, but does nothing (it covers what is drawn under it).
    Inert,
    Play,
    Tempo,
    Swing,
    Pattern,
    Length,
    Division,
    Meter,
    /// The project's scale.
    Scale,
    /// A step column's beat label.
    Ruler,
    Track(usize),
    Mute(usize),
    Solo(usize),
    /// A track's step: the track and the step.
    Step(usize, usize),
    /// A piano-roll key.
    Pitch(u8),
    /// A piano-roll cell: the step and the pitch.
    Note(usize, u8),
    Lane(usize),
    /// An automation cell: the lane and the step.
    Point(usize, usize),
    /// A song entry.
    Entry(usize),
    /// A song entry's tempo point, on the song view's tempo row.
    TempoPoint(usize),
    /// What a track plays in a song entry: the entry and the track.
    Part(usize, usize),
    /// A song entry on the song line under the piano roll and automation.
    SongCell(usize),
    /// A name on the song's marker line, by its index.
    Marker(usize),
    /// The parameter panel, outside a parameter.
    Panel,
    Param(usize),
    /// A list entry in a picker.
    Item(usize),
    /// A device picker page: the input page or the output page.
    Tab(bool),
    /// A settings page tab, by its index.
    SettingsTab(usize),
    /// A column of the clip view's ruler.
    ClipColumn(usize),
    /// A column of an audio track's row in the clip view: the track and
    /// the column.
    ClipCell(usize, usize),
}

/// A span of one screen row and what it shows.
#[derive(Clone, Copy, Debug)]
struct Hit {
    x: u16,
    y: u16,
    width: u16,
    target: Target,
}

/// What dragging with the left button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    /// Fills (`on`) or clears the steps of `track` the pointer crosses on
    /// row `y`; `last` is the step it reached.
    Paint { track: usize, on: bool, y: u16, last: usize },
    /// Sets the length of the note at `step` to reach the step under the
    /// pointer on row `y`. `remove`: the press was on that note, which goes
    /// if the button is let go without dragging.
    Length { step: usize, pitch: u8, y: u16, remove: bool },
}

/// A note's name in a grid cell of three columns. The sharps of octave -1,
/// the only names longer, keep the sign of the octave without its digit:
/// it is the one octave below zero, so `C#-` is still only C#-1.
fn cell_note_name(note: u8) -> String {
    let name = note_name(note);
    match name.strip_suffix("-1") {
        Some(sharp) if name.len() > 3 => format!("{sharp}-"),
        _ => name,
    }
}

/// What `a` asks, short enough for an 80-column terminal.
const ADD_TRACK_PROMPT: &str = "1 Synth 2 Kick 3 Snare 4 Hat 5 Open hat 6 Clap 7 Sampler 8 Plugin 9 FM 0 Audio";
/// The same, short enough for the narrowest terminal TINVO runs in.
const ADD_TRACK_SHORT: &str = "1Synth 2Kick 3Snare 4Hat 5OHat 6Clap 7Sampler 8Plugin 9FM 0Audio";

impl App {
    pub fn new(
        project: Project,
        path: Option<PathBuf>,
        link: Option<EngineLink>,
        sample_rate: u32,
        audio_label: String,
    ) -> Self {
        let brushes = project
            .tracks
            .iter()
            .map(|t| {
                // Start from the first programmed step so new steps match.
                t.steps.iter().flatten().flatten().next().copied().unwrap_or(Step::new(t.kind.default_note(), 100, 1))
            })
            .collect();
        let saved_files = files_of(&project);
        let home = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            project,
            path: path.map(|p| std::path::absolute(&p).unwrap_or(p)),
            home,
            dirty: false,
            revision: 0,
            autosave: Autosave::default(),
            autosave_failed: false,
            saved_files,
            lock: None,
            track: 0,
            step: 0,
            param: 0,
            focus: Focus::Grid,
            roll: false,
            roll_note: 48,
            mode: Mode::Normal,
            pattern: 0,
            song_view: false,
            clip_view: false,
            clip_cursor: (0, 0),
            clip_unit: 1,
            clip_pick: None,
            clip_merge: None,
            reworking: None,
            tune_text: crate::warp::tune::Tuning::default().text(),
            song_cursor: 0,
            song_row: 0,
            auto_view: false,
            lane: 0,
            page: Page::Instrument,
            inserts_of: InsertsOf::Track,
            plugin_page: (ChainId::Master, 0),
            export_format: SampleFormat::Pcm24,
            export_loops: 4,
            slice_text: crate::slice::How::Transients(crate::slice::DEFAULT_SENSITIVITY).text(),
            prompt_back: 0,
            paste_cut: false,
            export_source: Source::Auto,
            quit: false,
            quit_confirmed: false,
            brushes,
            clipboard: None,
            bank: HashMap::new(),
            clip_bank: ClipBank::new(),
            streamer: Arc::new(Streamer::new()),
            stream_seen: (0, 0),
            undo: VecDeque::new(),
            redo: Vec::new(),
            state_budget: HISTORY_STATE_BYTES,
            sealed: false,
            link,
            sample_rate,
            audio_label,
            audio_config: StreamConfig::default(),
            audio_request: None,
            midi_input: None,
            midi_request: None,
            midi_output: None,
            midi_out_request: None,
            midi_out: MidiOut::default(),
            metronome: Metronome::default(),
            metronome_option: Metronome::default(),
            live_track_sent: None,
            midi_seen: None,
            turned: HashMap::new(),
            learning: None,
            turning: false,
            step_entry: false,
            input_device: None,
            take: None,
            note_rec: None,
            song_take_id: 0,
            recording: Recording::default(),
            count_in: None,
            entry_held: Vec::new(),
            entry_notes: Vec::new(),
            entry_change: None,
            taps: Taps::default(),
            tap_change: None,
            status: None,
            meters: [0.0; MAX_TRACKS],
            master_meter: [0.0; 2],
            reduction: [0.0; MAX_TRACKS],
            group_meters: [0.0; MAX_GROUPS],
            group_reduction: [0.0; MAX_GROUPS],
            limiter_reduction: 0.0,
            loudness: [f32::NAN; 3],
            cpu: 0.0,
            playing: false,
            play_pos: None,
            track_play: [None; MAX_TRACKS],
            keys: Keymap::default(),
            theme: Theme::default(),
            theme_base: theme_mod::BUILT_IN[0],
            mouse: true,
            mouse_request: None,
            settings_path: None,
            last_sound: None,
            sound_names: BTreeSet::new(),
            settings_page: SettingsPage::default(),
            settings_changed: false,
            settings_saved: Settings::default(),
            help_rows: Cell::new(1),
            help_width: Cell::new(MIN_W),
            hits: RefCell::new(Vec::new()),
            hidden: Cell::new(false),
            roll_top: Cell::new(None),
            stroke: None,
            stroke_at: None,
            plugins: Plugins::new(),
            ready: None,
            live: Vec::new(),
            pending: Vec::new(),
            carried: Vec::new(),
            serial: 0,
            late: false,
            unsettled: false,
            created: None,
        }
    }

    /// Scans the installed plugins in the background; the engine gets
    /// instances once the catalog has come.
    ///
    /// # Safety
    /// As [`Plugins::start_scan`]: on the thread CLAP calls main, trusting
    /// the plugins installed.
    pub unsafe fn scan_plugins(&mut self) {
        // SAFETY: by the caller's promise.
        unsafe { self.plugins.start_scan() }
    }

    /// Uses `catalog` for the plugins, as a finished scan would.
    ///
    /// # Safety
    /// As [`Plugins::with_catalog`].
    pub unsafe fn with_plugin_catalog(mut self, catalog: crate::clap::scan::Catalog) -> Self {
        // SAFETY: by the caller's promise.
        self.plugins = unsafe { std::mem::take(&mut self.plugins).with_catalog(catalog) };
        self.catalog_arrived();
        self
    }

    /// Whether plugins play in the engine, whose requests want serving
    /// often.
    pub fn plugins_playing(&self) -> bool {
        self.link.is_some() && self.plugins.any_made()
    }

    /// What could not play, as the plugin list shows it.
    pub fn plugin_problems(&self) -> &[String] {
        self.plugins.problems()
    }

    /// Uses the key bindings and colours of `settings`.
    pub fn with_settings(mut self, settings: Settings) -> Self {
        self.settings_saved = settings.clone();
        self.keys = settings.keys;
        self.theme = settings.theme;
        self.theme_base = settings.base;
        self.mouse = settings.mouse;
        self.recording = settings.recording;
        self.midi_out = settings.midi_out;
        (self.metronome, self.metronome_option) = (settings.metronome, settings.metronome);
        self
    }

    /// The settings file the settings page writes to.
    pub fn with_settings_file(mut self, path: Option<PathBuf>) -> Self {
        self.settings_path = path;
        self
    }

    /// The settings in use.
    pub fn settings(&self) -> Settings {
        Settings {
            keys: self.keys.clone(),
            base: self.theme_base,
            theme: self.theme.clone(),
            mouse: self.mouse,
            recording: self.recording,
            metronome: self.metronome_option,
            midi_out: self.midi_out,
            trusted_servers: self.settings_saved.trusted_servers.clone(),
        }
    }

    /// A change to the terminal's mouse reporting the run loop must make.
    pub fn take_mouse_request(&mut self) -> Option<bool> {
        self.mouse_request.take()
    }

    /// The first key of `a`, for hints in messages.
    fn k(&self, a: Action) -> String {
        self.keys.label(a)
    }

    fn style(&self, r: Role) -> Style {
        self.theme.get(r)
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    pub fn status_text(&self) -> Option<&str> {
        self.status.as_ref().map(|(s, _)| s.as_str())
    }

    /// The news, while it is new.
    fn news(&self) -> Option<&str> {
        let fresh = |(m, t): &&(String, Instant)| !m.is_empty() && t.elapsed() < news_time(m);
        self.status.as_ref().filter(fresh).map(|(m, _)| m.as_str())
    }

    /// Draws news over the rows from `y - lines + 1` to `y`: as many as it
    /// needs, up to [`NEWS_LINES`].
    fn draw_news(&self, s: &mut Screen, y: u16, text: &str) {
        let lines = news_lines(text, usize::from(s.width()), NEWS_LINES);
        let first = y.saturating_sub(lines.len() as u16 - 1);
        for (y, line) in (first..).zip(&lines) {
            s.fill(0, y, s.width(), ' ', self.style(Role::StatusBar));
            s.put(0, y, line, self.style(Role::Message));
            // What is under it cannot be seen, so not clicked either.
            self.hit(0, y, s.width(), Target::Inert);
        }
    }

    /// Draws news below a full-screen list, and the list's key hints under
    /// it: a row lower while the news takes two, so it covers no entry.
    fn draw_list_end(&self, s: &mut Screen, hints: &str) {
        let y = s.height().saturating_sub(2);
        let lines = self.news().map_or(Vec::new(), |m| news_lines(m, list_cols(s), 2));
        for (k, line) in lines.iter().enumerate() {
            s.put(2, y.saturating_sub(1) + k as u16, line, self.style(Role::Message));
        }
        s.put(2, y + u16::from(lines.len() > 1), hints, self.style(Role::Dim));
    }

    /// Called when the audio stream dies; the session continues offline
    /// until the run loop reconnects.
    pub fn audio_failed(&mut self, err: String) {
        self.finish_note_recording();
        // Before the instances it played come home and are destroyed.
        self.keep_leaving_changes();
        self.sync_states();
        self.plugins.close_windows();
        if self.link.take().is_some() {
            self.audio_label = "audio offline".into();
            self.playing = false;
            self.play_pos = None;
            self.set_status(format!("Audio stopped: {err}. Reconnecting; editing and export still work."));
        }
    }

    /// Takes over a new engine after the output was (re)opened. Playback
    /// stops: the new engine starts from the project, at its start.
    pub fn reconnect(&mut self, link: EngineLink, sample_rate: u32, label: String) {
        self.finish_note_recording();
        if self.take.as_ref().is_some_and(|t| t.song.is_some()) {
            self.end_song_take(Some("the audio output changed".into()), false);
        }
        self.keep_leaving_changes();
        self.link = Some(link);
        self.send(Command::SetMidiClock(self.midi_out.clock));
        self.send(Command::SetMetronome(self.metronome));
        self.count_in = None;
        self.live_track_sent = None;
        self.sample_rate = sample_rate;
        self.audio_label = label;
        self.playing = false;
        self.play_pos = None;
        self.meters = [0.0; MAX_TRACKS];
        self.master_meter = [0.0; 2];
        self.reduction = [0.0; MAX_TRACKS];
        self.group_meters = [0.0; MAX_GROUPS];
        self.group_reduction = [0.0; MAX_GROUPS];
        self.limiter_reduction = 0.0;
        self.loudness = [f32::NAN; 3];
        // A new engine has no instances: the old ones went with the old,
        // whose states the new start from, and the values they had yet to
        // get.
        self.sync_states();
        // Those carried already were set with no engine to get them.
        for p in &self.pending {
            let Some(l) = self.live.iter().find(|l| l.handle.token() == p.token) else { continue };
            let Some(plugin) = self.plugins.plugin_of(p.token) else { continue };
            self.carried.retain(|c| (c.0, c.1, c.2) != (l.place, plugin, p.id));
            self.carried.push((l.place, plugin, p.id, p.value));
        }
        self.live.clear();
        self.pending.clear();
        self.late = false;
        self.plugins.forget_made();
        self.attach_all();
    }

    /// Whether a recording is running.
    pub fn recording(&self) -> bool {
        self.take.is_some()
    }

    /// Starts recording into the selected sampler track, or stops and
    /// loads the recording. On an audio track, it records a take while the
    /// song plays and places it as a clip ([`App::begin_song_take`]).
    pub fn toggle_recording(&mut self) {
        if let Some(take) = &self.take {
            if take.song.is_some() {
                self.stop_song_take();
            } else {
                self.finish_take(true, None);
            }
            return;
        }
        let add = self.k(Action::AddTrack);
        if !self.song_view && self.project.tracks.get(self.track).is_some_and(|t| t.kind == InstrumentKind::Audio) {
            self.record_onto_audio_track();
            return;
        }
        if self.song_view || self.clip_view || self.track >= self.track_count() {
            self.set_status(format!("Select a sampler track to record into ({add}, 7 adds one)"));
            return;
        }
        if self.project.tracks[self.track].kind != InstrumentKind::Sampler {
            self.set_status(format!("Recordings go into sampler tracks ({add}, 7 adds one)"));
            return;
        }
        let path = self.take_path();
        match Recorder::start(self.input_device.as_deref(), &path) {
            Ok(recorder) => {
                let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
                let stop = self.k(Action::Record);
                self.set_status(format!("Recording from {} into {name} ({stop} stops)", recorder.device()));
                self.take = Some(Take { recorder, track: Some(self.track), level: 0.0, song: None });
            }
            Err(e) => self.set_status(format!("Cannot record: {e}")),
        }
    }

    /// Where the next take of the selected track goes: beside the project,
    /// or in the working folder.
    fn take_path(&self) -> PathBuf {
        let dir = self.audio_folder();
        let stem = self.path.as_ref().and_then(|p| p.file_stem()).map_or("untitled".into(), |s| s.to_string_lossy());
        record_mod::next_take_path_except(&dir, &stem, &self.project.tracks[self.track].name, self.named_files())
    }

    /// Where the audio files the editor makes go: beside the project, or
    /// in the working folder the session started in.
    fn audio_folder(&self) -> PathBuf {
        match self.path.as_ref().map(|p| crate::fsutil::through_links(p)).as_ref().and_then(|p| p.parent()) {
            Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
            _ => self.home.clone(),
        }
    }

    /// `path` as a status names it ([`shown_from`] the session's start).
    fn shown(&self, path: &Path) -> String {
        shown_from(&self.home, path)
    }

    /// A path typed in a prompt, made absolute from the folder the session
    /// started in, whatever the working folder is now: as statuses and
    /// prompts name paths from there, `song.tvo` is the project's own. A
    /// server it is on may be connected to: the user named it.
    fn typed_path(&self, text: &str) -> PathBuf {
        let path = if Path::new(text).has_root() {
            sample_mod::absolute(text)
        } else {
            // Not by way of text: the folder's name need not be Unicode.
            let path = self.home.join(text);
            std::path::absolute(&path).unwrap_or(path)
        };
        crate::servers::allow_named(&path);
        path
    }

    /// Whether a path leads where a file the project, its saved file or its
    /// history names is, or was: a recording put there would play in its
    /// place once undo brings it back, or the project is opened again.
    fn named_files(&self) -> impl Fn(&Path) -> bool + use<> {
        let mut files = self.kept_files();
        files.extend(files_of(&self.project));
        files.sort_unstable();
        files.dedup();
        let keys: Vec<PathBuf> = files.iter().map(|f| crate::fsutil::resolved(Path::new(f))).collect();
        // Without case anywhere: the folder may be on a file system that
        // ignores it.
        move |p: &Path| {
            let p = crate::fsutil::resolved(p);
            keys.iter().any(|k| crate::fsutil::same_any_case(k, &p))
        }
    }

    /// Records a take onto the selected audio track: the input opens, the
    /// song plays (counted in, as the settings say) from the clip view's
    /// entry, and the take is placed there as a clip when it ends.
    fn record_onto_audio_track(&mut self) {
        if self.link.is_none() {
            return self.set_status("Recording onto an audio track plays the song: there is no audio output");
        }
        if self.project.song.is_empty() {
            let add = self.k(Action::SongView);
            return self
                .set_status(format!("Recording onto an audio track plays the song: it is empty ({add} edits it)"));
        }
        if self.note_rec.is_some() {
            return self.set_status("Notes are being recorded: stop that first");
        }
        let path = self.take_path();
        match Recorder::start(self.input_device.as_deref(), &path) {
            Ok(r) => self.begin_song_take(r),
            Err(e) => self.set_status(format!("Cannot record: {e}")),
        }
    }

    /// Takes `recorder` as a take onto the selected audio track, from the
    /// clip view's entry (the song's first elsewhere). The song starts once
    /// the input has delivered its first buffer.
    fn begin_song_take(&mut self, recorder: Recorder) {
        let tl = self.clip_timeline();
        // A loop region is a punch: from the entry before it, if any, to its end.
        let region = self.project.active_loop();
        let entry = match region {
            Some((a, _)) => a.saturating_sub(1),
            None if self.clip_view => self.clip_cursor(&tl).0 as u16,
            None => 0,
        };

        // Only the output's times from here on.
        if let Some(l) = &mut self.link {
            l.clock_times().for_each(drop);
        }
        let song = SongTake {
            id: 0,
            entry,
            sent: false,
            stopping: false,
            full: false,
            start: None,
            end: None,
            deadline: None,
            out_times: record_mod::Times::default(),
            out_rate: self.sample_rate,
            round_trip_us: self.recording.round_trip_us,
            song: Timeline::new(&self.project, 1),
            region,
            changed: false,
            punch: region,
        };
        let stop = self.k(Action::Record);
        let name = self.project.tracks[self.track].name.clone();
        let from = match region {
            Some((a, b)) => format!("punching in over entries {}-{} from entry {}", a + 1, b + 1, entry + 1),
            None => format!("entry {}", entry + 1),
        };
        self.set_status(format!("Recording onto {name} from {}, {from} ({stop} stops)", recorder.device()));
        self.take = Some(Take { recorder, track: Some(self.track), level: 0.0, song: Some(song) });
    }

    /// Stops the take recorded onto an audio track: the song stops, and the
    /// input is listened to until what played to the end has come back.
    fn stop_song_take(&mut self) {
        let Some(s) = self.take.as_mut().and_then(|t| t.song.as_mut()) else { return };
        if std::mem::replace(&mut s.stopping, true) {
            return;
        }
        if s.sent {
            let id = s.id;
            self.send(Command::StopAudioTake(id));
        } else {
            self.end_song_take(None, false);
        }
    }

    /// Follows a take recorded onto an audio track: starts the song once
    /// the input hears, notes where it started and ended, and places the
    /// take once the input has heard the end.
    fn tick_song_take(&mut self) {
        let Some(link) = &mut self.link else {
            return self.end_song_take(Some("the audio output went away".into()), false);
        };
        let times: Vec<(Instant, u64)> = link.clock_times().collect();
        // The end first: one seen with its start not is then one whose start
        // came after it was read, never one that has none.
        let report = |v: &std::sync::atomic::AtomicU64| unpack_take(v.load(Ordering::Acquire));
        let ended = report(&link.shared.take_end);
        let started = report(&link.shared.take_start);
        let bars = self.recording.count_in;
        let changed = self.take.as_ref().and_then(|t| t.song.as_ref()).is_some_and(|s| s.differs(&self.project));
        let Some(take) = &mut self.take else { return };
        let Some(s) = &mut take.song else { return };
        s.changed |= changed;
        for t in times {
            s.out_times.push(t);
        }
        if !s.sent {
            if take.recorder.delivered() == 0 {
                return;
            }
            // The song may have changed since the take was asked for.
            let Some(&pattern) = self.project.song.get(usize::from(s.entry)) else {
                return self.end_song_take(Some("the song no longer has that entry".into()), false);
            };
            s.sent = true;
            // 1 to u16::MAX - 1, given only to takes sent: 0 is none, and
            // u16::MAX would read as no report.
            self.song_take_id = self.song_take_id % (u16::MAX - 1) + 1;
            s.id = self.song_take_id;
            let meter = self.project.meters[usize::from(pattern)];
            let count_in = (bars > 0).then(|| (bars, meter.beats(), meter.beat_pulses() as u16));
            let (id, entry, end) = (s.id, s.entry, s.punch.map(|p| p.1));
            self.send(Command::RecordAudio { id, entry, end, count_in });
            return;
        }
        if let Some((_, f, moved)) = ended.filter(|r| r.0 == s.id && s.end.is_none()) {
            s.end = Some((f, moved));
            // However long the output's delay holds the end back.
            let heard = f.and_then(|f| s.heard(&take.recorder, f)).unwrap_or(0.0);
            let rate = take.recorder.sample_rate();
            s.deadline = Some(tail_deadline(Instant::now(), heard, take.recorder.delivered(), rate));
        }
        if let Some((_, f, _)) = started.filter(|r| r.0 == s.id) {
            s.start = f;
        }
        let Some(take) = &self.take else { return };
        let Some(s) = &take.song else { return };
        match s.end {
            None => {}
            Some((None, _)) => self.end_song_take(None, false),
            Some((Some(end), _)) => {
                let heard = s.heard(&take.recorder, end).unwrap_or(0.0);
                // And the few frames a crossfade into a clip after it takes.
                let more = crossfade(f64::from(take.recorder.sample_rate())) + 2;
                let done = take.recorder.delivered() as f64 >= heard.ceil() + more as f64;
                if done || s.deadline.is_some_and(|d| Instant::now() >= d) {
                    self.end_song_take(None, true);
                }
            }
        }
    }

    /// Ends the take recorded onto an audio track; with `place`, places
    /// it on its track as a clip, as one undo step. Otherwise the file is
    /// kept, unless the song never started. `why` explains a stop the user
    /// did not ask for.
    fn end_song_take(&mut self, why: Option<String>, place: bool) {
        let Some(mut take) = self.take.take() else { return };
        let Some(s) = take.song.take() else { return };
        // Still running in the engine: it stops there too.
        if s.sent && s.end.is_none() {
            self.send(Command::StopAudioTake(s.id));
        }
        // From where the anchor entry starts: after the pre-roll of a punch.
        let tl = Timeline::new(&self.project, 1);
        let pre = (tl.seconds(usize::from(s.anchor()), 0.0) - tl.seconds(usize::from(s.entry), 0.0)).max(0.0);
        let pre = (pre * f64::from(s.out_rate)).round() as u64;
        let span = s.start.zip(s.end.and_then(|e| e.0)).and_then(|(a, b)| {
            let a = a + pre;
            if b <= a {
                return Some(None);
            }
            Some(Some((s.heard(&take.recorder, a)?, s.heard(&take.recorder, b)?, b - a)))
        });
        let why = why.map_or(String::new(), |w| format!("{w}; "));
        let rec = match take.recorder.finish_except(self.named_files()) {
            Ok(r) => r,
            Err(e) => return self.set_status(format!("Recording stopped: {why}{e}")),
        };
        let file = rec.path.display().to_string();
        // Only where the song surely never started is there nothing to keep:
        // a take whose engine was lost keeps its file.
        if !s.sent || matches!(s.end, Some((None, _))) {
            let _ = std::fs::remove_file(&rec.path);
            return self.set_status(format!("{why}Stopped before the song started: nothing recorded"));
        }
        let secs = rec.seconds();
        if !place {
            return self.set_status(format!("{why}Take not placed; {secs:.1} s recorded to {file}"));
        }
        match self.place_song_take(&s, &rec, take.track, span) {
            Ok(status) => self.set_status(status),
            // First what went wrong: a long path can push the rest off the line.
            Err(e) => self.set_status(format!("Take not placed: {e}; {secs:.1} s recorded to {file}")),
        }
    }

    /// Places the take `rec` on audio track `track`: from where the song's
    /// start came back (`span`: the input frames the song's start and end
    /// came back on, and the output frames between), in place of the clips
    /// starting within it, as one undo step.
    fn place_song_take(
        &mut self,
        s: &SongTake,
        rec: &record_mod::Recording,
        track: Option<usize>,
        span: Option<Option<(f64, f64, u64)>>,
    ) -> Result<String, String> {
        if rec.dropped > 0 {
            return Err(format!("{} input frames were lost, so where it lands is not known", rec.dropped));
        }
        if rec.gaps > 0 {
            return Err("the input lost frames it could not fill in, so where it lands is not known".into());
        }
        if s.end.is_some_and(|e| e.1) {
            return Err("the output's delay changed while it played (the limiter or a plugin)".into());
        }
        let t = track.filter(|&t| self.project.tracks.get(t).is_some_and(|t| t.kind == InstrumentKind::Audio));
        let t = t.ok_or("its audio track is gone")?;
        let tl = Timeline::new(&self.project, 1);
        if s.changed || tl != s.song {
            return Err("the song changed in time while it played".into());
        }
        let span = span.ok_or("where the song started or ended is not known")?;
        let (from, to, out_frames) = span.ok_or("it stopped before the punch-in")?;
        let anchor = s.anchor();
        let from = from.round();
        if from < 0.0 {
            return Err("the song's start came back before the input started".into());
        }
        let (start, end) = (from as u64, to.round().max(0.0) as u64);
        // A full recorder stopped the take: what it holds is placed.
        let cut = s.full && end > rec.frames;
        let end = if cut { rec.frames } else { end };
        if end > rec.frames {
            return Err("the input stopped before the song's end came back".into());
        }
        let len = end.checked_sub(start).filter(|&l| l > 0).ok_or("it is empty")?;
        let path = sample_mod::absolute(&rec.path.display().to_string());
        let key = path.to_string_lossy().into_owned();
        if let Some(why) = sample_mod::unstorable(&key) {
            return Err(why.into());
        }
        let clip = ClipData { start, ..ClipData::new(key.clone(), anchor, 0, len) };
        let secs =
            if cut { len as f64 / f64::from(rec.sample_rate) } else { out_frames as f64 / f64::from(s.out_rate) };
        // A punch that ran to its last entry's end ends there exactly: the
        // frames the engine rounded it to say no more than that.
        let a_secs = tl.seconds(usize::from(anchor), 0.0);
        let boundary = s.punch.map(|(_, b)| {
            let b = usize::from(b) + 1;
            if b < tl.len() { tl.seconds(b, 0.0) - a_secs } else { tl.end() - a_secs }
        });
        let whole = boundary.filter(|&full| (full - secs).abs() * f64::from(s.out_rate) <= 2.0);
        let secs = whole.unwrap_or(secs);
        // A punch lasts no longer than what it punched into, even where the
        // input's clock, running fast, counted more frames for it.
        let mut clip = clip;
        if s.punch.is_some() {
            let most = (secs * f64::from(rec.sample_rate) + 1e-6).floor().max(1.0);
            clip.len = clip.len.min(most as u64);
        }
        let within = |c: &ClipData| in_take(&tl, anchor, secs, f64::from(s.out_rate), c);
        // A clip that was playing where the take ends plays on there again,
        // crossfading in.
        // Only a punch hands over to what plays after it.
        let after = match boundary {
            Some(full) => self.carried_on(&self.project.tracks[t].clips, &tl, a_secs, (secs, full), whole.is_some())?,
            None => None,
        };
        let mut clips: Vec<ClipData> = self.project.tracks[t].clips.iter().filter(|c| !within(c)).cloned().collect();
        if let Some(r) = after.filter(|r| clips.iter().all(|c| c.at() != r.at())) {
            clips.insert(clips.partition_point(|c| c.at() < r.at()), r);
        }
        // A clip on the punch's end fading in (one carried on, now or by an
        // earlier punch): the take plays on into it, to fade out as it is
        // cut off there.
        let next = whole.and_then(|_| tl.position(tl.seconds(usize::from(anchor), 0.0) + secs + clipview::EPSILON));
        let handoff = next.filter(|&(_, p)| p.round() == 0.0).map(|(e, _)| (e as u16, 0));
        let plays = |c: &ClipData| self.clip_bank.get(&c.path).is_some_and(|a| clipview::played(c, a) > 0);
        if clips.iter().any(|c| Some(c.at()) == handoff && c.fade_in > 0 && plays(c)) {
            let more = crossfade(f64::from(rec.sample_rate)) + 2;
            clip.len = (clip.len + more).min(rec.frames - clip.start);
        }
        clips.insert(clips.partition_point(|c| c.at() < clip.at()), clip.clone());
        if let Some(why) = crate::clip::list_problem(&clips) {
            return Err(why);
        }
        let mut bank = self.clip_bank.clone();
        bank.remove(&key);
        let left = sample_mod::PROJECT_FRAMES.saturating_sub(self.project_cost(t, &clips, &bank));
        let audio = Arc::new(crate::clip::load_within(&path, left, &self.streamer)?);
        bank.insert(key.clone(), Arc::clone(&audio));
        if self.project_cost(t, &clips, &bank) > sample_mod::PROJECT_FRAMES {
            return Err(format!("it takes more than the {left} values of audio the project has left"));
        }
        self.clip_bank.insert(key, Arc::clone(&audio));
        let replaced = self.project.tracks[t].clips.iter().filter(|c| within(c)).count();
        // Kept for comping, the oldest forgotten once there are as many as
        // a track keeps (its file stays).
        let mut takes = self.project.tracks[t].takes.to_vec();
        if takes.len() >= crate::clip::MAX_TAKES {
            takes.remove(0);
        }
        takes.push(clip.clone());
        let count = takes.len();
        self.set_clips_with(t, clips, Some(takes), "record clip", None);
        self.clip_pick = Some((t, clip.at()));
        let trip = match s.round_trip_us {
            0 => "the round trip not measured (tinvo loopback --save measures it)".to_string(),
            us => format!("{} ms round trip", settings_mod::round_trip_text(us)),
        };
        let gave = if replaced > 0 { format!(", in place of {replaced} clip(s)") } else { String::new() };
        let cut = if cut { " · the take stopped at the longest a recording can be" } else { "" };
        Ok(format!(
            "Recorded take {count}: {} onto {}, entry {}{gave}{cut} · {trip}",
            clipview::describe(&clip, Some(&audio)),
            self.project.tracks[t].name,
            anchor + 1
        ))
    }

    /// Ends the recording; with `load`, loads it into its track as one
    /// undo step. `why` explains a stop the user did not ask for. A take
    /// onto an audio track ends unplaced ([`App::end_song_take`]).
    fn finish_take(&mut self, load: bool, why: Option<String>) {
        if self.take.as_ref().is_some_and(|t| t.song.is_some()) {
            return self.end_song_take(why, false);
        }
        let Some(take) = self.take.take() else { return };
        let why = why.map_or(String::new(), |w| format!("{w}; "));
        let rec = match take.recorder.finish_except(self.named_files()) {
            Ok(r) => r,
            Err(e) => {
                self.set_status(format!("Recording stopped: {why}{e}"));
                return;
            }
        };
        let mut lost = String::new();
        if rec.dropped > 0 {
            lost += &format!(" ({} frames lost: the editor fell behind)", rec.dropped);
        }
        if rec.gaps > 0 {
            lost += &format!(" (the input lost frames {} time(s))", rec.gaps);
        }
        let file = rec.path.display().to_string();
        match take.track {
            Some(t) if load && self.project.tracks.get(t).is_some_and(|t| t.kind == InstrumentKind::Sampler) => {
                // A prompt or question open now is about the track selected.
                if self.mode == Mode::Normal {
                    self.track = t;
                }
                match self.load_sample(t, &file) {
                    Ok(()) => self.set_status(format!("{why}Recorded {:.1} s into {file}{lost}", rec.seconds())),
                    Err(e) => self.set_status(format!("{why}Recorded {:.1} s to {file}{lost}. {e}", rec.seconds())),
                }
            }
            _ => {
                let load = self.k(Action::LoadSample);
                self.set_status(format!("{why}Recorded {:.1} s to {file} ({load} loads it){lost}", rec.seconds()));
            }
        }
    }

    /// Moves captured audio to disk and updates the level.
    fn tick_recording(&mut self) {
        // Only a take onto an audio track wants the output's times.
        if self.take.as_ref().is_none_or(|t| t.song.is_none()) {
            if let Some(l) = &mut self.link {
                l.clock_times().for_each(drop);
            }
        }
        let Some(take) = &mut self.take else { return };
        take.level = take.recorder.take_peak().max(take.level * 0.85);
        let song = take.song.is_some();
        match take.recorder.drain() {
            Ok(false) => {}
            Ok(true) if song => {
                if let Some(s) = &mut take.song {
                    s.full = true;
                }
                self.stop_song_take();
            }
            Ok(true) => return self.finish_take(true, Some("longest sample reached".into())),
            Err(e) => return self.finish_take(true, Some(e)),
        }
        if song {
            self.tick_song_take();
        }
    }

    /// Completes a running recording without loading it (the session is
    /// ending).
    pub fn end_recording(&mut self) {
        self.finish_take(false, None);
        self.finish_note_recording();
    }

    /// The MIDI input change the user asked for, if any.
    pub fn take_midi_request(&mut self) -> Option<Option<String>> {
        self.midi_request.take()
    }

    /// Shows the MIDI input picker for `ports`, on the input in use.
    pub fn open_midi_picker(&mut self, ports: Vec<midi::Port>) {
        let cursor =
            self.midi_input.as_ref().and_then(|(id, _)| ports.iter().position(|p| &p.id == id)).map_or(0, |i| i + 1);
        self.mode = Mode::MidiInputs(MidiPicker { ports, cursor, output: false });
    }

    /// The MIDI output change the user asked for, if any.
    pub fn take_midi_out_request(&mut self) -> Option<Option<String>> {
        self.midi_out_request.take()
    }

    /// Shows the MIDI output picker for `ports`, on the output in use.
    pub fn open_midi_out_picker(&mut self, ports: Vec<midi::Port>) {
        let cursor =
            self.midi_output.as_ref().and_then(|(id, _)| ports.iter().position(|p| &p.id == id)).map_or(0, |i| i + 1);
        self.mode = Mode::MidiInputs(MidiPicker { ports, cursor, output: true });
    }

    /// Whether `key` closes a list: Esc, a quit key, or the key that opened
    /// it.
    fn closes_list(&self, key: Key, opener: Action) -> bool {
        key == Key::Esc || self.keys.is(Action::Quit, key) || self.keys.is(opener, key)
    }

    fn key_midi(&mut self, p: MidiPicker, key: Key) {
        if self.closes_list(key, if p.output { Action::MidiOutputs } else { Action::MidiInputs }) {
            self.mode = Mode::Normal;
            return;
        }
        let a = self.keys.action(&[Context::Nav], key);
        self.midi_action(p, a);
    }

    fn midi_action(&mut self, mut p: MidiPicker, a: Option<Action>) {
        match a {
            Some(Action::Up) => p.cursor = p.cursor.saturating_sub(1),
            Some(Action::Down) => p.cursor = (p.cursor + 1).min(p.ports.len()),
            Some(Action::Enter) => {
                let id = p.cursor.checked_sub(1).map(|i| p.ports[i].id.clone());
                if p.output {
                    self.midi_out_request = Some(id);
                } else {
                    self.midi_request = Some(id);
                }
                self.mode = Mode::Normal;
                return;
            }
            _ => {}
        }
        self.mode = Mode::MidiInputs(p);
    }

    /// Forgets the keys held for step entry: their releases will not come.
    fn midi_reset(&mut self) {
        self.entry_held.clear();
        self.entry_notes.clear();
    }

    /// Handles a message from the MIDI input (the engine has already played
    /// it): with step entry on, keys that play the selected track write the
    /// step under the cursor. Keys pressed together make a chord; releasing
    /// them all moves on, whatever is selected by then.
    pub fn midi_message(&mut self, m: Message) {
        self.midi_seen = Some(Instant::now());
        let entering = self.step_entry
            && !self.hidden.get()
            && self.note_rec.is_none()
            && self.mode == Mode::Normal
            && !self.song_view
            && !self.clip_view
            && !self.auto_view
            && self.track < self.track_count();
        match m {
            Message::NoteOn { channel, note, velocity } => {
                if !entering || !self.plays_selected(channel) || self.entry_held.contains(&(channel, note)) {
                    return;
                }
                self.entry_held.push((channel, note));
                if self.entry_notes.len() < MAX_CHORD && !self.entry_notes.iter().any(|&(n, _)| n == note) {
                    self.entry_notes.push((note, velocity));
                    self.write_entry();
                }
            }
            Message::Lost => self.midi_reset(),
            // The keys of a channel ended at once, as their releases would.
            Message::Control { channel, controller: midi::ALL_SOUND_OFF | midi::ALL_NOTES_OFF..=127, .. } => {
                let before = self.entry_held.len();
                self.entry_held.retain(|&(c, _)| c != channel);
                if self.entry_held.len() < before {
                    self.entry_keys_up(entering);
                }
            }
            Message::Control { .. } | Message::Bend { .. } => {}
            Message::NoteOff { channel, note } => {
                let Some(i) = self.entry_held.iter().position(|&k| k == (channel, note)) else { return };
                self.entry_held.swap_remove(i);
                self.entry_keys_up(entering);
            }
        }
    }

    /// After a key of step entry is up: once none is down, the chord is
    /// done and the cursor moves on.
    fn entry_keys_up(&mut self, entering: bool) {
        if self.entry_held.is_empty() {
            self.entry_notes.clear();
            if entering {
                self.step = (self.step + 1) % self.pattern_len().max(1);
            }
        }
    }

    /// Whether MIDI `channel` plays the selected track: no track has it, so
    /// it plays the selected one, or the selected track has it.
    fn plays_selected(&self, channel: u8) -> bool {
        let mut own = self.project.tracks.iter().enumerate().filter(|(_, t)| t.channel == Some(channel));
        own.clone().next().is_none() || own.any(|(i, _)| i == self.track)
    }

    /// Sets the selected track's MIDI channel from what was typed.
    fn set_channel(&mut self, text: &str) {
        let channel = match text {
            "" => None,
            t => match t.parse::<u8>() {
                Ok(c @ 1..=16) => Some(c - 1),
                _ => {
                    self.set_status(format!("Not changed: a MIDI channel is 1 to 16, not '{t}'"));
                    return;
                }
            },
        };
        if self.edit(Edit::SetChannel { track: self.track as u8, channel }) {
            let name = &self.project.tracks[self.track].name;
            self.set_status(match channel {
                Some(c) => format!("MIDI channel {} plays {name}", c + 1),
                None => format!("{name} plays MIDI only while selected"),
            });
        }
    }

    /// Writes the step the held keys make, as one undo step per chord.
    fn write_entry(&mut self) {
        let kind = self.project.tracks[self.track].kind;
        let mut s = self.brushes[self.track];
        let &(root, _) = self.entry_notes.iter().min().expect("a key is held");
        s.velocity = self.entry_notes[0].1;
        s.chord = [0; MAX_CHORD - 1];
        if !kind.is_drum() {
            s.note = root;
            let mut ivs: Vec<u8> = self.entry_notes.iter().map(|&(n, _)| n - root).filter(|&i| i > 0).collect();
            ivs.sort_unstable();
            for (slot, i) in s.chord.iter_mut().zip(ivs) {
                *slot = i;
            }
        }
        let s = s.sanitized();
        let (track, pattern, step) = (self.track as u8, self.pattern as u8, self.step as u8);
        let e = Edit::SetStep { track, pattern, step, value: Some(s) };
        // A chord goes on in its undo step while it stays on its step; the
        // step's inverse is that of the cell it began on.
        let ours = self.entry_notes.len() > 1
            && self.entry_change.is_some_and(|(at, last)| {
                let here = matches!(last, Edit::SetStep { track: t, pattern: p, step: st, .. }
                    if (t, p, st) == (track, pattern, step));
                here && self.redo.is_empty() && self.undo.back().is_some_and(|c| c.at == at && c.redo == [last])
            });
        let written = if ours {
            // Same step, so the undo step's inverse (the step before the
            // first key) still holds; only its redo moves on.
            match self.apply_raw(e) {
                Some(applied) => {
                    let last = self.undo.back_mut().expect("checked above");
                    last.redo = vec![applied];
                    self.entry_change = Some((last.at, applied));
                    true
                }
                None => false,
            }
        } else {
            let before = self.undo.back().map(|c| c.at);
            let done = self.edit_with(e, false);
            // Only a change this edit pushed (not a no-op) may be extended.
            self.entry_change = self.undo.back().filter(|c| Some(c.at) != before && c.redo == [e]).map(|c| (c.at, e));
            done
        };
        if written {
            self.touch();
            self.set_status(format!("Step {}: {}", self.step + 1, step_label(&s, kind)));
        }
    }

    /// The output change the user asked for, if any.
    pub fn take_audio_request(&mut self) -> Option<StreamConfig> {
        self.audio_request.take()
    }

    /// Shows the device picker for `devices`, on the device in use.
    pub fn open_device_picker(&mut self, devices: Vec<Device>, inputs: Vec<Device>) {
        let at = |list: &[Device], id: Option<&String>| {
            id.and_then(|id| list.iter().position(|d| &d.id == id)).map_or(0, |i| i + 1)
        };
        self.mode = Mode::Devices(DevicePicker {
            cursor: at(&devices, self.audio_config.device.as_ref()),
            input_cursor: at(&inputs, self.input_device.as_ref()),
            devices,
            inputs,
            low_latency: self.audio_config.low_latency,
            input_page: false,
        });
    }

    fn key_devices(&mut self, p: DevicePicker, key: Key) {
        if self.closes_list(key, Action::Devices) {
            self.mode = Mode::Normal;
            return;
        }
        let a = self.keys.action(&[Context::Nav, Context::Global], key);
        self.devices_action(p, a);
    }

    fn devices_action(&mut self, mut p: DevicePicker, a: Option<Action>) {
        let (cursor, len) =
            if p.input_page { (&mut p.input_cursor, p.inputs.len()) } else { (&mut p.cursor, p.devices.len()) };
        match a {
            Some(Action::Left | Action::Right) => p.input_page = !p.input_page,
            Some(Action::Up) => *cursor = cursor.saturating_sub(1),
            Some(Action::Down) => *cursor = (*cursor + 1).min(len),
            Some(Action::Focus) if !p.input_page => p.low_latency = !p.low_latency,
            Some(Action::Enter) if p.input_page => {
                let chosen = p.input_cursor.checked_sub(1).map(|i| &p.inputs[i]);
                self.input_device = chosen.map(|d| d.id.clone());
                let name = chosen.map_or("the system default", |d| d.name.as_str());
                let later = if self.take.is_some() { " (from the next recording)" } else { "" };
                self.set_status(format!("Recording input: {name}{later}"));
                self.mode = Mode::Normal;
                return;
            }
            Some(Action::Enter) => {
                let device = p.cursor.checked_sub(1).map(|i| p.devices[i].id.clone());
                self.audio_request = Some(StreamConfig { device, low_latency: p.low_latency });
                self.mode = Mode::Normal;
                return;
            }
            _ => {}
        }
        self.mode = Mode::Devices(p);
    }

    /// Applies a user edit as its own undo step. Returns whether it was valid.
    pub fn edit(&mut self, e: Edit) -> bool {
        self.edit_with(e, false)
    }

    /// Like [`App::edit`]; with `coalesce`, quick repeats on the same value
    /// merge into one undo step.
    fn edit_with(&mut self, e: Edit, coalesce: bool) -> bool {
        let inverse = match self.project.inverse(&e) {
            Ok(v) => v,
            Err(err) => {
                self.set_status(format!("Cannot do that: {err}"));
                return false;
            }
        };
        self.sync_states_before(&[e]);
        let meta_before = self.meta();
        let Some(applied) = self.apply_raw(e) else { return false };
        if unchanged(&inverse, &applied) && self.meta() == meta_before {
            // Already in that state (e.g. tempo at its limit): nothing to undo.
            return true;
        }
        self.touch();
        self.redo.clear();
        let now = Instant::now();
        let key = if coalesce { coalesce_key(&applied) } else { None };
        if let Some(last) = key.and_then(|k| self.nudged(now, |c| c.key == Some(k))) {
            last.redo = vec![applied];
            last.at = now;
            return true;
        }
        let meta_after = self.meta();
        self.push_change(Change {
            undo: inverse,
            redo: vec![applied],
            meta_before,
            meta_after,
            what: describe(&applied),
            key,
            at: now,
            param: None,
        });
        true
    }

    /// The change a nudge at `now` merges into: the one just made, if
    /// `same` has it set the same value. With knobs being turned, one of
    /// those just before it too: they set other values, so their order does
    /// not matter.
    fn nudged(&mut self, now: Instant, same: impl Fn(&Change) -> bool) -> Option<&mut Change> {
        if self.sealed {
            return None;
        }
        let run = if self.turning { usize::MAX } else { 1 };
        let recent = self.undo.iter_mut().rev().take(run);
        recent
            .take_while(|c| (c.key.is_some() || c.param.is_some()) && now.duration_since(c.at) < COALESCE_WINDOW)
            .find(|c| same(c))
    }

    /// Applies several edits as one undo step. Invalid or no-op edits are
    /// skipped.
    fn edit_group(&mut self, edits: Vec<Edit>, what: &'static str) {
        self.edit_group_with(edits, what, |_| {});
    }

    /// [`App::edit_group`], with `f` first changing what [`Meta`] holds, in
    /// the same undo step.
    fn edit_group_with(&mut self, edits: Vec<Edit>, what: &'static str, f: impl FnOnce(&mut Project)) {
        self.sync_states_before(&edits);
        let meta_before = self.meta();
        f(&mut self.project);
        let (mut inverses, mut redo) = (Vec::new(), Vec::new());
        for e in edits {
            let Ok(inverse) = self.project.inverse(&e) else { continue };
            let Some(applied) = self.apply_raw(e) else { continue };
            if !unchanged(&inverse, &applied) {
                inverses.push(inverse);
                redo.push(applied);
            }
        }
        // Undo runs the inverses in reverse order of the edits.
        let undo = inverses.into_iter().rev().flatten().collect();
        let meta_after = self.meta();
        if redo.is_empty() && meta_after == meta_before {
            return;
        }
        self.touch();
        self.redo.clear();
        self.push_change(Change {
            undo,
            redo,
            meta_before,
            meta_after,
            what,
            key: None,
            at: Instant::now(),
            param: None,
        });
    }

    fn push_change(&mut self, c: Change) {
        self.sealed = false;
        self.undo.push_back(c);
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.trim_states();
        self.prune_bank();
    }

    /// Forgets the steps farthest from the present, the oldest undo steps
    /// and then the last redo steps, while the plugin states the history
    /// keeps, and the project does not, take more than its budget. A state
    /// shared by several steps counts once.
    fn trim_states(&mut self) {
        loop {
            let ours: std::collections::HashSet<*const u8> = self
                .project
                .plugin_places()
                .into_iter()
                .filter_map(|(p, _)| self.project.plugin_state(p))
                .map(|s| Arc::as_ptr(s).cast::<u8>())
                .collect();
            let mut seen = std::collections::HashSet::new();
            let bytes: usize = (self.undo.iter().chain(&self.redo))
                .flat_map(|c| c.meta_before.states.iter().chain(&c.meta_after.states))
                .map(|(_, s)| (Arc::as_ptr(s).cast::<u8>(), s.len()))
                .filter(|&(p, _)| !ours.contains(&p) && seen.insert(p))
                .map(|(_, n)| n)
                .sum();
            if bytes <= self.state_budget {
                return;
            }
            if self.undo.pop_front().is_none() {
                self.redo.remove(0);
            }
        }
    }

    /// Drops loaded samples nothing can bring back: no track uses them and
    /// no step of the undo or redo history refers to them.
    fn prune_bank(&mut self) {
        self.prune_bank_within(sample_mod::PROJECT_FRAMES);
    }

    /// [`App::prune_bank`], keeping the history's samples that no track plays
    /// only while they cost at most `budget` frames ([`Sample::cost`]: a
    /// wavetable built from one counts too), the steps nearest
    /// the present first, undo and redo alike; an undo or redo reads the
    /// rest again from disk.
    fn prune_bank_within(&mut self, budget: usize) {
        let Self { bank, clip_bank, project, undo, redo, .. } = self;
        if bank.is_empty() && clip_bank.is_empty() {
            return;
        }
        let mut keep: std::collections::HashSet<&str> =
            project.tracks.iter().flat_map(TrackData::sample_paths).collect();
        let mut keep_clips: std::collections::HashSet<&str> =
            project.tracks.iter().flat_map(TrackData::clip_paths).collect();
        // Steps share a track's zones and clips until they change: each
        // list is read once.
        let (mut lists, mut clip_lists) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        let mut spent = 0;
        // Nearest first, undo and redo alike.
        let (u, r) = (undo.len(), redo.len());
        let steps =
            (1..=u.max(r)).flat_map(|n| [u.checked_sub(n).map(|i| &undo[i]), r.checked_sub(n).map(|i| &redo[i])]);
        let history = steps.flatten().flat_map(|c| c.meta_before.tracks.iter().chain(&c.meta_after.tracks));
        for m in history {
            let zones =
                lists.insert(Arc::as_ptr(&m.zones).cast::<ZoneData>()).then(|| m.zones.iter().map(|z| z.path.as_str()));
            for path in m.sample.as_deref().into_iter().chain(zones.into_iter().flatten()) {
                if let (false, Some(s)) = (keep.contains(path), bank.get(path)) {
                    if spent + s.cost() <= budget {
                        spent += s.cost();
                        keep.insert(path);
                    }
                }
            }
            if clip_lists.insert(Arc::as_ptr(&m.clips).cast::<ClipData>()) {
                for path in m.clip_paths() {
                    if let (false, Some(a)) = (keep_clips.contains(path), clip_bank.get(path)) {
                        if spent + a.cost() <= budget {
                            spent += a.cost();
                            keep_clips.insert(path);
                        }
                    }
                }
            }
        }
        bank.retain(|path, _| keep.contains(path.as_str()));
        clip_bank.retain(|path, _| keep_clips.contains(path.as_str()));
    }

    /// What the clips the tracks play cost of the budget the samples share
    /// ([`crate::clip::cost`]).
    fn clips_used(&self) -> usize {
        crate::clip::cost(self.project.tracks.iter().flat_map(|t| t.clips.iter()), &self.clip_bank)
    }

    /// Reads again the files the tracks play that are not loaded (let go to
    /// keep the history small, or missing until now), as far as the
    /// project's budget allows, and sends the tracks that play them.
    /// Returns those that did not load, each with why.
    fn reload_missing(&mut self) -> Vec<(String, String)> {
        let mut paths: Vec<&str> = self.project.tracks.iter().flat_map(TrackData::sample_paths).collect();
        paths.sort_unstable();
        paths.dedup();
        let (loaded, wanted): (Vec<&str>, Vec<&str>) = paths.into_iter().partition(|p| self.bank.contains_key(*p));
        let mut samples_used: usize = loaded.iter().filter_map(|p| self.bank.get(*p)).map(|s| s.frames()).sum();
        let mut clips: Vec<&str> = self.project.tracks.iter().flat_map(TrackData::clip_paths).collect();
        clips.sort_unstable();
        clips.dedup();
        let clips_wanted: Vec<&str> = clips.into_iter().filter(|p| !self.clip_bank.contains_key(*p)).collect();
        let mut used = samples_used + self.clips_used();
        // What the loaded clips and the ones loaded here take, as they will.
        let mut bank = self.clip_bank.clone();
        let every = || self.project.tracks.iter().flat_map(|t| t.clips.iter());
        let (mut got, mut failed) = (Vec::new(), Vec::new());
        for p in wanted {
            let left = sample_mod::PROJECT_FRAMES.saturating_sub(used).min(sample_mod::MAX_FRAMES);
            match sample_mod::load_within(Path::new(p), left) {
                Ok(s) => {
                    used += s.frames();
                    samples_used += s.frames();
                    got.push((p.to_string(), Arc::new(s)));
                }
                Err(e) => failed.push((p.to_string(), e)),
            }
        }
        let mut got_clips = Vec::new();
        for p in clips_wanted {
            let left = sample_mod::PROJECT_FRAMES.saturating_sub(used);
            match crate::clip::load_within(Path::new(p), left, &self.streamer) {
                Ok(a) => {
                    bank.insert(p.to_string(), Arc::new(a));
                    let now = samples_used + crate::clip::cost(every(), &bank);
                    if now > sample_mod::PROJECT_FRAMES {
                        bank.remove(p);
                        failed.push((
                            p.to_string(),
                            format!("what its clips keep in memory takes more than the {left} values left"),
                        ));
                        continue;
                    }
                    used = now;
                    got_clips.push((p.to_string(), Arc::clone(&bank[p])));
                }
                Err(e) => failed.push((p.to_string(), e)),
            }
        }
        let tracks: Vec<usize> = (0..self.track_count())
            .filter(|&i| self.project.tracks[i].sample_paths().any(|p| got.iter().any(|(k, _)| k == p)))
            .collect();
        let clip_tracks: Vec<usize> = (0..self.track_count())
            .filter(|&i| self.project.tracks[i].clip_paths().any(|p| got_clips.iter().any(|(k, _)| k == p)))
            .collect();
        self.bank.extend(got);
        self.clip_bank.extend(got_clips);
        for i in tracks {
            self.send_sample(i);
        }
        for i in clip_tracks {
            self.send_clips(i);
        }
        failed
    }

    /// After an undo or redo, says which files its tracks play that did
    /// not load, so a silent track is not taken for a restored one.
    fn say_unloaded(&mut self, verb: &str, what: &str, failed: &[(String, String)]) {
        let Some((path, why)) = failed.first() else { return };
        // The loader's errors begin with the path.
        let why = why.strip_prefix(&format!("{path}: ")).unwrap_or(why);
        let more = match failed.len() {
            1 => String::new(),
            n => format!(" (and {} more)", n - 1),
        };
        self.set_status(format!("{verb} {what}, but {path} did not load{more}: {why}"));
    }

    /// Applies an edit to the project and mirrors it to the engine, without
    /// touching the history.
    fn apply_raw(&mut self, e: Edit) -> Option<Edit> {
        match self.project.apply(e) {
            Ok(applied) => {
                match applied {
                    Edit::AddTrack(kind) => self.brushes.push(Step::new(kind.default_note(), 100, 1)),
                    Edit::InsertTrack { index, kind } => {
                        self.brushes.insert(usize::from(index), Step::new(kind.default_note(), 100, 1));
                        // Tracks move: a picked clip's index may be another's.
                        (self.clip_pick, self.clip_merge) = (None, None);
                    }
                    Edit::RemoveTrack(t) => {
                        self.brushes.remove(usize::from(t));
                        (self.clip_pick, self.clip_merge) = (None, None);
                    }
                    _ => {}
                }
                if let Some(take) = &mut self.take {
                    take.track = follow_track(take.track, &applied);
                    // Latched as it is applied: changed back before the next
                    // tick, the song still played changed.
                    if let Some(s) = &mut take.song {
                        s.changed |= s.differs(&self.project);
                    }
                }
                if let Some(r) = &mut self.reworking {
                    r.track = follow_track(r.track, &applied);
                    match applied {
                        Edit::InsertSongEntry { index, .. } if r.clip.entry >= index => {
                            r.clip.entry = r.clip.entry.saturating_add(1);
                        }
                        // Gone with its entry: no place of the song.
                        Edit::RemoveSongEntry(index) if r.clip.entry == index => r.clip.entry = u16::MAX,
                        Edit::RemoveSongEntry(index) if r.clip.entry > index => r.clip.entry -= 1,
                        _ => {}
                    }
                }
                if let Some(r) = &mut self.note_rec {
                    r.take.edited(&applied);
                }
                self.live.retain_mut(|l| match project::follow_place(l.place, &applied) {
                    Some(p) => {
                        l.place = p;
                        true
                    }
                    None => false,
                });
                self.close_stray_windows();
                self.carried.retain_mut(|c| match project::follow_place(c.0, &applied) {
                    Some(p) => {
                        c.0 = p;
                        true
                    }
                    None => false,
                });
                // The plugin page follows its plugin, and goes back to the
                // inserts when it goes.
                if self.page == Page::Plugin {
                    let (chain, slot) = self.plugin_page;
                    match project::follow_place(PluginPlace::Slot(chain, slot), &applied) {
                        Some(PluginPlace::Slot(chain, slot)) => self.plugin_page = (chain, slot),
                        _ => self.page = Page::Inserts,
                    }
                }
                if let Some(created) = &mut self.created {
                    created.retain_mut(|(place, _)| match project::follow_place(*place, &applied) {
                        Some(p) => {
                            *place = p;
                            true
                        }
                        None => false,
                    });
                }
                if let Some(l) = &mut self.link {
                    l.send(engine_command(applied, self.sample_rate));
                }
                self.attach_edit(applied);
                Some(applied)
            }
            Err(err) => {
                self.set_status(format!("Cannot do that: {err}"));
                None
            }
        }
    }

    fn meta(&self) -> Meta {
        Meta { values: self.carried.clone(), ..Meta::of(&self.project) }
    }

    /// Saves every playing plugin's state into the project, for a save,
    /// an export, a new engine or an edit that may remove it. A plugin
    /// that cannot save keeps the state it had.
    ///
    /// Returns what could not be saved, a line for each plugin.
    fn sync_states(&mut self) -> Vec<String> {
        let (mut failed, mut replaced) = (Vec::new(), false);
        for Live { place, handle, saves, .. } in &self.live {
            if !saves || !handle.is_alive() {
                continue;
            }
            match handle.save_state() {
                // The same bytes keep their storage, which the history may
                // share.
                Ok(state) if state.as_deref() == self.project.plugin_state(*place).map(|s| &s[..]) => {}
                Ok(state) => {
                    self.project.set_plugin_state(*place, state.map(Into::into));
                    replaced = true;
                }
                Err(e) => {
                    let name = self.plugins.plugin_of(handle.token()).map(|r| self.plugins.name(r));
                    failed.push(format!("{} {e}", name.unwrap_or_else(|| "A plugin".into())));
                }
            }
        }
        // The states replaced may now be the history's alone.
        if replaced {
            self.trim_states();
        }
        failed
    }

    /// [`App::sync_states`] for a save or autosave, noting in
    /// [`App::unsettled`] whether a plugin had yet to get a value sent to
    /// it.
    fn sync_for_save(&mut self) -> Vec<String> {
        // Taken first: a value delivered while the state is saved may or
        // may not be in it.
        let unsent = self.has_unsent();
        let failed = self.sync_states();
        self.unsettled = unsent;
        failed
    }

    /// Whether a plugin has yet to get a value sent to it.
    fn has_unsent(&self) -> bool {
        !self.carried.is_empty()
            || self.live.iter().any(|l| l.saves && l.handle.is_alive() && l.handle.delivered() < l.sent)
    }

    /// Whether `edits`, in turn, remove a plugin playing in the engine.
    fn removes_live(&self, edits: &[Edit]) -> bool {
        let mut places: Vec<PluginPlace> = self.live.iter().map(|l| l.place).collect();
        edits.iter().any(|e| {
            places.iter_mut().any(|p| match project::follow_place(*p, e) {
                Some(q) => {
                    *p = q;
                    false
                }
                None => true,
            })
        })
    }

    /// [`App::sync_states`] if `edits` remove a playing plugin, so its
    /// state goes into the history.
    fn sync_states_before(&mut self, edits: &[Edit]) {
        if self.removes_live(edits) {
            self.sync_states();
        }
    }

    /// Applies the edits of an undo or redo step, `edits`, and brings back
    /// what `meta` kept; a plugin place they made gets an instance
    /// starting from the state it had. `now` is the step's other side,
    /// given the states of the plugins it may remove.
    fn apply_history(&mut self, edits: &[Edit], meta: &Meta, now: &mut Meta) {
        if self.removes_live(edits) {
            self.sync_states();
            now.states = self.meta().states;
        }
        now.values.clone_from(&self.carried);
        self.created = Some(Vec::new());
        for &e in edits {
            self.apply_raw(e);
        }
        // The engine moves off a live track removed last, though the one
        // that comes back in its place is still selected here.
        if edits.iter().any(|e| matches!(e, Edit::RemoveTrack(_))) {
            self.live_track_sent = None;
        }
        self.restore_meta(meta);
        for (place, plugin) in self.created.take().unwrap_or_default() {
            self.carried.extend(meta.values.iter().filter(|v| v.0 == place && v.1 == plugin));
            let state = meta.states.iter().find(|(p, _)| *p == place).map(|(_, s)| Arc::clone(s));
            self.project.set_plugin_state(place, state);
            self.attach_place(place, plugin);
        }
    }

    fn restore_meta(&mut self, meta: &Meta) {
        // The history's edits have just brought the song back to the length
        // these markers were taken at; the check guards the file's validity
        // should that ever not hold.
        if meta.markers.iter().all(|m| usize::from(m.entry) < self.project.song.len()) {
            self.project.markers.clone_from(&meta.markers);
        }
        if meta.controls.iter().all(|c| self.project.check_control(c).is_ok()) {
            self.project.controls.clone_from(&meta.controls);
        }
        self.project.scale = meta.scale;
        if meta.groups.len() == self.project.groups.len() {
            for (g, name) in self.project.groups.iter_mut().zip(&meta.groups) {
                g.name.clone_from(name);
            }
        }
        if meta.tracks.len() != self.project.tracks.len() {
            return;
        }
        for (i, m) in meta.tracks.iter().enumerate() {
            self.project.tracks[i].name.clone_from(&m.name);
            let t = &mut self.project.tracks[i];
            if t.sample != m.sample || t.zones != m.zones {
                t.sample.clone_from(&m.sample);
                t.zones = Arc::clone(&m.zones);
                self.send_sample(i);
            }
            let t = &mut self.project.tracks[i];
            t.takes = Arc::clone(&m.takes);
            if t.clips != m.clips {
                t.clips = Arc::clone(&m.clips);
                self.send_clips(i);
            }
        }
    }

    /// Sends audio track `i` its clips, with what the bank holds of their
    /// files.
    fn send_clips(&mut self, i: usize) {
        let t = &self.project.tracks[i];
        if t.kind == InstrumentKind::Audio {
            let clips = t.clip_list(&self.clip_bank);
            self.send(Command::SetClips { track: i as u8, clips });
        }
    }

    /// Each track's clips as the engine plays them, for a new engine.
    pub fn track_clips(&self) -> Vec<Option<Box<ClipList>>> {
        self.project.clip_lists(&self.clip_bank)
    }

    /// Adds already-loaded clip audio (as from [`Project::load_clips`]),
    /// the long files streamed by `streamer`, which then streams for it.
    pub fn with_clips(mut self, clips: ClipBank, streamer: Arc<Streamer>) -> Self {
        self.clip_bank.extend(clips);
        self.streamer = streamer;
        self
    }

    /// What streams its long clip files.
    pub fn streamer(&self) -> &Streamer {
        &self.streamer
    }

    /// Sends what track `i` plays of the bank's samples to the engine.
    fn send_sample(&mut self, i: usize) {
        let map = self.project.tracks[i].sample_map(&self.bank);
        self.send(Command::SetSamples { track: i as u8, map });
    }

    /// What each track plays of the bank's samples, for the engine and for
    /// export.
    pub fn track_samples(&self) -> Vec<Option<Arc<SampleMap>>> {
        self.project.sample_maps(&self.bank)
    }

    /// Adds already-loaded samples (as from [`Project::load_samples`]) to
    /// the bank.
    pub fn with_bank(mut self, bank: Bank) -> Self {
        self.bank.extend(bank);
        self
    }

    /// Loads a WAV file into sampler track `track`, or as the wavetable of
    /// synth track `track`, as one undo step.
    fn load_sample(&mut self, track: usize, text: &str) -> Result<(), String> {
        let synth = self.project.tracks[track].kind == InstrumentKind::Synth;
        let noun = if synth { "wavetable" } else { "sample" };
        let path = self.typed_path(text);
        let key = path.to_string_lossy().into_owned();
        if let Some(why) = sample_mod::unstorable(&key) {
            return Err(why.into());
        }
        // The project's other samples count against its budget, each once:
        // the other tracks', and this one's zones.
        let mut others: Vec<&str> = (0..self.track_count())
            .flat_map(|i| {
                let t = &self.project.tracks[i];
                let sample = t.sample.as_deref().filter(|_| i != track);
                sample.into_iter().chain(t.zones.iter().map(|z| z.path.as_str()))
            })
            .filter(|&k| k != key)
            .collect();
        others.sort_unstable();
        others.dedup();
        let used: usize =
            others.iter().filter_map(|k| self.bank.get(*k)).map(|s| s.frames()).sum::<usize>() + self.clips_used();
        let left = sample_mod::PROJECT_FRAMES.saturating_sub(used).min(sample_mod::MAX_FRAMES);
        let loaded = Arc::new(sample_mod::load_within(&path, left).map_err(|e| format!("Cannot load {noun}: {e}"))?);
        let secs = loaded.frames() as f64 / f64::from(loaded.sample_rate);
        let mono = if loaded.source_channels > 1 { ", mixed to mono" } else { "" };
        let name = path.file_name().map_or(key.clone(), |n| n.to_string_lossy().into_owned());
        if synth {
            return self.load_table(track, key, loaded, &name, mono);
        }
        // A zoned track goes on playing its zones: say so, as after an SFZ
        // or the slicer the file is a layer over all of them.
        let zones = match self.project.tracks[track].zones.len() {
            0 => String::new(),
            1 => " · played over the whole keyboard, with the track's zone".to_string(),
            n => format!(" · played over the whole keyboard, with the track's {n} zones"),
        };
        self.set_status(format!("Loaded {name}: {secs:.2} s at {} Hz{mono}{zones}", loaded.sample_rate));
        self.bank.insert(key.clone(), loaded);
        let meta_before = self.meta();
        self.project.tracks[track].sample = Some(key.clone());
        self.send_sample(track);
        // The file as loaded now is what every track using it plays, as an
        // export and the saved project would have it: loaded again, or
        // loaded at last where it was missing.
        let others: Vec<usize> = (0..self.track_count())
            .filter(|&i| i != track && self.project.tracks[i].sample_paths().any(|p| p == key))
            .collect();
        for &i in &others {
            self.send_sample(i);
        }
        self.touch();
        self.redo.clear();
        let meta_after = self.meta();
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before,
            meta_after,
            what: "load sample",
            key: None,
            at: Instant::now(),
            param: None,
        });
        Ok(())
    }

    /// Imports an SFZ instrument into sampler track `track`, as one undo
    /// step: its regions become the track's zones, in place of its sample
    /// and zones, and its first zone's envelope sets the track's. A file
    /// already loaded is used as it is; a region whose file does not load
    /// is left out and named.
    fn import_sfz(&mut self, track: usize, text: &str) -> Result<(), String> {
        let path = self.typed_path(text);
        let name = path.file_name().map_or_else(|| text.to_string(), |n| n.to_string_lossy().into_owned());
        if let Some(lane) = self.trim_lane(track) {
            return Err(format!("Cannot import {name}: the {lane} lane would trim every zone; clear its points first"));
        }
        let inst = crate::sfz::read_file(&path).map_err(|e| format!("Cannot import {name}: {e}"))?;
        let dir = path.parent().unwrap_or(Path::new(""));
        // The other tracks' files count against the budget, each once.
        let mut others: Vec<&str> = (0..self.track_count())
            .filter(|&i| i != track)
            .flat_map(|i| self.project.tracks[i].sample_paths())
            .collect();
        others.sort_unstable();
        others.dedup();
        let mut used: usize =
            others.iter().filter_map(|k| self.bank.get(*k)).map(|s| s.frames()).sum::<usize>() + self.clips_used();
        let mut failed = std::collections::BTreeMap::<String, String>::new();
        let mut skipped = std::collections::BTreeMap::<&str, usize>::new();
        // First what each file holds, from what is loaded or the file's
        // header, so a file none of whose regions play costs nothing.
        let mut infos = HashMap::<String, crate::sfz::FileInfo>::new();
        let mut playable = Vec::new();
        for r in &inst.regions {
            let key = sample_mod::absolute(&dir.join(&r.path).to_string_lossy()).to_string_lossy().into_owned();
            if failed.contains_key(&key) {
                continue;
            }
            if !infos.contains_key(&key) {
                let info = match (self.bank.get(&key), sample_mod::unstorable(&key)) {
                    (Some(s), _) => Ok(crate::sfz::FileInfo::from(&**s)),
                    (None, Some(why)) => Err(why.to_string()),
                    (None, None) => crate::sfz::FileInfo::read(Path::new(&key)),
                };
                match info {
                    Ok(info) => infos.insert(key.clone(), info),
                    Err(e) => {
                        failed.insert(key, e);
                        continue;
                    }
                };
            }
            match r.resolve(&infos[&key]) {
                Ok(_) => playable.push((r, key)),
                Err(why) => *skipped.entry(why).or_default() += 1,
            }
        }
        let mut loaded = HashMap::<String, Arc<Sample>>::new();
        let mut read_now = Vec::new();
        let (mut zones, mut envelope) = (Vec::new(), None);
        for (r, key) in playable {
            if failed.contains_key(&key) {
                continue;
            }
            let sample = if let Some(s) = loaded.get(&key) {
                Arc::clone(s)
            } else {
                let left = sample_mod::PROJECT_FRAMES.saturating_sub(used).min(sample_mod::MAX_FRAMES);
                // Only what the other tracks have loaded is in `used`.
                let counted = others.binary_search(&key.as_str()).is_ok() && self.bank.contains_key(&key);
                let read = match self.bank.get(&key) {
                    Some(s) if counted || s.frames() <= left => Ok(Arc::clone(s)),
                    Some(s) => Err(format!("{} frames, more than the {left} left of the project's", s.frames())),
                    None => sample_mod::load_within(Path::new(&key), left)
                        .map(Arc::new)
                        .map_err(|e| e.strip_prefix(&format!("{key}: ")).map_or(e.clone(), str::to_string)),
                };
                match read {
                    Ok(s) => {
                        if !counted {
                            used += s.frames();
                        }
                        if !self.bank.contains_key(&key) {
                            read_now.push(key.clone());
                        }
                        loaded.insert(key.clone(), Arc::clone(&s));
                        s
                    }
                    Err(e) => {
                        failed.insert(key, e);
                        continue;
                    }
                }
            };
            // Against what was read, in case the file changed since its
            // header was.
            match r.resolve(&crate::sfz::FileInfo::from(&*sample)) {
                Ok(place) => {
                    envelope.get_or_insert(r.envelope);
                    zones.push(ZoneData { place, path: key });
                }
                Err(why) => *skipped.entry(why).or_default() += 1,
            }
        }
        let Some(envelope) = envelope else {
            let first = match (failed.iter().next(), skipped.iter().next()) {
                (Some((k, e)), _) => format!(" ({k}: {e})"),
                (None, Some((why, n))) => format!(" ({n} {}: {why})", if *n == 1 { "region" } else { "regions" }),
                (None, None) => String::new(),
            };
            return Err(format!("Cannot import {name}: no region's file loads and plays{first}"));
        };
        let files = loaded.len();
        self.bank.extend(loaded);
        let count = zones.len();
        let set = [
            ("attack", envelope.attack),
            ("decay", envelope.decay),
            ("sustain", envelope.sustain),
            ("release", envelope.release),
            // The regions' own offsets and ends say where they play.
            ("start", 0.0),
            ("end", 1.0),
        ];
        self.replace_zones(track, zones, &set, "import SFZ");
        // Other tracks that play a file only now loaded (it was missing).
        for i in (0..self.track_count()).filter(|&i| i != track) {
            if self.project.tracks[i].sample_paths().any(|p| read_now.iter().any(|k| k == p)) {
                self.send_sample(i);
            }
        }
        let mut notes = Vec::new();
        if let Some((k, e)) = failed.iter().next() {
            let n = failed.len();
            notes.push(format!("{n} {} not loaded: {k}: {e}", if n == 1 { "file" } else { "files" }));
        }
        for (why, n) in skipped {
            notes.push(format!("{n} {} skipped: {why}", if n == 1 { "region" } else { "regions" }));
        }
        notes.extend(inst.notes);
        let zones = if count == 1 { "1 zone".to_string() } else { format!("{count} zones") };
        let from = if files == 1 { "1 file".to_string() } else { format!("{files} files") };
        let mut msg = format!("Imported {name}: {zones} from {from}");
        for n in &notes {
            msg.push_str(" · ");
            msg.push_str(n);
        }
        if !notes.is_empty() {
            msg.push_str(&format!(" · tinvo sfz {} lists it all", path.display()));
        }
        self.set_status(msg);
        Ok(())
    }

    /// Makes `loaded`, the file at `key`, synth track `track`'s wavetable,
    /// and the table it plays, as one undo step. With neither oscillator on
    /// a table, the first one goes on it.
    fn load_table(
        &mut self,
        track: usize,
        key: String,
        loaded: Arc<Sample>,
        name: &str,
        mono: &str,
    ) -> Result<(), String> {
        let len = loaded.frames();
        if len < 2 {
            return Err(format!("Cannot load wavetable: {name} is too short to hold a cycle"));
        }
        let frames = Wavetable::frames_from(len);
        // Built now, before anything reaches the engine: the table and the
        // parameters that play it then arrive in the same callback.
        loaded.wavetable();
        let specs = InstrumentKind::Synth.params();
        let id = |id: &str| specs.iter().position(|s| s.id == id).expect("a synth parameter");
        let (wave1, wave2, table) = (id("osc1_wave"), id("osc2_wave"), id("wavetable"));
        let on_table = |i: usize| specs[i].format(self.project.tracks[track].params[i]) == "table";
        let mut set = vec![(table, specs[table].max)];
        let first = !on_table(wave1) && !on_table(wave2);
        if first {
            let max = specs[wave1].max as usize;
            let at = (0..=max).find(|&w| specs[wave1].format(w as f32) == "table").expect("a table wave");
            set.push((wave1, at as f32));
        }
        let what = match len / wavetable::CYCLE {
            0 => format!("one cycle of {len} samples"),
            n if n > frames => format!("{frames} of its {n} frames of {} samples", wavetable::CYCLE),
            _ => format!("{frames} frames of {} samples", wavetable::CYCLE),
        };
        let osc = if first { " · osc 1 plays it" } else { "" };
        // A lane on what was just set goes on deciding what plays.
        let t = &self.project.tracks[track];
        let laned: Vec<&str> = set
            .iter()
            .filter(|&&(i, _)| {
                let target = Some(LaneTarget::Track(2 + i as u8));
                t.lanes.iter().any(|l| l.target == target && l.points.iter().flatten().any(Option::is_some))
            })
            .map(|&(i, _)| specs[i].label)
            .collect();
        let lanes = match laned.as_slice() {
            [] => String::new(),
            names => format!(" · its {} lane decides what plays", names.join(" and ")),
        };
        self.set_status(format!("Loaded {name} as a wavetable: {what}{mono}{osc}{lanes}"));
        self.bank.insert(key.clone(), loaded);
        let meta_before = self.meta();
        self.project.tracks[track].sample = Some(key.clone());
        self.send_sample(track);
        let (undo, redo) = self.set_params_undoable(track, &set);
        let others: Vec<usize> = (0..self.track_count())
            .filter(|&i| i != track && self.project.tracks[i].sample_paths().any(|p| p == key))
            .collect();
        for &i in &others {
            self.send_sample(i);
        }
        self.touch();
        self.redo.clear();
        let meta_after = self.meta();
        self.push_change(Change {
            undo,
            redo,
            meta_before,
            meta_after,
            what: "load wavetable",
            key: None,
            at: Instant::now(),
            param: None,
        });
        Ok(())
    }

    /// Sets parameters `set` (by index) of track `track`'s instrument and
    /// returns the edits that undo them and those that redo them.
    fn set_params_undoable(&mut self, track: usize, set: &[(usize, f32)]) -> (Vec<Edit>, Vec<Edit>) {
        let specs = self.project.tracks[track].kind.params();
        let (mut inverses, mut redo) = (Vec::new(), Vec::new());
        for &(index, value) in set {
            let Some(spec) = specs.get(index) else { continue };
            let e = Edit::SetParam { track: track as u8, index: index as u8, value: spec.clamp(value) };
            let Ok(inverse) = self.project.inverse(&e) else { continue };
            if let Some(applied) = self.apply_raw(e) {
                inverses.push(inverse);
                redo.push(applied);
            }
        }
        (inverses.into_iter().rev().flatten().collect(), redo)
    }

    /// Puts `zones` in place of sampler track `track`'s sample and zones,
    /// and sets its parameters `set` (by id), as one undo step.
    fn replace_zones(&mut self, track: usize, zones: Vec<ZoneData>, set: &[(&str, f32)], what: &'static str) {
        let meta_before = self.meta();
        // The parameters reach the engine first, so no note plays the new
        // zones with the old ones.
        let specs = InstrumentKind::Sampler.params();
        let set: Vec<(usize, f32)> =
            set.iter().filter_map(|&(id, v)| Some((specs.iter().position(|s| s.id == id)?, v))).collect();
        let (undo, redo) = self.set_params_undoable(track, &set);
        let t = &mut self.project.tracks[track];
        t.sample = None;
        t.zones = zones.into();
        self.send_sample(track);
        self.touch();
        self.redo.clear();
        let meta_after = self.meta();
        self.push_change(Change {
            undo,
            redo,
            meta_before,
            meta_after,
            what,
            key: None,
            at: Instant::now(),
            param: None,
        });
    }

    /// Cuts sampler track `track`'s sample as `text` asks
    /// ([`crate::slice::How::parse`]), as one undo step: the slices become
    /// the track's zones, a key each up from [`crate::slice::FIRST_KEY`], in
    /// place of its sample. Of a sample, the part from the track's start to
    /// its end point is cut, and the points then take in each whole slice;
    /// zones all of one file, as slicing leaves them, are cut again from
    /// the whole file.
    fn slice_sample(&mut self, track: usize, text: &str) -> Result<(), String> {
        let how = crate::slice::How::parse(text).map_err(|e| format!("Cannot slice: {e}"))?;
        let t = &self.project.tracks[track];
        let (path, part) = match (&t.sample, t.zones.first()) {
            (Some(p), _) => (p.clone(), true),
            (None, Some(z)) if t.zones.iter().all(|o| o.path == z.path) => (z.path.clone(), false),
            (None, Some(_)) => {
                return Err("Cannot slice: the zones play more than one file; load the one to slice".into());
            }
            (None, None) => return Err(format!("Cannot slice: no sample; {} loads one", self.k(Action::LoadSample))),
        };
        let Some(sample) = self.bank.get(&path).cloned() else {
            return Err(format!("Cannot slice: {path} is missing"));
        };
        let frames = sample.frames();
        let specs = InstrumentKind::Sampler.params();
        let index = |id: &str| specs.iter().position(|s| s.id == id).unwrap_or(0);
        if let Some(name) = self.trim_lane(track) {
            return Err(format!("Cannot slice: the {name} lane would trim every slice; clear its points first"));
        }
        // To the frame as the sampler plays them.
        let (from, to) = if part {
            let at = |id: &str| ((f64::from(t.params[index(id)]) * frames as f64).floor() as usize).min(frames);
            (at("start"), at("end"))
        } else {
            (0, frames)
        };
        let starts = crate::slice::starts(sample.audio(), sample.sample_rate, from, to, how)
            .map_err(|e| format!("Cannot slice: {e}"))?;
        let zones: Vec<ZoneData> = crate::slice::placements(&starts, to)
            .into_iter()
            .map(|place| ZoneData { place, path: path.clone() })
            .collect();
        let n = zones.len();
        let name = Path::new(&path).file_name().map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
        self.slice_text = how.text();
        // The same cut again changes nothing, and keeps the voices playing.
        let whole = t.params[index("start")] == 0.0 && t.params[index("end")] == 1.0;
        if t.sample.is_none() && whole && *t.zones == *zones {
            self.set_status(format!("{name} is already cut so: {n} slices"));
            return Ok(());
        }
        self.replace_zones(track, zones, &[("start", 0.0), ("end", 1.0)], "slice");
        let first = crate::slice::FIRST_KEY;
        let keys = format!("{} to {}", note_name(first), note_name(first + n as u8 - 1));
        self.set_status(match how {
            crate::slice::How::Parts(_) => format!("Sliced {name} into {n} equal parts on keys {keys}"),
            crate::slice::How::Transients(s) if n == 1 => {
                let more = if s < 80 { "try t 80, or equal parts" } else { "try equal parts" };
                format!("No transient in {name}: 1 slice on {}; {more}", note_name(first))
            }
            crate::slice::How::Transients(_) => format!("Sliced {name} at {} transients: keys {keys}", n - 1),
        });
        Ok(())
    }

    /// The name of sampler track `track`'s Start or End lane if it has a
    /// point, which would go on moving that point into every zone.
    fn trim_lane(&self, track: usize) -> Option<&'static str> {
        let specs = InstrumentKind::Sampler.params();
        let t = &self.project.tracks[track];
        [("start", "Start"), ("end", "End")].into_iter().find_map(|(id, name)| {
            let index = specs.iter().position(|s| s.id == id)?;
            let target = Some(LaneTarget::Track(2 + index as u8));
            let moves = t.lanes.iter().any(|l| l.target == target && l.points.iter().flatten().any(Option::is_some));
            moves.then_some(name)
        })
    }

    pub fn undo(&mut self) {
        let Some(c) = self.undo.pop_back() else {
            self.set_status("Nothing to undo");
            return;
        };
        if !self.samples_fit(&c.meta_before, sample_mod::PROJECT_FRAMES) {
            self.set_status(TOO_MUCH_SAMPLE);
            self.undo.push_back(c);
            return;
        }
        let mut c = c;
        self.apply_history(&c.undo.clone(), &c.meta_before.clone(), &mut c.meta_after);
        let failed = self.reload_missing();
        if let Some(p) = c.param {
            self.send_plugin_param(p.place, p.plugin, p.id, p.before);
        }
        self.after_history_move(&c, true);
        self.say_unloaded("Undid", c.what, &failed);
        self.redo.push(c);
        // What the step walked away from may be more than the budgets keep.
        self.trim_states();
        self.prune_bank();
    }

    pub fn redo(&mut self) {
        let Some(c) = self.redo.pop() else {
            self.set_status("Nothing to redo");
            return;
        };
        if !self.samples_fit(&c.meta_after, sample_mod::PROJECT_FRAMES) {
            self.set_status(TOO_MUCH_SAMPLE);
            self.redo.push(c);
            return;
        }
        let mut c = c;
        self.apply_history(&c.redo.clone(), &c.meta_after.clone(), &mut c.meta_before);
        let failed = self.reload_missing();
        // With edits, those (a lane's base) give the value again.
        if let Some(p) = c.param.filter(|_| c.redo.is_empty()) {
            self.send_plugin_param(p.place, p.plugin, p.id, p.after);
        }
        self.after_history_move(&c, false);
        self.say_unloaded("Redid", c.what, &failed);
        // Not via push_change: the remaining redo stack stays valid.
        self.undo.push_back(c);
        self.trim_states();
        self.prune_bank();
    }

    /// Whether the samples the tracks of `meta` play, as loaded now, hold
    /// at most `budget` frames together, each file once. The history keeps
    /// paths, and a file loaded again since may have grown.
    fn samples_fit(&self, meta: &Meta, budget: usize) -> bool {
        let mut keys: Vec<&str> = meta.tracks.iter().flat_map(TrackMeta::sample_paths).collect();
        keys.sort_unstable();
        keys.dedup();
        let samples: usize = keys.iter().filter_map(|k| self.bank.get(*k)).map(|s| s.frames()).sum();
        samples + crate::clip::cost(meta.tracks.iter().flat_map(|t| t.clips.iter()), &self.clip_bank) <= budget
    }

    fn after_history_move(&mut self, c: &Change, undone: bool) {
        self.touch();
        self.sealed = true;
        // The clip picked may be gone, or another may start where it did.
        self.clip_pick = None;
        // Move the cursor to where the change happened.
        match c.redo.first() {
            Some(Edit::SetStep { track, pattern, step, .. }) => {
                self.track = usize::from(*track);
                self.pattern = usize::from(*pattern);
                self.step = usize::from(*step);
            }
            Some(
                Edit::SetPatternLength { pattern, .. }
                | Edit::SetPatternDivision { pattern, .. }
                | Edit::SetPatternMeter { pattern, .. },
            ) => {
                self.pattern = usize::from(*pattern);
            }
            Some(Edit::SetPoint { track, lane, pattern, step, .. }) => {
                (self.track, self.lane) = (usize::from(*track), usize::from(*lane));
                (self.pattern, self.step) = (usize::from(*pattern), usize::from(*step));
            }
            Some(Edit::SetLane { track, lane, .. }) => {
                (self.track, self.lane) = (usize::from(*track), usize::from(*lane));
            }
            Some(
                Edit::InsertSongEntry { index, .. } | Edit::RemoveSongEntry(index) | Edit::SetSongEntry { index, .. },
            ) => self.song_cursor = usize::from(*index),
            Some(
                Edit::SetParam { track, .. }
                | Edit::SetGain { track, .. }
                | Edit::SetPan { track, .. }
                | Edit::SetMute { track, .. }
                | Edit::SetSolo { track, .. }
                | Edit::SetChannel { track, .. }
                | Edit::SetMidiOut { track, .. },
            ) => self.track = usize::from(*track),
            // A change to a track's clips (or its other files): to that track.
            None => {
                let (before, after) = (&c.meta_before.tracks, &c.meta_after.tracks);
                let changed = (0..before.len().min(after.len())).find(|&i| before[i].clips != after[i].clips);
                if let Some(i) = changed.filter(|&i| i < self.track_count()) {
                    self.track = i;
                    // To the first clip the step brought back or changed, or
                    // else where one was that it took away.
                    let (was, now) = if undone { (after, before) } else { (before, after) };
                    let new = now[i].clips.iter().find(|c| !was[i].clips.contains(c));
                    let gone = || was[i].clips.iter().find(|c| !now[i].clips.contains(c));
                    if let Some(at) = new.or_else(gone).map(ClipData::at) {
                        self.clip_cursor = at;
                    }
                }
            }
            _ => {}
        }
        self.set_status(format!("{} {}", if undone { "Undid" } else { "Redid" }, c.what));
    }

    fn send(&mut self, cmd: Command) {
        if let Some(l) = &mut self.link {
            l.send(cmd);
        }
    }

    fn audition(&mut self, step: Step) {
        if self.track < self.project.tracks.len() {
            let frames = (self.sample_rate as f32 * AUDITION_SECONDS) as u32;
            self.send(Command::Audition { track: self.track as u8, step, frames });
        }
    }

    /// Whether the piano roll is showing (it only applies to melodic tracks).
    pub fn roll_active(&self) -> bool {
        self.roll
            && self.project.tracks.get(self.track).is_some_and(|t| !t.kind.is_drum() && t.kind != InstrumentKind::Audio)
    }

    /// Starts or stops playback: the song from the song cursor in the song
    /// view, or from the clip cursor's entry in the clip view, otherwise
    /// the pattern being edited.
    pub fn toggle_play(&mut self) {
        if self.link.is_none() {
            let status = format!("No audio output. Use '{}' to export a WAV instead.", self.k(Action::Export));
            self.set_status(status);
            return;
        }
        // A take waiting for its input, or sent but not heard from yet: the
        // song is (or is about to be) the take's, so this stops it.
        if self
            .take
            .as_ref()
            .and_then(|t| t.song.as_ref())
            .is_some_and(|s| s.end.is_none() && (!s.sent || !self.playing))
        {
            self.stop_song_take();
            if !self.playing {
                return;
            }
        }
        let cmd = if self.playing {
            self.stop_note_recording();
            Command::Stop
        } else if self.clip_view && !self.project.song.is_empty() {
            Command::PlaySong { entry: self.clip_cursor(&self.clip_timeline()).0 as u16 }
        } else if self.song_view && !self.project.song.is_empty() {
            Command::PlaySong { entry: self.song_cursor as u16 }
        } else {
            self.send(Command::Cue(self.pattern as u8));
            Command::Play
        };
        self.playing = !self.playing;
        self.send(cmd);
    }

    /// The step track `t` is playing, if it is playing the pattern being
    /// edited (in the song a track may play its own pattern, or rest).
    fn play_step(&self, t: usize) -> Option<usize> {
        let pos = self.play_pos?;
        let part = pos.entry.map_or(Part::Follow, |e| self.project.part(t, usize::from(e)));
        // A track's own pattern may step apart from the entry's grid (other
        // steps, swung later), so the step it played is its own.
        let own = matches!(part, Part::Pattern(_)).then(|| self.track_play.get(t).copied().flatten()).flatten();
        let (pattern, step) =
            own.or_else(|| part_position(part, pos, &self.project.pattern_lens, &self.project.divisions))?;
        (usize::from(pattern) == self.pattern).then_some(usize::from(step))
    }

    /// The pattern track `t` plays in song entry `e`, or `None` where it
    /// rests.
    fn entry_pattern(&self, t: usize, e: usize) -> Option<u8> {
        match self.project.part(t, e) {
            Part::Follow => self.project.song.get(e).copied(),
            Part::Pattern(q) => Some(q),
            Part::Rest => None,
        }
    }

    /// The track the song view's cursor is on, if any.
    /// A row past the last track (one was deleted) is the last track's, for
    /// the keys as on screen.
    fn song_track(&self) -> Option<usize> {
        self.song_row.min(self.track_count()).checked_sub(1)
    }

    /// The bar and beat that step `i` of the edited pattern starts, if it
    /// starts one.
    fn beat_at(&self, i: usize) -> Option<(u32, u32)> {
        let pulse = i as u32 * self.project.divisions[self.pattern].pulses();
        self.project.meters[self.pattern].beat_at(pulse)
    }

    /// The bar and beat starting at each of steps `first..last`, with the
    /// column each is drawn at.
    fn beats(&self, first: usize, last: usize) -> Vec<(u16, u32, u32)> {
        (first..last)
            .enumerate()
            .filter_map(|(col, i)| self.beat_at(i).map(|(bar, beat)| (LEFT + col as u16 * CELL, bar, beat)))
            .collect()
    }

    fn pattern_len(&self) -> usize {
        usize::from(self.project.pattern_lens[self.pattern])
    }

    /// Selects the pattern to edit. It is also cued, so it plays next.
    fn select_pattern(&mut self, p: usize) {
        self.pattern = p % MAX_PATTERNS;
        self.send(Command::Cue(self.pattern as u8));
        let next = if self.playing && self.play_pos.is_some_and(|p| p.entry.is_none()) { ", plays next" } else { "" };
        self.set_status(format!("Pattern {} ({} steps){next}", pattern_name(self.pattern as u8), self.pattern_len()));
    }

    fn copy_pattern(&mut self) {
        let p = self.pattern;
        let tracks =
            self.project.tracks.iter().map(|t| (t.steps[p], std::array::from_fn(|k| t.lanes[k].points[p]))).collect();
        let (len, division, meter) = (self.project.pattern_lens[p], self.project.divisions[p], self.project.meters[p]);
        self.clipboard = Some(Clip { len, division, meter, tracks });
        self.set_status(format!("Copied pattern {}", pattern_name(p as u8)));
    }

    /// Replaces the edited pattern (steps and automation points) with the
    /// copied one, or clears it, as one undo step. Tracks and lanes are
    /// matched by position; points go only to lanes that have a parameter.
    fn replace_pattern(&mut self, with: Option<Clip>, what: &'static str) {
        let (p, pattern) = (self.pattern, self.pattern as u8);
        let (len, division, meter) = (self.project.pattern_lens[p], self.project.divisions[p], self.project.meters[p]);
        let clip = with.unwrap_or(Clip { len, division, meter, tracks: Vec::new() });
        let empty = ([None; MAX_STEPS], [[None; MAX_STEPS]; MAX_LANES]);
        let mut edits = vec![
            Edit::SetPatternLength { pattern, len: clip.len },
            Edit::SetPatternDivision { pattern, division: clip.division },
            Edit::SetPatternMeter { pattern, meter: clip.meter },
        ];
        for (t, track) in self.project.tracks.iter().enumerate() {
            let (steps, lanes) = clip.tracks.get(t).unwrap_or(&empty);
            for (i, &value) in steps.iter().enumerate() {
                if track.steps[p][i] != value {
                    edits.push(Edit::SetStep { track: t as u8, pattern, step: i as u8, value });
                }
            }
            for (k, l) in track.lanes.iter().enumerate().filter(|(_, l)| l.target.is_some()) {
                for (i, &value) in lanes[k].iter().enumerate() {
                    if l.points[p][i] != value {
                        let (track, lane, step) = (t as u8, k as u8, i as u8);
                        edits.push(Edit::SetPoint { track, lane, pattern, step, value });
                    }
                }
            }
        }
        self.edit_group(edits, what);
        self.set_status(format!(
            "{} pattern {}",
            if what == "paste" { "Pasted into" } else { "Cleared" },
            pattern_name(pattern)
        ));
    }

    /// Marks the project changed since it was last saved.
    fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
    }

    /// Says when a streamed clip dropped out or its file failed to read.
    fn tick_streams(&mut self) {
        let s = self.streamer.stats();
        let now = (s.dropouts(), s.errors());
        if now == self.stream_seen {
            return;
        }
        if now.1 != self.stream_seen.1 {
            if let Some(why) = s.last_error() {
                self.set_status(format!("Cannot read a streamed clip: {why}"));
            }
        } else {
            self.set_status(format!("A streamed clip dropped out: the disk read too slowly ({} so far)", now.0));
        }
        self.stream_seen = now;
    }

    /// Writes the autosave when unsaved edits are due.
    fn tick_autosave(&mut self, now: Instant) {
        if self.dirty && self.autosave.due(self.revision, now) {
            self.write_autosave(now);
        }
    }

    fn write_autosave(&mut self, now: Instant) {
        self.sync_for_save();
        match self.autosave.write(&self.project, self.revision, now) {
            Ok(()) => self.autosave_failed = false,
            Err(e) if !self.autosave_failed => {
                self.autosave_failed = true;
                let path = self.autosave.path().map_or(String::new(), |p| p.display().to_string());
                self.set_status(format!("Autosave failed: {path}: {e}"));
            }
            Err(_) => {}
        }
    }

    /// Writes unsaved edits to the autosave now, whatever the interval; for
    /// when the session is about to end abnormally. Says what became of
    /// them, to follow the reason the session ends (empty with none).
    pub fn autosave_now(&mut self) -> String {
        if !self.dirty {
            return String::new();
        }
        let Some(path) = self.autosave.path().map(Path::to_path_buf) else {
            return "; the unsaved edits are lost: there is nowhere to autosave them".into();
        };
        self.sync_for_save();
        match self.autosave.write(&self.project, self.revision, Instant::now()) {
            Ok(()) => format!("; the unsaved edits were autosaved to {}", path.display()),
            Err(e) => format!("; the unsaved edits could not be autosaved to {}: {e}", path.display()),
        }
    }

    /// Serves what the plugins run on the main thread between the
    /// terminal's waits (see [`Plugins::serve_main_thread`]).
    pub fn serve_main_thread(&mut self, ready: &[(i32, u32)], round: u64) {
        self.bring_home();
        self.plugins.serve_main_thread(ready, round);
    }

    /// Pulls playhead, meters and load from the audio thread.
    pub fn tick(&mut self) {
        self.tick_autosave(Instant::now());
        self.tick_recording();
        self.tick_rework();
        self.tick_plugins();
        self.tick_streams();
        // A plugin's change that came after a quit with nothing unsaved
        // asks first.
        if self.quit && self.dirty && !self.quit_confirmed {
            self.quit = false;
            self.mode = Mode::Confirm(Confirm::Quit);
        }
        // A finished take may have selected its track.
        self.clamp_cursor();
        if self.link.is_some() && self.live_track_sent != Some(self.track) {
            self.send(Command::SetLiveTrack(self.track.min(usize::from(u8::MAX)) as u8));
            self.live_track_sent = Some(self.track);
        }
        let Some(link) = &mut self.link else {
            self.finish_note_recording();
            return;
        };
        link.flush();
        let s = &link.shared;
        self.playing = s.playing.load(Ordering::Relaxed);
        self.count_in = match s.count_in.load(Ordering::Relaxed) {
            0 => None,
            c => Some(((c >> 16).max(1), c & 0xffff)),
        };
        self.play_pos = s.position();
        self.track_play = std::array::from_fn(|t| s.track_step(t));
        for (m, p) in self.meters.iter_mut().zip(&s.track_peaks) {
            *m = p.take().max(*m * 0.85);
        }
        for (m, p) in self.master_meter.iter_mut().zip(&s.master_peaks) {
            *m = p.take().max(*m * 0.85);
        }
        for (m, r) in self.reduction.iter_mut().zip(&s.track_reduction) {
            *m = r.take().max(*m * 0.85);
        }
        for (m, p) in self.group_meters.iter_mut().zip(&s.group_peaks) {
            *m = p.take().max(*m * 0.85);
        }
        for (m, r) in self.group_reduction.iter_mut().zip(&s.group_reduction) {
            *m = r.take().max(*m * 0.85);
        }
        self.limiter_reduction = s.limiter_reduction.take().max(self.limiter_reduction * 0.85);
        for (m, l) in self.loudness.iter_mut().zip(&s.loudness) {
            *m = l.load();
        }
        self.cpu = s.load.load();
        self.tick_note_recording();
    }

    /// Starts recording the notes played on the track at the cursor (from a
    /// stop, with the count-in the settings ask for), or stops it.
    fn toggle_note_recording(&mut self) {
        if let Some(r) = &mut self.note_rec {
            if r.closing {
                // What the engine recorded before it stopped is still on its
                // way; the new take must not take it.
                r.restart = true;
            } else {
                self.stop_note_recording();
            }
            return;
        }
        if self.link.is_none() {
            let status =
                format!("No audio output: notes are recorded as they play ({} chooses one)", self.k(Action::Devices));
            self.set_status(status);
            return;
        }
        if self.take.as_ref().is_some_and(|t| t.song.is_some()) {
            return self.set_status("A take is being recorded onto an audio track: stop that first");
        }
        if self.song_view || self.clip_view || self.track >= self.track_count() {
            self.set_status(format!("Select a track to record notes into ({} adds one)", self.k(Action::AddTrack)));
            return;
        }
        // A take still waiting for the engine is written now.
        self.finish_note_recording();
        let Some(link) = &mut self.link else { return };
        let lost = link.shared.takes_lost.load(Ordering::Relaxed);
        let layouts_lost = link.shared.layouts_lost.load(Ordering::Relaxed);
        link.record_notes(true);
        self.note_rec = Some(NoteRecording {
            take: NoteTake::new(),
            started: false,
            closing: false,
            restart: false,
            lost,
            layouts_lost,
        });
        if !self.playing {
            self.send(Command::Cue(self.pattern as u8));
            let meter = self.project.meters[self.pattern];
            let bars = self.recording.count_in;
            let cmd = if bars > 0 {
                Command::CountIn {
                    bars,
                    bar_beats: meter.beats(),
                    beat_pulses: meter.beat_pulses() as u16,
                    entry: None,
                }
            } else {
                Command::Play
            };
            self.playing = true;
            self.send(cmd);
        }
        let mode = if self.recording.replace { "replacing" } else { "adding to" };
        let timing = if self.recording.quantize { "on the steps" } else { "with their timing" };
        let midi = if self.midi_input.is_none() {
            format!("; no MIDI input is open ({} chooses one)", self.k(Action::MidiInputs))
        } else {
            String::new()
        };
        let name = &self.project.tracks[self.track].name;
        let stop = self.k(Action::RecordNotes);
        self.set_status(format!("Recording notes into {name}, {mode} its steps, {timing} ({stop} stops){midi}"));
    }

    /// Asks the engine to stop recording; the take is written once it has.
    fn stop_note_recording(&mut self) {
        if let (Some(r), Some(link)) = (&mut self.note_rec, &mut self.link) {
            if !r.closing {
                r.closing = true;
                link.record_notes(false);
            }
        }
    }

    /// Collects what the engine recorded, and writes the take once it is
    /// complete or playback has ended.
    fn tick_note_recording(&mut self) {
        let Some(link) = &mut self.link else { return };
        let Some(r) = &mut self.note_rec else {
            // What a take written early still had on its way.
            while link.next_take().is_some() {}
            return;
        };
        // Checked first: whatever the engine pushed before it handled the
        // last command is in the queue by then.
        let complete = r.closing && link.takes_complete();
        while let Some(e) = link.next_take() {
            r.take.push(e);
        }
        if complete {
            let restart = r.restart;
            self.finish_note_recording();
            if restart {
                self.toggle_note_recording();
            }
        } else if self.playing {
            r.started = true;
        } else if r.started && !r.closing {
            // Playback ended by itself (the song's end).
            self.stop_note_recording();
        }
    }

    /// Writes the notes recorded as one undo step.
    fn finish_note_recording(&mut self) {
        let Some(mut r) = self.note_rec.take() else { return };
        let mut lost = 0;
        let mut layouts_lost = 0;
        if let Some(link) = &mut self.link {
            while let Some(e) = link.next_take() {
                r.take.push(e);
            }
            if !r.closing {
                link.record_notes(false);
            }
            lost = link.shared.takes_lost.load(Ordering::Relaxed).wrapping_sub(r.lost);
            layouts_lost = link.shared.layouts_lost.load(Ordering::Relaxed).wrapping_sub(r.layouts_lost);
        }
        if layouts_lost > 0 {
            // Later notes may be on any track: none is written.
            self.set_status(
                "Recording stopped and not written: the editor fell behind while tracks were added or removed",
            );
            return;
        }
        r.take.settle();
        let edits = r.take.edits(&self.project, &self.brushes, self.recording);
        let steps = edits.len();
        self.edit_group(edits, "record notes");
        let mut lost = if lost > 0 { format!(" ({lost} notes lost: the editor fell behind)") } else { String::new() };
        if r.take.left_out() > 0 {
            let n = r.take.left_out();
            lost += &format!(" ({n} notes past the take's {MAX_TAKE_NOTES} left out)");
        }
        self.set_status(match steps {
            0 => format!("Recording stopped: no notes played{lost}"),
            1 => format!("Recorded 1 step{lost}"),
            n => format!("Recorded {n} steps{lost}"),
        });
    }

    fn track_count(&self) -> usize {
        self.project.tracks.len()
    }

    fn clamp_cursor(&mut self) {
        let n = self.track_count();
        self.track = if n == 0 { 0 } else { self.track.min(n - 1) };
        self.step = self.step.min(self.pattern_len() - 1);
        self.song_cursor = self.song_cursor.min(self.project.song.len().saturating_sub(1));
        self.lane = self.lane.min(MAX_LANES - 1);
        let page = self.page_params();
        if !page.contains(&self.param) {
            self.param = self.first_setting(&page);
        }
    }

    /// Which of a fader's two settings parameter `p` is, a track's or a
    /// group's: 0 for volume, 1 for pan.
    fn fader_slot(p: usize) -> Option<usize> {
        match p {
            0 | 1 => Some(p),
            GROUP_INDEX..SLOT_INDEX if (p - GROUP_INDEX) % GROUP_STRIDE < 2 => Some((p - GROUP_INDEX) % GROUP_STRIDE),
            _ => None,
        }
    }

    /// The first parameter of `page` after volume and pan.
    fn first_setting(&self, page: &[usize]) -> usize {
        page.iter().copied().find(|&p| Self::fader_slot(p).is_none()).unwrap_or(0)
    }

    /// The parameters on the panel's current page. Indices below
    /// [`MIX_INDEX`] run over volume, pan, the instrument's, the strip's and
    /// the sends, and are also automation targets; the bus and master
    /// parameters follow from [`MIX_INDEX`].
    fn page_params(&self) -> Vec<usize> {
        // The plugin's own, as it lists them, but those it hides.
        let plugin = || -> Vec<usize> {
            let Some(l) = self.panel_plugin().and_then(|(place, plugin)| self.live_at(place, plugin)) else {
                return Vec::new();
            };
            let params = l.handle.params();
            params.iter().enumerate().filter(|(_, p)| !p.is_hidden()).map(|(k, _)| PLUGIN_INDEX + k).collect()
        };
        if self.page == Page::Plugin {
            return plugin();
        }
        if self.page == Page::Mix {
            return (MIX_INDEX..MIX_INDEX + mix::mp::COUNT).collect();
        }
        if self.page == Page::Inserts {
            // An empty slot shows as its bypass, so it can be selected.
            let chain = self.insert_chain();
            let Ok(slots) = self.project.chain(chain) else { return Vec::new() };
            return (0..MAX_SLOTS as u8)
                .flat_map(|k| {
                    let n = slots[usize::from(k)].as_ref().map_or(1, |d| d.kind.params().len());
                    (0..n as u8).map(move |i| param_of_slot(chain, k, i))
                })
                .collect();
        }
        let Some(t) = self.project.tracks.get(self.track) else { return Vec::new() };
        if let (Page::Group, Some(g)) = (self.page, t.group) {
            let first = GROUP_INDEX + usize::from(g) * GROUP_STRIDE;
            return (first..first + 2 + crate::group::GROUP_PARAMS).collect();
        }
        let n = t.kind.params().len();
        let arp = strip::first_arp_param(t.kind).unwrap_or(strip::track_param_count(t.kind));
        let rest = match self.page {
            Page::Arp if arp::plays(t.kind) => 2 + arp..2 + strip::track_param_count(t.kind),
            // For a track in no group, the group page is its strip's; so is
            // the arpeggiator's page for a track without one.
            Page::Strip | Page::Arp | Page::Group => 2 + n..2 + arp,
            _ => 2..2 + n,
        };
        [0, 1].into_iter().chain(rest).chain(plugin()).collect()
    }

    /// The plugin whose parameters the panel shows, and where it plays.
    fn panel_plugin(&self) -> Option<(PluginPlace, PluginRef)> {
        match self.page {
            Page::Instrument => {
                let t = self.project.tracks.get(self.track)?;
                Some((PluginPlace::Track(self.track as u8), t.kind.plugin()?))
            }
            Page::Plugin => {
                let (chain, slot) = self.plugin_page;
                let plugin = self.slot_data(chain, slot)?.kind.plugin()?;
                Some((PluginPlace::Slot(chain, slot), plugin))
            }
            _ => None,
        }
    }

    /// The instance of `plugin` playing at `place`.
    fn live_at(&self, place: PluginPlace, plugin: PluginRef) -> Option<&Live> {
        let playing = |l: &&Live| {
            let token = l.handle.token();
            l.handle.is_alive() && !self.plugins.given_up(token) && self.plugins.plugin_of(token) == Some(plugin)
        };
        self.live.iter().filter(|l| l.place == place).find(playing)
    }

    /// The plugin parameter panel parameter `i` is, and where its plugin
    /// plays.
    fn panel_param(&self, i: usize) -> Option<(PluginPlace, PluginRef, ParamInfo)> {
        let k = i.checked_sub(PLUGIN_INDEX)?;
        let (place, plugin) = self.panel_plugin()?;
        let p = self.live_at(place, plugin)?.handle.params().get(k)?.clone();
        Some((place, plugin, p))
    }

    /// What the editor knows of panel parameter `i`: nothing for a plugin's
    /// whose plugin is not playing.
    fn knob(&self, i: usize) -> Option<Knob<'_>> {
        if i < PLUGIN_INDEX {
            return Some(Knob::Spec(self.param_spec(i)));
        }
        let (place, plugin, p) = self.panel_param(i)?;
        Some(Knob::Plugin(p, &self.live_at(place, plugin)?.handle))
    }

    /// What the editor knows of the parameter `target` names on the
    /// selected track's lanes: nothing for a plugin's whose plugin is not
    /// playing.
    fn lane_knob(&self, target: LaneTarget) -> Option<Knob<'_>> {
        self.knob_on(Some(self.track as u8), target)
    }

    /// What the editor knows of the parameter `target` names on `track`, or
    /// of a shared one.
    fn knob_on(&self, track: Option<u8>, target: LaneTarget) -> Option<Knob<'_>> {
        let Some((place, plugin, id)) = target.plugin_param(track.unwrap_or(0)) else {
            let kind = match track {
                Some(t) => self.project.tracks.get(usize::from(t))?.kind,
                // Shared ones are the same from every track.
                None => InstrumentKind::Kick,
            };
            return target.spec(kind).map(Knob::Spec);
        };
        let l = self.live_at(place, plugin)?;
        let p = l.handle.params().iter().find(|p| p.id == id)?.clone();
        Some(Knob::Plugin(p, &l.handle))
    }

    /// The track and lane holding plugin parameter `id` of `plugin` at
    /// `place`, if one does.
    fn plugin_lane(&self, place: PluginPlace, plugin: PluginRef, id: u32) -> Option<(usize, usize)> {
        self.project.tracks.iter().enumerate().find_map(|(t, track)| {
            let on =
                |l: &project::LaneData| l.target.and_then(|x| x.plugin_param(t as u8)) == Some((place, plugin, id));
            Some((t, track.lanes.iter().position(on)?))
        })
    }

    /// The value of plugin parameter `id` of `plugin` at `place`: a lane's
    /// base where a lane holds it, otherwise its playing instance's (a value
    /// sent from the panel until the plugin has it).
    fn plugin_value(&self, place: PluginPlace, plugin: PluginRef, id: u32) -> Option<f64> {
        if let Some(base) = self.plugin_lane(place, plugin, id).and_then(|(t, k)| self.project.tracks[t].lanes[k].base)
        {
            return Some(f64::from(base));
        }
        let h = &self.live_at(place, plugin)?.handle;
        let (token, delivered) = (h.token(), h.delivered());
        let sent = self.pending.iter().find(|p| p.token == token && p.id == id);
        match sent.filter(|p| p.serial > delivered) {
            Some(p) => Some(p.value),
            None => h.value(id),
        }
    }

    /// The value a lane on `target` starts a point at where none is in
    /// force: the panel's for a built-in parameter, the plugin's for a
    /// plugin's (if it plays or the lane has a base).
    fn target_value(&self, target: LaneTarget) -> Option<f32> {
        match target.plugin_param(self.track as u8) {
            Some((place, plugin, id)) => self.plugin_value(place, plugin, id).map(|v| v as f32),
            None => Some(self.param_value(param_of_target(target))),
        }
    }

    /// Sends a plugin parameter's value to the engine, shown until the
    /// plugin has it.
    fn send_plugin_param(&mut self, place: PluginPlace, plugin: PluginRef, id: u32, value: f64) {
        self.serial += 1;
        let serial = self.serial;
        if let Some(token) = self.live_at(place, plugin).map(|l| l.handle.token()) {
            self.pending.retain(|p| p.token != token || p.id != id);
            self.pending.push(Pending { token, id, value, serial });
            if let Some(l) = self.live.iter_mut().find(|l| l.handle.token() == token) {
                l.sent = serial;
            }
        }
        self.send(Command::SetPluginParam { place, plugin, id, value, serial });
    }

    /// Sets plugin parameter `p` of `plugin` at `place` from the panel: the
    /// base of a lane holding it, or else its instance's value, which undo
    /// sends back.
    fn set_plugin_value(&mut self, place: PluginPlace, plugin: PluginRef, p: &ParamInfo, value: f64, coalesce: bool) {
        if p.is_readonly() {
            self.set_status(format!("{} is the plugin's to set", p.name));
            return;
        }
        let Some(value) = p.clamp(value) else { return };
        if let Some((track, lane)) = self.plugin_lane(place, plugin, p.id) {
            if !lane_holds(p.is_stepped(), value) {
                self.set_status(format!("{} is past the whole values its lane holds", p.name));
                return;
            }
            // A lane with no base yet left the plugin's own value, which
            // undo then sends back.
            let had = match self.project.tracks[track].lanes[lane].base {
                Some(_) => None,
                None => self.plugin_value(place, plugin, p.id),
            };
            let (track, lane) = (track as u8, lane as u8);
            let done = self.edit_with(Edit::SetLaneBase { track, lane, value: Some(value as f32) }, coalesce);
            let here = |c: &&mut Change| {
                c.param.is_none()
                    && matches!(c.redo.first(), Some(&Edit::SetLaneBase { track: t, lane: l, .. }) if (t, l) == (track, lane))
            };
            if let (Some(before), true, Some(last)) = (had, done, self.undo.back_mut().filter(here)) {
                last.param = Some(ParamChange { place, plugin, id: p.id, before, after: value });
            }
            return;
        }
        let Some(before) = self.plugin_value(place, plugin, p.id) else { return };
        if before == value {
            return;
        }
        self.send_plugin_param(place, plugin, p.id, value);
        if self.live_at(place, plugin).is_some_and(|l| !l.saves) {
            let name = self.plugins.name(plugin);
            self.set_status(format!("{name} plays at its defaults: the state it could not load is what is saved"));
        }
        self.touch();
        self.redo.clear();
        let now = Instant::now();
        let same = |c: &Change| c.param.is_some_and(|c| c.place == place && c.plugin == plugin && c.id == p.id);
        if let Some(last) = self.nudged(now, same).filter(|_| coalesce) {
            if let Some(c) = &mut last.param {
                c.after = value;
            }
            last.at = now;
            return;
        }
        let meta = self.meta();
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before: meta.clone(),
            meta_after: meta,
            what: "plugin parameter",
            key: None,
            at: now,
            param: Some(ParamChange { place, plugin, id: p.id, before, after: value }),
        });
    }

    /// Opens the plugin page for the inserts page's selected slot.
    fn open_plugin_page(&mut self) {
        let Some((chain, slot, _)) = slot_of_param(self.param, self.track as u8) else { return };
        let Some(plugin) = self.slot_data(chain, slot).and_then(|d| d.kind.plugin()) else {
            let status = format!("Slot {} holds no plugin: {} picks one", slot + 1, self.k(Action::Plugins));
            self.set_status(status);
            return;
        };
        (self.page, self.plugin_page) = (Page::Plugin, (chain, slot));
        let params = self.page_params();
        self.param = params.first().copied().unwrap_or(PLUGIN_INDEX);
        let name = self.plugins.name(plugin);
        let status = if params.is_empty() {
            format!("{name} is not playing: its parameters show once it does ({}: inserts)", self.k(Action::Page))
        } else {
            format!(
                "{name}: its parameters ({} gives one a lane, {}: inserts)",
                self.k(Action::Automate),
                self.k(Action::Page)
            )
        };
        self.set_status(status);
    }

    /// The chain the inserts page shows: the master's when there is no
    /// track to show one of.
    fn insert_chain(&self) -> ChainId {
        let Some(t) = self.project.tracks.get(self.track) else { return ChainId::Master };
        match (self.inserts_of, t.group) {
            (InsertsOf::Master, _) => ChainId::Master,
            (InsertsOf::Group, Some(g)) => ChainId::Group(g),
            _ => ChainId::Track(self.track as u8),
        }
    }

    /// The name the inserts page gives `chain`.
    fn chain_name(&self, chain: ChainId) -> String {
        match chain {
            ChainId::Track(t) => self.project.tracks.get(usize::from(t)).map_or(String::new(), |t| t.name.clone()),
            ChainId::Group(g) => self.project.groups.get(usize::from(g)).map_or(String::new(), |g| g.name.clone()),
            ChainId::Master => "Master".to_string(),
        }
    }

    /// The label and value text of panel parameter `i`. A slot's bypass
    /// stands for the slot, so it shows the slot's number and effect.
    fn param_text(&self, i: usize) -> (String, String) {
        if i >= PLUGIN_INDEX {
            let Some((place, plugin, p)) = self.panel_param(i) else { return Default::default() };
            let v = self.plugin_value(place, plugin, p.id).unwrap_or(p.default);
            let text = self.live_at(place, plugin).and_then(|l| l.handle.text(p.id, v));
            return (p.name, text.unwrap_or_else(|| format!("{v:.2}")));
        }
        if let Some((chain, slot, 0)) = slot_of_param(i, self.track as u8) {
            return match self.slot_data(chain, slot) {
                Some(d) => {
                    let state = if d.params[0] >= 1.0 { "bypassed" } else { "on" };
                    (format!("{} {}", slot + 1, self.effect_label(d.kind)), state.to_string())
                }
                None => (format!("{} -", slot + 1), "empty".to_string()),
            };
        }
        let spec = self.param_spec(i);
        (spec.label.to_string(), spec.format(self.param_value(i)))
    }

    /// The effect in slot `slot` of `chain`.
    fn slot_data(&self, chain: ChainId, slot: u8) -> Option<&SlotData> {
        self.project.chain(chain).ok()?.get(usize::from(slot))?.as_ref()
    }

    /// The lane target of panel parameter `i` (not a plugin's).
    fn target_of_param(&self, i: usize) -> LaneTarget {
        let Some((chain, slot, index)) = slot_of_param(i, self.track as u8) else { return target_of_param(i) };
        let kind = self.slot_data(chain, slot).map_or(EffectKind::Eq, |d| d.kind);
        match chain {
            ChainId::Track(_) => LaneTarget::Slot { slot, kind, index },
            ChainId::Group(group) => LaneTarget::GroupSlot { group, slot, kind, index },
            ChainId::Master => LaneTarget::MasterSlot { slot, kind, index },
        }
    }

    fn param_spec(&self, i: usize) -> &'static ParamSpec {
        if let Some((chain, slot, index)) = slot_of_param(i, self.track as u8) {
            let kind = self.slot_data(chain, slot).map_or(EffectKind::Eq, |d| d.kind);
            return kind.params().get(usize::from(index)).unwrap_or(&kind.params()[0]);
        }
        match i {
            0 => &VOLUME,
            1 => &PAN,
            GROUP_INDEX.. => match (i - GROUP_INDEX) % GROUP_STRIDE {
                0 => &VOLUME,
                1 => &PAN,
                j => group_param(j - 2).expect("group parameter index in range"),
            },
            MIX_INDEX.. => &mix::MIX_PARAMS[i - MIX_INDEX],
            _ => track_param(self.project.tracks[self.track].kind, i - 2).expect("parameter index in range"),
        }
    }

    fn param_value(&self, i: usize) -> f32 {
        if i >= PLUGIN_INDEX {
            let value = self.panel_param(i).and_then(|(place, plugin, p)| self.plugin_value(place, plugin, p.id));
            return value.map_or(0.0, |v| v as f32);
        }
        self.project.value_of(self.track as u8, self.target_of_param(i)).unwrap_or(0.0)
    }

    fn set_param_value(&mut self, i: usize, value: f32, coalesce: bool) {
        if i >= PLUGIN_INDEX {
            if let Some((place, plugin, p)) = self.panel_param(i) {
                self.set_plugin_value(place, plugin, &p, f64::from(value), coalesce);
            }
            return;
        }
        let track = self.track as u8;
        if let Some((chain, slot, _)) = slot_of_param(i, track) {
            if self.slot_data(chain, slot).is_none() {
                let keys = self.keys.labels(&[Action::PrevEffect, Action::NextEffect]);
                self.set_status(format!("Slot {} is empty: {keys} puts an effect in it", slot + 1));
                return;
            }
        }
        if let Some(e) = edit_of_target(track, self.target_of_param(i), value) {
            self.edit_with(e, coalesce);
        }
    }

    pub fn handle_key(&mut self, key: Key) {
        if self.hidden.get() {
            // What a drag was editing is out of sight: it ends here.
            self.stroke = None;
            return;
        }
        // Any key ends the wait for a controller, so one moved later does not
        // take a parameter by surprise. Its own key also takes the parameter's
        // controller off.
        if let Some(l) = self.learning.take() {
            let again = self.keys.action(&[Context::Nav, Context::Params], key) == Some(Action::MidiLearn);
            if again || key == Key::Esc {
                self.end_learning(l, again);
                return;
            }
        }
        // A key can change the track, pattern or view a drag is editing, so
        // it ends the drag; the release that follows does nothing.
        self.stroke = None;
        self.stroke_at = None;
        // A prompt this key opens starts with its cursor at the end, however
        // the last one was closed.
        if !matches!(self.mode, Mode::Prompt(..)) {
            self.prompt_back = 0;
        }
        self.paste_cut = false;
        match self.mode.clone() {
            Mode::Help(top) => self.key_help(top, key),
            Mode::AddTrack => self.key_add_track(key),
            Mode::Confirm(c) => self.key_confirm(c, key),
            Mode::Prompt(kind, text) => self.key_prompt(kind, text, key),
            Mode::Devices(p) => self.key_devices(p, key),
            Mode::MidiInputs(p) => self.key_midi(p, key),
            Mode::Plugins(p) => self.key_plugins(p, key),
            Mode::Sounds(p) => self.key_sounds(p, key),
            Mode::Settings => self.key_settings(key),
            Mode::Normal => self.key_normal(key),
        }
        self.clamp_cursor();
    }

    /// Handles a key held down as it repeats, where the terminal tells that
    /// from pressing it again: as the key, but it taps no tempo.
    pub fn repeat_key(&mut self, key: Key) {
        if self.mode != Mode::Normal || !self.keys.is(Action::TapTempo, key) {
            self.handle_key(key);
        }
    }

    /// Handles a mouse event, at a position in the last frame drawn.
    /// Questions and prompts answer only to keys.
    pub fn handle_mouse(&mut self, m: Mouse) {
        if self.hidden.get() {
            // A release out of sight ends the drag without acting on it.
            self.stroke = None;
            return;
        }
        if matches!(m.kind, MouseKind::Press(_)) {
            if let Some(l) = self.learning.take() {
                self.end_learning(l, false);
            }
        }
        let target = self.target_at(m.x, m.y);
        match self.mode.clone() {
            Mode::Help(top) => {
                let last = self.help_lines().len().saturating_sub(self.help_rows.get());
                let top = top.min(last);
                match m.kind {
                    MouseKind::ScrollUp => self.mode = Mode::Help(top.saturating_sub(3)),
                    MouseKind::ScrollDown => self.mode = Mode::Help((top + 3).min(last)),
                    MouseKind::Press(_) => self.mode = Mode::Normal,
                    _ => {}
                }
            }
            Mode::Devices(mut p) => match (m.kind, target) {
                (MouseKind::Press(Button::Left), Some(Target::Tab(input))) => {
                    p.input_page = input;
                    self.mode = Mode::Devices(p);
                }
                (MouseKind::Press(Button::Left), Some(Target::Item(i))) => {
                    // Entry 0 is the system default, so the list is one longer.
                    let (cursor, len) = if p.input_page {
                        (&mut p.input_cursor, p.inputs.len())
                    } else {
                        (&mut p.cursor, p.devices.len())
                    };
                    if i <= len {
                        *cursor = i;
                        self.devices_action(p, Some(Action::Enter));
                    }
                }
                (MouseKind::ScrollUp, _) => self.devices_action(p, Some(Action::Up)),
                (MouseKind::ScrollDown, _) => self.devices_action(p, Some(Action::Down)),
                _ => {}
            },
            Mode::MidiInputs(mut p) => match (m.kind, target) {
                (MouseKind::Press(Button::Left), Some(Target::Item(i))) if i <= p.ports.len() => {
                    p.cursor = i;
                    self.midi_action(p, Some(Action::Enter));
                }
                (MouseKind::ScrollUp, _) => self.midi_action(p, Some(Action::Up)),
                (MouseKind::ScrollDown, _) => self.midi_action(p, Some(Action::Down)),
                _ => {}
            },
            Mode::Settings => match (m.kind, target) {
                (MouseKind::Press(Button::Left), Some(Target::SettingsTab(i))) => {
                    self.settings_page.tab = SettingsTab::ALL[i];
                    self.settings_page.capture = false;
                }
                (MouseKind::Press(Button::Left), Some(Target::Item(i))) if !self.settings_page.capture => {
                    let tab = self.settings_page.tab as usize;
                    self.settings_page.cursor[tab] = i.min(self.settings_rows() - 1);
                }
                // Waiting for a key, the action it goes to stays put.
                (MouseKind::ScrollUp, _) if !self.settings_page.capture => self.settings_move(-1),
                (MouseKind::ScrollDown, _) if !self.settings_page.capture => self.settings_move(1),
                _ => {}
            },
            Mode::Plugins(mut p) => match (m.kind, target) {
                (MouseKind::Press(Button::Left), Some(Target::Item(i))) => {
                    p.cursor = i;
                    self.plugins_action(p, Some(Action::Enter));
                }
                (MouseKind::ScrollUp, _) => self.plugins_action(p, Some(Action::Up)),
                (MouseKind::ScrollDown, _) => self.plugins_action(p, Some(Action::Down)),
                _ => {}
            },
            Mode::Sounds(mut p) => match (m.kind, target) {
                (MouseKind::Press(Button::Left), Some(Target::Item(i))) => {
                    p.cursor = i;
                    self.sounds_action(p, Some(Action::Enter));
                }
                (MouseKind::ScrollUp, _) => self.sounds_action(p, Some(Action::Up)),
                (MouseKind::ScrollDown, _) => self.sounds_action(p, Some(Action::Down)),
                _ => {}
            },
            Mode::Normal => self.mouse_normal(m, target),
            Mode::AddTrack | Mode::Confirm(_) | Mode::Prompt(..) => {}
        }
        if matches!(m.kind, MouseKind::Release) {
            self.stroke = None;
            self.stroke_at = None;
        }
        self.clamp_cursor();
    }

    fn mouse_normal(&mut self, m: Mouse, target: Option<Target>) {
        match m.kind {
            MouseKind::Press(button) => {
                if let Some(t) = target {
                    self.click(t, button, m.y);
                }
            }
            MouseKind::Drag(Button::Left) => self.drag(m.x),
            MouseKind::Release => {
                if let Some(Stroke::Length { step, pitch, remove: true, .. }) = self.live_stroke() {
                    // Pressed on a note and let go without dragging: it goes.
                    (self.step, self.roll_note) = (step, pitch);
                    self.toggle_roll_note();
                }
            }
            MouseKind::ScrollUp | MouseKind::ScrollDown => {
                if let Some(t) = target {
                    self.wheel(t, m.kind == MouseKind::ScrollUp);
                }
            }
            MouseKind::ScrollLeft | MouseKind::ScrollRight => {
                let right = m.kind == MouseKind::ScrollRight;
                if self.clip_view {
                    self.key_clips(if right { Action::Right } else { Action::Left });
                } else if !self.song_view && self.track < self.track_count() {
                    let len = self.pattern_len();
                    self.step = if right { (self.step + 1) % len } else { (self.step + len - 1) % len };
                }
            }
            MouseKind::Drag(_) => {}
        }
    }

    /// A button pressed on `t`, which is on screen row `y`. The left button
    /// does what the target's main key does; the right one only moves the
    /// cursor there, or puts a parameter back to its default.
    fn click(&mut self, t: Target, button: Button, y: u16) {
        let left = button == Button::Left;
        if !left && button != Button::Right {
            return;
        }
        match t {
            Target::Play if left => self.toggle_play(),
            Target::Scale if left => self.global_action(Action::Scale),
            Target::Track(ti) => {
                self.track = ti;
                self.focus = Focus::Grid;
            }
            Target::Mute(ti) | Target::Solo(ti) if left => {
                self.track = ti;
                let a = if matches!(t, Target::Mute(_)) { Action::Mute } else { Action::Solo };
                self.track_action(a);
            }
            Target::Step(ti, i) => {
                (self.track, self.step, self.focus) = (ti, i, Focus::Grid);
                if left {
                    let before = self.undo.back().map(|c| c.at);
                    self.toggle_step();
                    self.mark_stroke(before);
                    let on = self.project.tracks[ti].steps[self.pattern][i].is_some();
                    self.stroke = Some(Stroke::Paint { track: ti, on, y, last: i });
                }
            }
            Target::Pitch(p) => {
                self.roll_note = p;
                self.focus = Focus::Grid;
                if left {
                    self.audition(Step::new(p, self.brushes[self.track].velocity, 1));
                }
            }
            Target::Note(i, p) => {
                (self.step, self.roll_note, self.focus) = (i, p, Focus::Grid);
                if left {
                    let pressed_on_note =
                        self.project.tracks[self.track].steps[self.pattern][i].is_some_and(|s| s.has_note(p));
                    let before = self.undo.back().map(|c| c.at);
                    if !pressed_on_note {
                        self.toggle_roll_note();
                        self.mark_stroke(before);
                    }
                    // Only a note that is there can be stretched: adding it
                    // fails on a full chord.
                    if self.roll_has(i, p) {
                        self.stroke = Some(Stroke::Length { step: i, pitch: p, y, remove: pressed_on_note });
                    }
                }
            }
            Target::Lane(k) => {
                self.lane = k;
                self.focus = Focus::Grid;
            }
            Target::Point(k, i) => {
                (self.lane, self.step, self.focus) = (k, i, Focus::Grid);
                if left {
                    self.auto_action(Some(Action::Enter));
                }
            }
            Target::Entry(i) | Target::TempoPoint(i) => (self.song_cursor, self.song_row) = (i, 0),
            Target::Part(i, t) => (self.song_cursor, self.song_row, self.track) = (i, t + 1, t),
            // The right button only moves the cursor: no pattern is cued.
            Target::SongCell(e) if !left => self.song_cursor = e,
            Target::SongCell(e) => {
                self.song_cursor = e;
                match self.entry_pattern(self.track, e) {
                    Some(q) => self.select_pattern(usize::from(q)),
                    None => {
                        self.set_status(format!("{} rests in entry {}", self.project.tracks[self.track].name, e + 1))
                    }
                }
            }
            Target::Marker(i) => {
                if let Some(m) = self.project.markers.get(i) {
                    self.song_cursor = usize::from(m.entry);
                }
            }
            Target::ClipColumn(col) => self.clip_cursor_to(col),
            Target::ClipCell(t, col) => {
                self.track = t;
                // The clip the cell draws, not one picked before.
                self.clip_pick = None;
                self.clip_cursor_to(col);
            }
            Target::Panel if !self.song_view && !self.clip_view => self.focus = Focus::Params,
            Target::Param(i) if !self.song_view && !self.clip_view => {
                self.param = i;
                self.focus = Focus::Params;
                if !left {
                    self.params_action(Some(Action::Default));
                }
            }
            _ => {}
        }
    }

    /// The wheel turned over `t`: values under the pointer change, lists
    /// scroll.
    fn wheel(&mut self, t: Target, up: bool) {
        let pick = |down: Action, up_action: Action| if up { up_action } else { down };
        match t {
            Target::Tempo => self.global_action(pick(Action::TempoDown, Action::TempoUp)),
            Target::Swing => self.global_action(pick(Action::SwingDown, Action::SwingUp)),
            Target::Pattern => self.global_action(pick(Action::PrevPattern, Action::NextPattern)),
            Target::Length => self.global_action(pick(Action::PatternShorter, Action::PatternLonger)),
            Target::Division => self.global_action(pick(Action::StepsCoarser, Action::StepsFiner)),
            Target::Meter => self.global_action(pick(Action::BeatsDown, Action::BeatsUp)),
            Target::Ruler if self.track < self.track_count() => {
                let len = self.pattern_len();
                self.step = if up { (self.step + len - 1) % len } else { (self.step + 1) % len };
            }
            Target::Track(_) | Target::Mute(_) | Target::Solo(_) | Target::Step(..) => {
                self.track = if up { self.track.saturating_sub(1) } else { self.track + 1 };
            }
            Target::Pitch(_) | Target::Note(..) => {
                // The view moves with the cursor, so the pointer stays on
                // the same row.
                fn moved(v: u8, up: bool) -> u8 {
                    if up { (v + 1).min(127) } else { v.saturating_sub(1) }
                }
                self.roll_note = moved(self.roll_note, up);
                self.roll_top.set(self.roll_top.get().map(|t| moved(t, up)));
            }
            Target::Lane(_) => self.lane = if up { self.lane.saturating_sub(1) } else { self.lane + 1 },
            Target::Point(k, i) => {
                let has_point = self.project.tracks[self.track].lanes[k].points[self.pattern][i].is_some();
                if has_point {
                    (self.lane, self.step) = (k, i);
                    self.auto_action(Some(pick(Action::PointDown, Action::PointUp)));
                }
            }
            Target::Entry(i) => {
                (self.song_cursor, self.song_row) = (i, 0);
                self.key_song(pick(Action::SongPrev, Action::SongNext));
            }
            Target::TempoPoint(i) => {
                // The row a click there selects, so a key after it edits it.
                (self.song_cursor, self.song_row) = (i, 0);
                self.key_song(pick(Action::TempoPointDown, Action::TempoPointUp));
            }
            Target::Part(i, t) => {
                (self.song_cursor, self.song_row, self.track) = (i, t + 1, t);
                self.key_song(pick(Action::SongPrev, Action::SongNext));
            }
            Target::ClipColumn(_) | Target::ClipCell(..) => {
                self.key_clips(pick(Action::Right, Action::Left));
            }
            Target::Param(i) if !self.song_view && !self.clip_view => {
                self.param = i;
                self.focus = Focus::Params;
                self.params_action(Some(pick(Action::Left, Action::Right)));
            }
            _ => {}
        }
    }

    /// Whether the selected track's step `i` in the edited pattern holds
    /// pitch `p`.
    fn roll_has(&self, i: usize, p: u8) -> bool {
        self.project.tracks[self.track].steps[self.pattern][i].is_some_and(|s| s.has_note(p))
    }

    /// The drag in progress, if the view it started in is still showing and
    /// its note is still there; otherwise the drag ends.
    fn live_stroke(&mut self) -> Option<Stroke> {
        let live = match self.stroke? {
            Stroke::Paint { track, .. } => {
                track < self.track_count()
                    && !self.song_view
                    && !self.clip_view
                    && !self.auto_view
                    && !self.roll_active()
            }
            Stroke::Length { step, pitch, .. } => {
                !self.song_view
                    && !self.clip_view
                    && !self.auto_view
                    && self.roll_active()
                    && self.roll_has(step, pitch)
            }
        };
        if !live {
            self.stroke = None;
            self.stroke_at = None;
        }
        self.stroke
    }

    /// The left button moved to column `x` while held.
    fn drag(&mut self, x: u16) {
        match self.live_stroke() {
            Some(Stroke::Paint { track, on, y, last }) => {
                let Some(Target::Step(t, i)) = self.target_at(x, y) else { return };
                if t != track || i == last {
                    return;
                }
                // Every step between, in case the pointer skipped some.
                let (from, to) = if i > last { (last + 1, i) } else { (i, last - 1) };
                for step in from..=to {
                    let current = self.project.tracks[track].steps[self.pattern][step];
                    let value = match (on, current) {
                        (true, None) => Some(self.brushes[track]),
                        (false, Some(_)) => None,
                        _ => continue,
                    };
                    let (tr, pattern, st) = (track as u8, self.pattern as u8, step as u8);
                    self.stroke_edit(Edit::SetStep { track: tr, pattern, step: st, value });
                }
                self.step = i;
                self.stroke = Some(Stroke::Paint { track, on, y, last: i });
            }
            Some(Stroke::Length { step, pitch, y, .. }) => {
                let Some(Target::Note(i, _)) = self.target_at(x, y) else { return };
                let track = self.track;
                let Some(s) = self.project.tracks[track].steps[self.pattern][step] else { return };
                let length = (i.max(step) - step + 1).min(MAX_STEPS) as u8;
                self.stroke = Some(Stroke::Length { step, pitch, y, remove: false });
                if s.length != length {
                    let value = Some(Step { length, ..s });
                    let (tr, pattern, st) = (track as u8, self.pattern as u8, step as u8);
                    self.stroke_edit(Edit::SetStep { track: tr, pattern, step: st, value });
                    self.brushes[track].length = length;
                }
            }
            None => {}
        }
    }

    /// Remembers the undo step an edit just pushed, if it pushed one, as
    /// the one the drag extends.
    fn mark_stroke(&mut self, before: Option<Instant>) {
        self.stroke_at = self.undo.back().map(|c| c.at).filter(|&at| Some(at) != before);
    }

    /// Applies `e` as part of the drag: into the drag's undo step while it
    /// is still the latest, else as a new one that later edits join.
    fn stroke_edit(&mut self, e: Edit) {
        let ours = self
            .stroke_at
            .is_some_and(|at| !self.sealed && self.redo.is_empty() && self.undo.back().is_some_and(|c| c.at == at));
        if !ours {
            let before = self.undo.back().map(|c| c.at);
            if self.edit(e) {
                self.mark_stroke(before);
            }
            return;
        }
        let Ok(inverse) = self.project.inverse(&e) else { return };
        let Some(applied) = self.apply_raw(e) else { return };
        if inverse == [applied] {
            return;
        }
        self.touch();
        let meta_after = self.meta();
        let c = self.undo.back_mut().expect("checked above");
        // Undo runs the inverses in reverse order of the edits.
        c.undo.splice(0..0, inverse);
        c.redo.push(applied);
        c.meta_after = meta_after;
    }

    /// The key list scrolls with up, down, Page Up and Page Down; any other
    /// key closes it.
    fn key_help(&mut self, top: usize, key: Key) {
        let last = self.help_lines().len().saturating_sub(self.help_rows.get());
        // From where the screen shows: widened, the lines are fewer.
        let top = top.min(last);
        self.mode = match (self.keys.action(&[Context::Nav], key), key) {
            (Some(Action::Up), _) => Mode::Help(top.saturating_sub(1)),
            (Some(Action::Down), _) => Mode::Help((top + 1).min(last)),
            (_, Key::PageUp) => Mode::Help(top.saturating_sub(self.help_rows.get())),
            (_, Key::PageDown) => Mode::Help((top + self.help_rows.get()).min(last)),
            _ => Mode::Normal,
        };
    }

    fn key_add_track(&mut self, key: Key) {
        self.mode = Mode::Normal;
        if let Key::Char(c @ '1'..='7') = key {
            let kind = InstrumentKind::ALL[c as usize - '1' as usize];
            if self.edit(Edit::AddTrack(kind)) {
                self.track = self.track_count() - 1;
                self.set_status(format!("Added {} track", kind.label()));
            }
        } else if key == Key::Char('8') {
            self.open_plugins(PluginFor::Track);
        } else if key == Key::Char('9') {
            let kind = InstrumentKind::Fm;
            if self.edit(Edit::AddTrack(kind)) {
                self.track = self.track_count() - 1;
                self.set_status(format!("Added {} track", kind.label()));
            }
        } else if key == Key::Char('0') && self.edit(Edit::AddTrack(InstrumentKind::Audio)) {
            self.track = self.track_count() - 1;
            let (view, place) = (self.k(Action::ClipView), self.k(Action::Enter));
            self.set_status(format!("Added Audio track: {view} opens the clip view, where {place} places a clip"));
        }
    }

    fn key_confirm(&mut self, c: Confirm, key: Key) {
        self.mode = Mode::Normal;
        if !matches!(key, Key::Char('y' | 'Y')) {
            return;
        }
        match c {
            Confirm::Quit => (self.quit, self.quit_confirmed) = (true, true),
            Confirm::DeleteTrack => {
                if self.track < self.track_count() {
                    let name = self.project.tracks[self.track].name.clone();
                    if self.edit(Edit::RemoveTrack(self.track as u8)) {
                        self.set_status(format!("Deleted track '{name}'"));
                    }
                }
            }
            Confirm::SaveOver(path) => self.save_to(path),
            Confirm::SoundOver(path) => self.save_sound(&path),
            Confirm::ExportOver(path) => self.export_to(&path),
        }
    }

    fn key_prompt(&mut self, kind: PromptKind, mut text: String, key: Key) {
        // A colour is asked for on the settings page, which it returns to.
        let after = if let PromptKind::Style(_) = kind { Mode::Settings } else { Mode::Normal };
        let back = self.prompt_back.min(text.chars().count());
        let at = cursor_byte(&text, back);
        match key {
            Key::Esc | Key::Ctrl('c') => {
                self.mode = after;
                self.prompt_back = 0;
                return;
            }
            Key::Enter => {
                self.mode = after;
                self.prompt_back = 0;
                let text = text.trim().to_string();
                // An empty marker name removes the marker.
                if text.is_empty() && !matches!(kind, PromptKind::Marker | PromptKind::Channel) {
                    return;
                }
                match kind {
                    PromptKind::SaveAs => {
                        let typed = with_extension(&text, FILE_EXTENSION);
                        let tvo = typed.extension().is_some_and(|e| e.eq_ignore_ascii_case(FILE_EXTENSION));
                        let path = self.typed_path(&typed.to_string_lossy());
                        // A project opened under another name may be saved
                        // there again; a new name is a .tvo file.
                        let ours = self.path.as_deref() == Some(path.as_path())
                            || self.lock.as_ref().is_some_and(|l| l.is_for(&path));
                        if ours {
                            self.save_to(path);
                        } else if tvo {
                            // Another file there is replaced only when asked;
                            // what would be refused anyway is not asked about.
                            let exists = std::fs::symlink_metadata(&path).is_ok();
                            if exists && self.save_check(&path, true).is_ok() {
                                self.mode = Mode::Confirm(Confirm::SaveOver(path));
                            } else {
                                self.save_to(path);
                            }
                        } else {
                            self.set_status(format!("Not saved: {} is not a .{FILE_EXTENSION} file", typed.display()));
                        }
                    }
                    PromptKind::Export => {
                        let path = self.typed_path(&with_extension(&text, "wav").to_string_lossy());
                        // What would be refused anyway is not asked about.
                        // A MIDI file has a limit of its own, not a WAV file's.
                        let too_long = if crate::smf::is_midi_path(&path) {
                            self.export_loops > crate::smf::MAX_LOOPS
                        } else {
                            render::check_length(&self.project, &self.export_options(), self.export_format).is_err()
                        };
                        let refused = self.check_destination(&path).is_err() || too_long;
                        if std::fs::symlink_metadata(&path).is_err() {
                            // A file another program puts there meanwhile is
                            // kept: the export takes the next free name.
                            self.export_new(&path);
                        } else if refused {
                            self.export_to(&path);
                        } else {
                            self.mode = Mode::Confirm(Confirm::ExportOver(path));
                        }
                    }
                    PromptKind::Rename => self.rename_track(&text),
                    PromptKind::SaveSound => match self.sound_path(&text) {
                        Ok(path) if std::fs::symlink_metadata(&path).is_ok() => {
                            self.mode = Mode::Confirm(Confirm::SoundOver(path));
                        }
                        Ok(path) => self.save_sound(&path),
                        Err(e) => self.set_status(format!("Not saved: {e}")),
                    },
                    PromptKind::LoadSound => match self.sound_path(&text) {
                        Ok(path) => self.load_sound(&path),
                        Err(e) => self.set_status(format!("Not loaded: {e}")),
                    },
                    PromptKind::LoadSample => {
                        let synth =
                            self.project.tracks.get(self.track).is_some_and(|t| t.kind == InstrumentKind::Synth);
                        let done = if crate::sfz::is_sfz(&text) && !synth {
                            self.import_sfz(self.track, &text)
                        } else {
                            self.load_sample(self.track, &text)
                        };
                        if let Err(e) = done {
                            self.set_status(e);
                        }
                    }
                    PromptKind::Slice => {
                        if let Err(e) = self.slice_sample(self.track, &text) {
                            self.set_status(e);
                        }
                    }
                    PromptKind::PlaceClip => {
                        if let Err(e) = self.place_clip(self.track, &text) {
                            self.set_status(e);
                        }
                    }
                    PromptKind::ClipStretch | PromptKind::ClipTranspose | PromptKind::ClipTune => {
                        if let Err(e) = self.rework_clip(kind, &text) {
                            self.set_status(format!("Cannot do that: {e}"));
                        }
                    }
                    PromptKind::Marker => self.set_marker(&text),
                    PromptKind::Scale => self.set_scale(&text),
                    PromptKind::Style(role) => self.set_style(role, &text),
                    PromptKind::Channel => self.set_channel(&text),
                    PromptKind::RenameGroup => self.rename_group(&text),
                }
                return;
            }
            Key::Backspace => {
                if let Some((i, _)) = text[..at].char_indices().next_back() {
                    text.remove(i);
                }
            }
            // The character with the marks on it goes as one.
            Key::Delete if back > 0 => {
                let gone = 1 + text[at..].chars().skip(1).take_while(|&c| screen::char_width(c) == 0).count();
                let end = cursor_byte(&text, back - gone);
                text.replace_range(at..end, "");
                self.prompt_back = back - gone;
            }
            Key::Home => self.prompt_back = text.chars().count(),
            Key::End => self.prompt_back = 0,
            // The cursor steps over a letter with its marks, never onto one.
            Key::Left if kind != PromptKind::Export => {
                let marks = text[..at].chars().rev().take_while(|&c| screen::char_width(c) == 0).count();
                self.prompt_back = (back + marks + 1).min(text.chars().count());
            }
            Key::Right if kind != PromptKind::Export => {
                let marks = text[at..].chars().skip(1).take_while(|&c| screen::char_width(c) == 0).count();
                self.prompt_back = back.saturating_sub(1 + marks);
            }
            Key::Tab if kind == PromptKind::Export => {
                let i = SampleFormat::ALL.iter().position(|f| *f == self.export_format).unwrap_or(0);
                self.export_format = SampleFormat::ALL[(i + 1) % SampleFormat::ALL.len()];
            }
            Key::Left | Key::Right if kind == PromptKind::Export => {
                // Only the sources there are: an empty song or a missing
                // loop would play pattern A, as the Pattern choice does.
                let order: Vec<Source> = [Source::Song, Source::Pattern(0), Source::Region]
                    .into_iter()
                    .filter(|&s| render::resolve(&self.project, s) == s)
                    .collect();
                let resolved = match render::resolve(&self.project, self.export_source) {
                    Source::Pattern(_) => Source::Pattern(0),
                    s => s,
                };
                let current = order.iter().position(|&s| s == resolved).unwrap_or(0);
                let d = if key == Key::Right { 1 } else { order.len() - 1 };
                self.export_source = order[(current + d) % order.len()];
            }
            Key::Up if kind == PromptKind::Export => self.export_loops = (self.export_loops + 1).min(64),
            Key::Down if kind == PromptKind::Export => self.export_loops = (self.export_loops - 1).max(1),
            Key::Char(c) if text.len() + c.len_utf8() <= MAX_PROMPT => text.insert(at, c),
            Key::Char(_) => self.set_status(format!("A prompt takes at most {MAX_PROMPT} bytes")),
            _ => {}
        }
        self.mode = Mode::Prompt(kind, text);
    }

    /// Text pasted in one piece goes into an open prompt at its cursor,
    /// without its line breaks; elsewhere it does nothing, so pasted text
    /// never runs as keys.
    pub fn paste(&mut self, pasted: &str, cut_before: bool) {
        if self.hidden.get() {
            return;
        }
        let Mode::Prompt(_, text) = &mut self.mode else {
            self.set_status("Pasting works in a text prompt only");
            return;
        };
        let at = cursor_byte(text, self.prompt_back);
        let mut add: String = pasted.chars().filter(|c| !c.is_control()).collect();
        let room = MAX_PROMPT - text.len().min(MAX_PROMPT);
        let cut = add.len() > room;
        if cut {
            let end = (0..=room).rev().find(|&i| add.is_char_boundary(i)).unwrap_or(0);
            add.truncate(end);
        }
        text.insert_str(at, &add);
        self.paste_cut = cut || cut_before;
        if cut {
            self.set_status(format!("Pasted text cut: a prompt takes at most {MAX_PROMPT} bytes"));
        } else if cut_before {
            self.set_status(format!("Pasted text cut: a paste is read up to {} bytes", term::MAX_PASTE));
        }
    }

    /// How many rows the settings page's current tab has.
    fn settings_rows(&self) -> usize {
        match self.settings_page.tab {
            SettingsTab::Keys => Action::ALL.len(),
            SettingsTab::Colours => 1 + Role::ALL.len(),
            SettingsTab::Options => OPTIONS.len(),
        }
    }

    fn settings_move(&mut self, by: isize) {
        let last = self.settings_rows() - 1;
        let c = &mut self.settings_page.cursor[self.settings_page.tab as usize];
        *c = c.saturating_add_signed(by).min(last);
    }

    /// The settings page: arrows, Enter, Del, `r` and Esc always work there
    /// and come first, so no binding can lock the page; other keys work as
    /// the settings and quit keys or the cursor's own keys.
    fn key_settings(&mut self, key: Key) {
        enum Op {
            Move(isize),
            Tab(bool),
            Enter,
            Remove,
            Reset,
        }
        let page = &mut self.settings_page;
        if page.capture {
            page.capture = false;
            if key == Key::Esc {
                self.set_status("No key added");
            } else {
                let a = actions_by_context()[page.cursor[0]];
                self.settings_add_key(a, key);
            }
            return;
        }
        let fixed = match key {
            Key::Esc => {
                self.close_settings();
                return;
            }
            Key::Up => Some(Op::Move(-1)),
            Key::Down => Some(Op::Move(1)),
            Key::PageUp => Some(Op::Move(-10)),
            Key::PageDown => Some(Op::Move(10)),
            Key::Home => Some(Op::Move(isize::MIN / 2)),
            Key::End => Some(Op::Move(isize::MAX / 2)),
            Key::Left | Key::BackTab => Some(Op::Tab(false)),
            Key::Right | Key::Tab => Some(Op::Tab(true)),
            Key::Enter => Some(Op::Enter),
            Key::Delete | Key::Backspace => Some(Op::Remove),
            Key::Char('r') => Some(Op::Reset),
            _ => None,
        };
        let op = match fixed {
            Some(op) => op,
            None if self.keys.is(Action::Quit, key) || self.keys.is(Action::Settings, key) => {
                self.close_settings();
                return;
            }
            None => match self.keys.action(&[Context::Nav], key) {
                Some(Action::Up) => Op::Move(-1),
                Some(Action::Down) => Op::Move(1),
                Some(Action::First) => Op::Move(isize::MIN / 2),
                Some(Action::Last) => Op::Move(isize::MAX / 2),
                Some(Action::Left) => Op::Tab(false),
                Some(Action::Right) => Op::Tab(true),
                Some(Action::Enter) => Op::Enter,
                Some(Action::Clear) => Op::Remove,
                _ => return,
            },
        };
        let tabs = SettingsTab::ALL.len();
        let tab = self.settings_page.tab as usize;
        match op {
            Op::Move(by) => self.settings_move(by),
            Op::Tab(next) => {
                let to = if next { tab + 1 } else { tab + tabs - 1 };
                self.settings_page.tab = SettingsTab::ALL[to % tabs];
            }
            Op::Enter => self.settings_enter(),
            Op::Remove => self.settings_remove(),
            Op::Reset => self.settings_reset(),
        }
    }

    fn settings_enter(&mut self) {
        let row = self.settings_page.cursor[self.settings_page.tab as usize];
        match self.settings_page.tab {
            SettingsTab::Keys => self.settings_page.capture = true,
            SettingsTab::Colours if row == 0 => {
                let i = theme_mod::BUILT_IN.iter().position(|&b| b == self.theme_base).unwrap_or(0);
                self.set_theme_base(theme_mod::BUILT_IN[(i + 1) % theme_mod::BUILT_IN.len()]);
            }
            SettingsTab::Colours => {
                let role = Role::ALL[row - 1];
                let text = theme_mod::style_name(self.theme.get(role));
                self.mode = Mode::Prompt(PromptKind::Style(role), text);
            }
            SettingsTab::Options => {
                let next = (self.settings().option(row) + 1) % OPTIONS[row].1.len();
                self.set_option(row, next);
            }
        }
    }

    /// Gives action `a` the key `key` as well, unless it would clash.
    fn settings_add_key(&mut self, a: Action, key: Key) {
        let mut list = self.keys.keys(a).to_vec();
        if list.contains(&key) {
            self.set_status(format!("{} is already a key of {}", crate::keymap::key_label(key), a.id()));
            return;
        }
        if list.len() >= crate::keymap::MAX_KEYS {
            self.set_status(format!("Not changed: {} has {} keys, the most it can", a.id(), crate::keymap::MAX_KEYS));
            return;
        }
        // Some terminals send a key the settings file has no name for
        // (Ctrl+M is Enter there, for one); it could not be saved.
        if crate::keymap::parse_key(&crate::keymap::key_name(key)) != Ok(key) {
            self.set_status(format!(
                "Not changed: {} cannot be written in the settings file",
                crate::keymap::key_label(key)
            ));
            return;
        }
        list.push(key);
        self.settings_bind(a, list);
    }

    /// Gives `a` exactly `keys`, if no key then starts two actions at once.
    fn settings_bind(&mut self, a: Action, keys: Vec<Key>) {
        let mut map = self.keys.clone();
        map.bind(a, keys);
        if let Err(e) = map.check() {
            self.set_status(format!("Not changed: {e}"));
            return;
        }
        self.keys = map;
        self.settings_changed = true;
        self.set_status(format!("{}: {}", a.id(), self.keys.all_labels(a)));
    }

    fn settings_remove(&mut self) {
        let row = self.settings_page.cursor[self.settings_page.tab as usize];
        match self.settings_page.tab {
            SettingsTab::Keys => {
                let a = actions_by_context()[row];
                let mut list = self.keys.keys(a).to_vec();
                if list.is_empty() {
                    self.set_status(format!("{} has no key", a.id()));
                    return;
                }
                // Without a key, this page could not be opened again, or
                // TINVO not be quit.
                if list.len() == 1 && matches!(a, Action::Settings | Action::Quit) {
                    self.set_status(format!("{} keeps at least one key", a.id()));
                    return;
                }
                list.pop();
                self.settings_bind(a, list);
            }
            _ => self.settings_reset(),
        }
    }

    /// Puts the setting under the cursor back to its default.
    fn settings_reset(&mut self) {
        let row = self.settings_page.cursor[self.settings_page.tab as usize];
        match self.settings_page.tab {
            SettingsTab::Keys => {
                let a = actions_by_context()[row];
                self.settings_bind(a, a.defaults().to_vec());
            }
            SettingsTab::Colours if row == 0 => self.set_theme_base(theme_mod::BUILT_IN[0]),
            SettingsTab::Colours => {
                let role = Role::ALL[row - 1];
                let base = Theme::built_in(self.theme_base).unwrap_or_default();
                self.set_role(role, base.get(role));
            }
            SettingsTab::Options => self.set_option(row, 0),
        }
    }

    fn set_theme_base(&mut self, base: &'static str) {
        let mut s = self.settings();
        s.set_base(base);
        self.theme_base = s.base;
        self.theme = s.theme;
        self.settings_changed = true;
        self.set_status(format!("Colours start from the {base} theme"));
    }

    fn set_role(&mut self, role: Role, style: Style) {
        self.theme.set(role, style);
        self.settings_changed = true;
        self.set_status(format!("{}: {}", role.id(), theme_mod::style_name(style)));
    }

    fn set_style(&mut self, role: Role, text: &str) {
        match theme_mod::parse_style(text) {
            Ok(style) => self.set_role(role, style),
            Err(e) => self.set_status(format!("Not changed: {e}")),
        }
    }

    /// Gives option `i` of [`OPTIONS`] its value `value`.
    fn set_option(&mut self, i: usize, value: usize) {
        if i == 0 {
            self.set_mouse(value == 0);
            return;
        }
        let mut s = self.settings();
        s.set_option(i, value);
        if s.recording != self.recording {
            self.recording = s.recording;
            self.settings_changed = true;
        }
        if s.midi_out != self.midi_out {
            if s.midi_out.clock != self.midi_out.clock {
                self.send(Command::SetMidiClock(s.midi_out.clock));
            }
            self.midi_out = s.midi_out;
            self.settings_changed = true;
        }
        if s.metronome != self.metronome_option {
            self.metronome_option = s.metronome;
            self.settings_changed = true;
        }
        let (name, values, _) = OPTIONS[i];
        if name == "metronome" {
            // Also over what the key set for this session.
            self.set_metronome(s.metronome);
        }
        self.set_status(format!("{name} = {}", values[s.option(i)]));
    }

    /// Has the metronome click when `when` says, for this session.
    fn set_metronome(&mut self, when: Metronome) {
        self.metronome = when;
        self.send(Command::SetMetronome(when));
    }

    /// Turns the metronome on, or back to what the settings say (off, when
    /// they have it on).
    fn toggle_metronome(&mut self) {
        let when = match (self.metronome, self.metronome_option) {
            (Metronome::On, Metronome::On) => Metronome::Off,
            (Metronome::On, option) => option,
            _ => Metronome::On,
        };
        self.set_metronome(when);
        self.set_status(match when {
            Metronome::Off => "Metronome off",
            Metronome::Recording => "Metronome only while recording",
            Metronome::On => "Metronome on",
        });
    }

    fn set_mouse(&mut self, on: bool) {
        if self.mouse != on {
            self.mouse = on;
            self.mouse_request = Some(on);
            self.settings_changed = true;
        }
        self.set_status(if on { "The mouse works in the editor" } else { "The terminal keeps the mouse" });
    }

    /// Leaves the settings page, writing what it changed to the settings
    /// file.
    fn close_settings(&mut self) {
        self.mode = Mode::Normal;
        self.settings_page.capture = false;
        if !self.settings_changed {
            return;
        }
        match self.write_settings() {
            Ok(msg) => {
                self.settings_changed = false;
                self.set_status(msg);
            }
            Err(e) => self.set_status(format!("Settings not saved (they apply until TINVO quits): {e}")),
        }
    }

    /// Writes what the settings page changed into the settings file, keeping
    /// its comments, the lines that did not change and whatever another
    /// session saved there meanwhile, which this session then takes up too.
    fn write_settings(&mut self) -> Result<String, String> {
        let Some(path) = self.settings_path.clone() else {
            return Ok("Settings apply until TINVO quits: there is no settings folder (no APPDATA or HOME)".into());
        };
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let _lock = lock_settings(&path)?;
        let old = match crate::fsutil::read_text(&path, settings_mod::MAX_FILE_BYTES) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        let theirs = settings_mod::parse(&old)
            .map_err(|e| format!("the settings file has a mistake ({e}); it was not changed"))?;
        // Held from the reading above to the writing below: unchecked, a save
        // another session made in between would be lost.
        let ours = self.settings();
        let merged = settings_mod::merge(&self.settings_saved, &ours, &theirs);
        merged.keys.check().map_err(|e| format!("another session changed the settings file, and with it {e}"))?;
        let text = settings_mod::update_text(&old, &merged)?;
        crate::fsutil::write_atomic(&path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))?;
        let also = if merged == ours { "" } else { ", with what another session saved there" };
        if merged.mouse != self.mouse {
            self.mouse_request = Some(merged.mouse);
        }
        if merged.midi_out.clock != self.midi_out.clock {
            self.send(Command::SetMidiClock(merged.midi_out.clock));
        }
        if merged.metronome != self.metronome_option {
            self.metronome_option = merged.metronome;
            self.set_metronome(merged.metronome);
        }
        self.settings_saved = merged.clone();
        (self.keys, self.theme, self.theme_base, self.mouse) = (merged.keys, merged.theme, merged.base, merged.mouse);
        (self.recording, self.midi_out) = (merged.recording, merged.midi_out);
        Ok(format!("Settings saved to {}{also}", path.display()))
    }

    /// Sends the selected track to the group after its own, or from the
    /// last group back to the master. With no group yet, it makes one.
    fn next_group(&mut self) {
        let count = self.project.groups.len() as u8;
        if count == 0 {
            self.new_group();
            return;
        }
        let next = match self.project.tracks[self.track].group {
            None => Some(0),
            Some(g) if g + 1 < count => Some(g + 1),
            Some(_) => None,
        };
        self.edit(Edit::SetTrackGroup { track: self.track as u8, group: next });
        self.group_status();
    }

    /// A new group, after the others, for the selected track.
    fn new_group(&mut self) {
        let count = self.project.groups.len();
        if count >= MAX_GROUPS {
            self.set_status(format!("A project has at most {MAX_GROUPS} groups"));
            return;
        }
        let (track, group) = (self.track as u8, count as u8);
        self.edit_group(vec![Edit::InsertGroup(group), Edit::SetTrackGroup { track, group: Some(group) }], "add group");
        self.group_status();
    }

    /// Says where the selected track goes.
    fn group_status(&mut self) {
        let t = &self.project.tracks[self.track];
        let status = match t.group {
            Some(g) => format!(
                "{} goes to {} ({}: next)",
                t.name,
                self.project.groups[usize::from(g)].name,
                self.k(Action::TrackGroup)
            ),
            None => format!("{} goes to the master", t.name),
        };
        self.set_status(status);
    }

    fn no_group(&mut self) {
        let status = format!(
            "{} goes to the master, not a group ({} sends it to one)",
            self.project.tracks[self.track].name,
            self.k(Action::TrackGroup)
        );
        self.set_status(status);
    }

    fn inserts_page_status(&self) -> String {
        let name = self.chain_name(self.insert_chain());
        format!(
            "Insert effects ({}) of {name}: {} chain, {} effect, {} plugin, {} move",
            self.next_page_hint(Page::Inserts),
            self.k(Action::InsertChain),
            self.keys.labels(&[Action::PrevEffect, Action::NextEffect]),
            self.k(Action::Plugins),
            self.keys.labels(&[Action::EffectEarlier, Action::EffectLater]),
        )
    }

    /// The page `f` goes to from `page`: the arpeggiator's and the group's
    /// only when the selected track has one.
    fn page_after(&self, page: Page) -> Page {
        match page {
            Page::Instrument => Page::Strip,
            Page::Strip if self.project.tracks.get(self.track).is_some_and(|t| arp::plays(t.kind)) => Page::Arp,
            Page::Strip | Page::Arp if self.track_group().is_some() => Page::Group,
            Page::Strip | Page::Arp | Page::Group => Page::Mix,
            Page::Mix | Page::Plugin => Page::Inserts,
            Page::Inserts => Page::Instrument,
        }
    }

    /// What a page's message says `f` does there, from the same order
    /// `f` follows.
    fn next_page_hint(&self, page: Page) -> String {
        let name = match self.page_after(page) {
            Page::Instrument => "instrument",
            Page::Strip => "channel strip",
            Page::Arp => "arpeggiator",
            Page::Group => "group",
            Page::Mix => "buses and master",
            Page::Inserts => "insert effects",
            Page::Plugin => "plugin",
        };
        format!("{}: {name}", self.k(Action::Page))
    }

    /// A track kind as the editor shows it: a plugin by its name.
    fn kind_label(&self, kind: InstrumentKind) -> String {
        kind.plugin().map_or_else(|| kind.label().to_string(), |r| self.plugins.name(r))
    }

    /// An effect kind as the editor shows it: a plugin by its name.
    fn effect_label(&self, kind: EffectKind) -> String {
        kind.plugin().map_or_else(|| kind.label().to_string(), |r| self.plugins.name(r))
    }

    /// Where a plugin plays, in words.
    fn place_text(&self, place: PluginPlace) -> String {
        match place {
            PluginPlace::Track(t) => self.chain_name(ChainId::Track(t)),
            PluginPlace::Slot(chain, slot) => format!("{} slot {}", self.chain_name(chain), slot + 1),
        }
    }

    /// Notes what could not play, for the plugin list and the status line.
    fn plugin_problem(&mut self, line: String) {
        self.set_status(line.clone());
        self.plugins.add_problem(line);
    }

    /// Gives the engine an instance for the plugin `place` holds: the one
    /// made ready for it, or a new one starting from the state the project
    /// keeps for it (at its defaults, said, if it cannot load that).
    /// Without an engine or a catalog there is nothing to do yet.
    fn attach_place(&mut self, place: PluginPlace, plugin: PluginRef) {
        if self.link.is_none() {
            return;
        }
        let (made, unloaded) = match self.ready.take() {
            Some((r, i)) if r == plugin => (Ok(i), None),
            _ if self.plugins.catalog().is_none() => return,
            _ => {
                let state = self.project.plugin_state(place).cloned();
                match self.plugins.make(plugin, place.role(), self.sample_rate, state.as_deref()) {
                    Err(e) if state.is_some() => {
                        (self.plugins.make(plugin, place.role(), self.sample_rate, None), Some(e))
                    }
                    made => (made, None),
                }
            }
        };
        match made {
            Ok(i) => {
                self.live.retain(|l| l.place != place);
                // Not saved over: the state is kept for a version of the
                // plugin that can load it.
                if let Some(e) = &unloaded {
                    let (at, name) = (self.place_text(place), self.plugins.name(plugin));
                    self.plugin_problem(format!("{at}: {name} plays at its defaults: it {e}; that state is kept"));
                }
                self.live.push(Live { place, handle: i.handle(), saves: unloaded.is_none(), sent: 0 });
                // The window of the instance it replaces goes with it.
                self.close_stray_windows();
                self.send(match place {
                    PluginPlace::Track(track) => Command::SetPlugin { track, instance: Box::new(i) },
                    PluginPlace::Slot(chain, slot) => Command::SetSlotPlugin { chain, slot, instance: Box::new(i) },
                });
                let ours = |c: &(PluginPlace, PluginRef, u32, f64)| c.0 == place && c.1 == plugin;
                let (carried, others) = std::mem::take(&mut self.carried).into_iter().partition(ours);
                self.carried = others;
                for (_, _, id, value) in carried {
                    self.send_plugin_param(place, plugin, id, value);
                }
            }
            Err(e) => {
                self.carried.retain(|c| c.0 != place);
                let line = format!("{}: {} cannot load: {e}", self.place_text(place), self.plugins.name(plugin));
                self.plugin_problem(line);
            }
        }
    }

    /// Gives the engine an instance for the plugin place an applied edit
    /// made, whether the user, undo or redo made it.
    fn attach_edit(&mut self, applied: Edit) {
        let (place, plugin) = match applied {
            Edit::AddTrack(InstrumentKind::Plugin(r)) => {
                (PluginPlace::Track(self.project.tracks.len().saturating_sub(1) as u8), r)
            }
            Edit::InsertTrack { index, kind: InstrumentKind::Plugin(r) } => (PluginPlace::Track(index), r),
            Edit::SetSlot { chain, slot, kind: Some(EffectKind::Plugin(r)) } => (PluginPlace::Slot(chain, slot), r),
            _ => return,
        };
        match &mut self.created {
            Some(created) => created.push((place, plugin)),
            None => self.attach_place(place, plugin),
        }
    }

    /// Gives a new engine, or the one playing when the catalog comes, an
    /// instance for every plugin place, and says what could not play.
    fn attach_all(&mut self) {
        if self.link.is_none() || self.plugins.catalog().is_none() {
            return;
        }
        self.plugins.clear_problems();
        for (place, plugin) in self.project.plugin_places() {
            self.attach_place(place, plugin);
        }
        // For a place that has another plugin now, or none.
        self.carried.clear();
        self.summarize_problems();
    }

    /// With the catalog come: instances for the engine playing, or without
    /// one, the plugins it lacks named.
    fn catalog_arrived(&mut self) {
        if self.link.is_some() { self.attach_all() } else { self.report_missing() }
    }

    /// Without an engine to play them: names the plugins the catalog lacks.
    fn report_missing(&mut self) {
        self.plugins.clear_problems();
        let left = self.plugins.catalog().map_or(0, |c| c.left);
        let more = match left {
            0 => String::new(),
            n => format!(" (the scan left {n} files for next time)"),
        };
        for (place, plugin) in self.project.plugin_places() {
            if self.plugins.info(plugin).is_none() {
                let line = format!("{}: {} is not in the plugin catalog{more}", self.place_text(place), plugin.id());
                self.plugins.add_problem(line);
            }
        }
        self.summarize_problems();
    }

    fn summarize_problems(&mut self) {
        let problems = self.plugins.problems();
        if let Some(first) = problems.first() {
            let msg = match problems.len() {
                1 => format!("{first} ({} lists plugins)", self.k(Action::Plugins)),
                n => format!("{n} plugins cannot play, e.g. {first} ({} lists them)", self.k(Action::Plugins)),
            };
            self.set_status(msg);
        }
    }

    /// Takes the scan's catalog when it comes, and serves what the
    /// instances ask for: a restart (lent by the engine, restarted here,
    /// given back) or, after a failure, one restart.
    fn tick_plugins(&mut self) {
        match self.plugins.poll_scan() {
            Some(Ok(_)) => self.catalog_arrived(),
            Some(Err(e)) if !self.project.plugin_places().is_empty() => {
                self.plugin_problem(format!("Plugins cannot play: {e}"));
            }
            _ => {}
        }
        self.bring_home();
        let requests = self.plugins.poll();
        self.serve_plugins(requests);
        let live = &self.live;
        self.pending.retain(|p| live.iter().any(|l| l.handle.token() == p.token && l.handle.delivered() < p.serial));
        let settled = |l: &Live| !l.saves || !l.handle.is_alive() || l.handle.delivered() >= l.sent;
        if self.unsettled && self.carried.is_empty() && self.live.iter().all(settled) {
            self.unsettled = false;
            self.touch();
        }
        let late = self.link.as_ref().is_some_and(|l| l.shared.latency_over.load(Ordering::Relaxed));
        if late && !self.late {
            self.plugin_problem(
                "The plugins on one path come later together than the 500 ms TINVO makes up for: that path is heard early"
                    .into(),
            );
        }
        self.late = late;
        // An instance gone some other way, a restart it did not survive.
        self.close_stray_windows();
    }

    /// Closes the windows of the instances the engine no longer plays for
    /// a place: replaced, removed, or gone.
    fn close_stray_windows(&mut self) {
        if !self.plugins.any_window() {
            return;
        }
        // One given up on plays no more, and the panel no longer reaches it.
        let playing = |l: &&Live| l.handle.is_alive() && !self.plugins.given_up(l.handle.token());
        let keep: Vec<u64> = self.live.iter().filter(playing).map(|l| l.handle.token()).collect();
        self.plugins.close_windows_but(|t| keep.contains(&t));
    }

    /// Before the instances of the engine going are destroyed: a change of
    /// state they made that no poll has reported yet (a knob turned in a
    /// plugin's window just before, say) is still an unsaved change. Read
    /// from their handles, since polling would destroy those that came home
    /// first.
    fn keep_leaving_changes(&mut self) {
        let dirty = self.live.iter().filter(|l| l.saves).fold(false, |d, l| l.handle.take_state_dirty() | d);
        if dirty {
            self.touch();
        }
    }

    /// Saves the state of `instance`, about to be destroyed here, into the
    /// project for the place it plays: a change the project lacks is an
    /// unsaved one. One that cannot save keeps the state it had.
    fn keep_state_of(&mut self, instance: &Instance) {
        let token = instance.token();
        let Some(place) = self.live.iter().find(|l| l.saves && l.handle.token() == token).map(|l| l.place) else {
            return;
        };
        let Ok(state) = instance.save_state() else { return };
        if state.as_deref() != self.project.plugin_state(place).map(|s| &s[..]) {
            self.project.set_plugin_state(place, state.map(Into::into));
            self.trim_states();
            self.touch();
        }
    }

    /// Destroys the instances that came home from an engine dropped on
    /// another thread, once the states of those still playing for a place
    /// are saved: the device thread drops its engine before the editor
    /// learns that the device is lost ([`App::audio_failed`]).
    fn bring_home(&mut self) {
        let home = self.plugins.take_home();
        if !home.is_empty() {
            self.keep_leaving_changes();
            self.sync_states();
        }
    }

    /// The plugin whose window the panel's page opens, and where it plays:
    /// the one whose parameters it shows, or on the inserts page the
    /// selected slot's.
    fn window_plugin(&self) -> Option<(PluginPlace, PluginRef)> {
        if self.page != Page::Inserts {
            return self.panel_plugin();
        }
        if !self.page_params().contains(&self.param) {
            return None;
        }
        let (chain, slot, _) = slot_of_param(self.param, self.track as u8)?;
        Some((PluginPlace::Slot(chain, slot), self.slot_data(chain, slot)?.kind.plugin()?))
    }

    /// Opens the window of the plugin the panel's page is on, or closes it
    /// if it is open.
    fn toggle_plugin_window(&mut self) {
        let Some((place, plugin)) = self.window_plugin() else {
            let k = self.k(Action::PluginWindow);
            let status = format!(
                "{k} opens a plugin's window from a plugin track's instrument page, a plugin's page or its slot on the inserts page"
            );
            return self.set_status(status);
        };
        let name = self.plugins.name(plugin);
        let Some(handle) = self.live_at(place, plugin).map(|l| l.handle.clone()) else {
            return self.set_status(format!("{name} is not playing: its window opens once it does"));
        };
        let token = handle.token();
        if self.plugins.window_open(token) {
            self.plugins.close_window(token);
            return self.set_status(format!("Closed {name}'s window"));
        }
        let title = format!("{name} · {} · TINVO", self.place_text(place));
        let status = match self.plugins.open_window(handle, &title) {
            Ok(_) => format!("{name}'s window is open ({} closes it)", self.k(Action::PluginWindow)),
            Err(e) => format!("{name}'s window did not open: {e}"),
        };
        self.set_status(status);
    }

    /// " · window open" while the window of `plugin` at `place` is, for
    /// the panel's title.
    fn window_mark(&self, place: PluginPlace, plugin: PluginRef) -> &'static str {
        match self.live_at(place, plugin) {
            Some(l) if self.plugins.window_open(l.handle.token()) => " · window open",
            _ => "",
        }
    }

    /// Removes the lanes on each plugin parameter in `cleared` (an
    /// instance's token, the parameter's id and whether everything about
    /// it was cleared) as one undo step. One cleared of everything may be
    /// another parameter from now on, so the values the history would send
    /// it go too.
    fn clear_lanes(&mut self, cleared: &[(u64, u32, bool)]) {
        let mut edits = Vec::new();
        let mut names = Vec::new();
        for &(token, id, all) in cleared {
            let Some(l) = self.live.iter().find(|l| l.handle.token() == token) else { continue };
            let Some(plugin) = self.plugins.plugin_of(token) else { continue };
            self.pending.retain(|p| p.token != token || p.id != id);
            self.carried.retain(|c| c.1 != plugin || c.2 != id);
            if all {
                // For every instance of the plugin: the history's places are
                // its own, not today's.
                let gone = |c: &mut Change| {
                    for m in [&mut c.meta_before, &mut c.meta_after] {
                        m.values.retain(|v| v.1 != plugin || v.2 != id);
                    }
                    if !c.param.is_some_and(|p| p.plugin == plugin && p.id == id) {
                        return true;
                    }
                    c.param = None;
                    // Kept if something is left to do or undo.
                    !(c.undo.is_empty() && c.redo.is_empty() && c.meta_before == c.meta_after)
                };
                self.undo.retain_mut(gone);
                self.redo.retain_mut(gone);
            }
            for (t, track) in self.project.tracks.iter().enumerate() {
                for (k, lane) in track.lanes.iter().enumerate() {
                    if lane.target.and_then(|x| x.plugin_param(t as u8)) == Some((l.place, plugin, id)) {
                        let e = Edit::SetLane { track: t as u8, lane: k as u8, target: None, ramp: false };
                        if !edits.contains(&e) {
                            edits.push(e);
                            names.push(format!("lane {} of {}", k + 1, track.name));
                        }
                    }
                }
            }
        }
        let Some(first) = names.first() else { return };
        let more = match names.len() {
            1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        let status =
            format!("A plugin let go of a parameter: removed {first}{more} ({} brings it back)", self.k(Action::Undo));
        self.edit_group(edits, "lanes a plugin let go of");
        self.set_status(status);
    }

    /// Serves what the instances asked for: one restart each, a failure
    /// first, for the instances of the engine playing, and a changed state
    /// marked unsaved; and restarts the instances the engine has lent out
    /// for it.
    fn serve_plugins(&mut self, requests: Vec<Request>) {
        let Some(link) = &mut self.link else { return };
        for token in link.take_gone() {
            self.plugins.forget(token);
        }
        let mut tokens: Vec<(u64, bool)> = Vec::new();
        let mut changed = false;
        let mut cleared = Vec::new();
        for request in requests {
            // A playing plugin's changed state is an unsaved change, saved
            // with the project.
            if let Request::StateDirty(token) = request {
                changed |= self.live.iter().any(|l| l.saves && l.handle.token() == token);
                continue;
            }
            if let Request::Cleared { token, id, flags } = request {
                if flags & (CLAP_PARAM_CLEAR_ALL | CLAP_PARAM_CLEAR_AUTOMATIONS) != 0 {
                    cleared.push((token, id, flags & CLAP_PARAM_CLEAR_ALL != 0));
                }
                continue;
            }
            let (Request::Restart(token) | Request::Failed(token)) = request else { continue };
            let failed = matches!(request, Request::Failed(_));
            match tokens.iter_mut().find(|t| t.0 == token) {
                Some(t) => t.1 |= failed,
                None => tokens.push((token, failed)),
            }
        }
        if changed {
            self.touch();
        }
        self.clear_lanes(&cleared);
        for (token, failed) in tokens {
            // Another engine's, or gone.
            let Some(plugin) = self.plugins.plugin_of(token) else { continue };
            if self.plugins.given_up(token) {
                continue;
            }
            let name = self.plugins.name(plugin);
            if failed {
                if !self.plugins.restart_after_failure(token) {
                    self.plugin_problem(format!("{name} failed again and stays silent"));
                    continue;
                }
                self.plugin_problem(format!("{name} failed while playing; restarting it"));
            }
            if self.plugins.lend(token) {
                self.send(Command::Lend(token));
            }
        }
        let lent = match &mut self.link {
            Some(link) => link.take_lent(),
            None => return,
        };
        for mut instance in lent {
            self.plugins.lent_back(instance.token());
            match instance.restart() {
                Ok(()) => self.send(Command::Return(instance)),
                Err(e) => {
                    let token = instance.token();
                    let name =
                        self.plugins.plugin_of(token).map_or_else(|| "A plugin".to_string(), |r| self.plugins.name(r));
                    self.keep_state_of(&instance);
                    // Destroyed here, with its slot left empty.
                    drop(instance);
                    self.plugins.forget(token);
                    self.plugin_problem(format!("{name} could not restart and stays silent: {e}"));
                }
            }
        }
    }

    /// Shows the plugin list for `target`.
    fn open_plugins(&mut self, target: PluginFor) {
        self.mode = Mode::Plugins(PluginPicker { target, cursor: 0 });
    }

    /// The plugin list's lines: the plugins that fit `target` (their ids),
    /// then what could not play.
    fn plugin_rows(&self, target: PluginFor) -> (Vec<String>, usize) {
        let ids: Vec<String> = self.plugins.choices(target.role()).iter().map(|p| p.id.clone()).collect();
        let n = ids.len();
        (ids, n + self.plugins.problems().len())
    }

    /// The folder of sounds, beside the settings file.
    fn sounds_dir(&self) -> Option<PathBuf> {
        Some(self.settings_path.as_deref()?.parent()?.join(sounds::FOLDER))
    }

    fn sound_path(&self, text: &str) -> Result<PathBuf, String> {
        sounds::path_for(text, self.sounds_dir().as_deref(), |p| self.typed_path(p))
    }

    fn open_sounds(&mut self) {
        // What the list says is about the sounds tried in it.
        self.status = None;
        let own = self.sounds_dir().map_or(Ok(Vec::new()), |d| sounds::list(&d));
        let mut sounds = own.unwrap_or_else(|e| {
            self.set_status(format!("Cannot list your sounds: {e}"));
            Vec::new()
        });
        sounds.extend(sounds::factory());
        // On the last one used, or the first, to go on trying from there.
        let last = self.last_sound.as_ref().and_then(|l| sounds.iter().position(|e| e.source == *l));
        self.mode = Mode::Sounds(SoundPicker {
            cursor: SOUND_ROWS + last.unwrap_or(0),
            sounds,
            loaded: None,
            top: Cell::new(None),
        });
    }

    fn key_sounds(&mut self, p: SoundPicker, key: Key) {
        if self.closes_list(key, Action::Sounds) {
            self.mode = Mode::Normal;
            return;
        }
        if self.keys.is(Action::Play, key) {
            return self.toggle_play();
        }
        let a = self.keys.action(&[Context::Nav], key);
        self.sounds_action(p, a);
    }

    fn sounds_action(&mut self, mut p: SoundPicker, a: Option<Action>) {
        let last = SOUND_ROWS + p.sounds.len() - 1;
        let starts_group = |&i: &usize| {
            let at = |i: usize| i.checked_sub(SOUND_ROWS).map(|i| p.sounds[i].group());
            i >= SOUND_ROWS && at(i) != at(i - 1)
        };
        match a {
            Some(Action::Up) => p.cursor = p.cursor.saturating_sub(1),
            Some(Action::Down) => p.cursor = (p.cursor + 1).min(last),
            Some(Action::Left) => p.cursor = (0..p.cursor).rev().find(starts_group).unwrap_or(0),
            Some(Action::Right) => p.cursor = (p.cursor + 1..=last).find(starts_group).unwrap_or(last),
            Some(Action::First) => p.cursor = 0,
            Some(Action::Last) => p.cursor = last,
            Some(Action::Enter) => {
                if let Some(e) = p.cursor.checked_sub(SOUND_ROWS).and_then(|i| p.sounds.get(i)) {
                    // A key held down or a second click plays it again: only
                    // a change since then makes putting it on again a step.
                    let on = p.loaded == Some(p.cursor) && self.undo.back().is_some_and(|c| c.what == LOAD_SOUND);
                    // The list stays, to try the next one.
                    if on || self.put_sound(&e.source, sample_mod::PROJECT_FRAMES) {
                        p.loaded = Some(p.cursor);
                        // Heard at once, on the track's own notes if it has any.
                        if !self.playing {
                            let steps = &self.project.tracks[self.track].steps[self.pattern];
                            let mut heard = steps.iter().take(self.pattern_len()).flatten();
                            self.audition(heard.next().copied().unwrap_or(self.brushes[self.track]));
                        }
                    }
                } else {
                    self.mode = if p.cursor == 0 {
                        let name = &self.project.tracks[self.track].name;
                        Mode::Prompt(PromptKind::SaveSound, sounds::file_name(name))
                    } else {
                        Mode::Prompt(PromptKind::LoadSound, String::new())
                    };
                    return;
                }
            }
            _ => {}
        }
        self.mode = Mode::Sounds(p);
    }

    /// Saves the selected track's sound to `path`.
    fn save_sound(&mut self, path: &Path) {
        let unsent = self.has_unsent();
        // What a plugin plays now, not what the project last had of it.
        let failed = self.sync_states();
        let name = self.project.tracks[self.track].name.clone();
        let sound = match self.project.sound(self.track as u8) {
            Ok(s) => s,
            Err(e) => return self.set_status(format!("Not saved: {e}")),
        };
        if let Some(dir) = path.parent().filter(|d| Some(*d) == self.sounds_dir().as_deref()) {
            if let Err(e) = std::fs::create_dir_all(dir) {
                return self.set_status(format!("Not saved: {}: {e}", crate::fsutil::shown(dir)));
            }
        }
        let shown = self.shown(path);
        self.set_status(match (sound.save(path), failed.first()) {
            (Err(e), _) => format!("Not saved: {e}"),
            (Ok(()), Some(f)) => format!("Saved the sound of {name} to {shown}, but {f}"),
            (Ok(()), None) if unsent => {
                format!(
                    "Saved the sound of {name} to {shown}, but a plugin had yet to get its last value: save it again"
                )
            }
            (Ok(()), None) => format!("Saved the sound of {name} to {shown}"),
        });
    }

    /// Puts the sound at `path` on the selected track.
    fn load_sound(&mut self, path: &Path) {
        self.load_sound_within(path, sample_mod::PROJECT_FRAMES);
    }

    /// [`App::load_sound`], the project's samples holding at most `budget`
    /// frames together.
    fn load_sound_within(&mut self, path: &Path, budget: usize) {
        self.put_sound(&sounds::Source::File(path.to_path_buf()), budget);
    }

    /// Puts a sound on the selected track, as one undo step, and says so in
    /// the status line: whether it did. A sample that does not load is named,
    /// and kept as a project keeps it.
    fn put_sound(&mut self, source: &sounds::Source, budget: usize) -> bool {
        let track = self.track;
        if self.take.is_some() || self.note_rec.is_some() || self.reworking.is_some() {
            self.set_status("A sound loads once the recording or the work on a clip is over");
            return false;
        }
        let sound = match source.load() {
            Ok(p) => p,
            Err(e) => {
                self.set_status(format!("Not loaded: {e}"));
                return false;
            }
        };
        let sound = &sound.tracks[0];
        // The states the edits would lose go into the history.
        self.sync_states();
        let (mut next, lost) = match self.project.with_sound(track as u8, sound) {
            Ok(n) => n,
            Err(e) => {
                self.set_status(format!("Not loaded: {e}"));
                return false;
            }
        };
        // A name a sound gave gives way to this one's.
        let name = &self.project.tracks[track].name;
        if self.sound_names.contains(name) {
            next.tracks[track].name.clone_from(&sound.name);
        }
        let named = next.tracks[track].name != *name;
        let (Ok(mut redo), Ok(back)) =
            (next.replace_track(track as u8), self.project.inverse(&Edit::RemoveTrack(track as u8)))
        else {
            return false;
        };
        let (read, failed) = self.load_sound_files(track, sound, budget);
        // Files loaded before and kept for the history count as well.
        if !self.samples_fit(&Meta::of(&next), budget) {
            self.prune_bank();
            self.set_status("Not loaded: with its samples the project would hold more than it may; load shorter ones");
            return false;
        }
        let undo = [Edit::RemoveTrack(track as u8)].into_iter().chain(back).collect();
        let (mut meta_before, meta_after) = (self.meta(), Meta::of(&next));
        let (mut brush, problems) = (self.brushes[track], self.plugins.problems().len());
        // A drum is itself at C4: at a synth's first note, two octaves
        // lower, a kick could not be heard.
        let was = self.project.tracks[track].kind;
        if was.is_drum() != sound.kind.is_drum() && brush.note == was.default_note() {
            brush.note = sound.kind.default_note();
        }
        self.apply_history(&redo, &meta_after, &mut meta_before);
        self.brushes[track] = brush;
        // Read at last, a file another track was missing plays there too.
        for i in (0..self.track_count()).filter(|&i| i != track) {
            if self.project.tracks[i].sample_paths().any(|p| read.iter().any(|r| r == p)) {
                self.send_sample(i);
            }
        }
        redo.extend(self.set_sound_values(track as u8, sound));
        self.touch();
        self.redo.clear();
        self.push_change(Change {
            undo,
            redo,
            meta_before,
            meta_after,
            what: LOAD_SOUND,
            key: None,
            at: Instant::now(),
            param: None,
        });
        self.last_sound = Some(source.clone());
        if named {
            self.sound_names.insert(sound.name.clone());
        }
        let mut status = format!("Loaded {} onto track {}", source.name(), track + 1);
        match lost {
            0 => {}
            1 => status.push_str(" · 1 lane or controller left out: it has no such parameter"),
            n => status.push_str(&format!(" · {n} lanes and controllers left out: it has no such parameters")),
        }
        // A file, or a plugin: its line is in the plugin list too.
        if let Some(e) = failed.first().or_else(|| self.plugins.problems().get(problems..)?.last()) {
            status.push_str(&format!(" · {e}"));
        }
        self.set_status(status);
        true
    }

    /// Gives the plugins of `sound`, just put on `track`, the values its lanes
    /// carry that no lane of the track holds; and the track's own lanes on
    /// plugins, where the sound has no value for them, the plugin's as their
    /// base. Returns the edits it made.
    fn set_sound_values(&mut self, track: u8, sound: &TrackData) -> Vec<Edit> {
        // Each lane on a plugin of the track's own: its number, target and base.
        let own = |t: &TrackData| -> Vec<(usize, LaneTarget, Option<f32>)> {
            let lanes = t.lanes.iter().enumerate().filter_map(|(k, l)| Some((k, l.target?, l.base)));
            lanes.filter(|(_, x, _)| !x.is_global() && x.plugin_param(track).is_some()).collect()
        };
        let held = own(&self.project.tracks[usize::from(track)]);
        for (_, x, value) in own(sound).into_iter().filter(|l| held.iter().all(|h| h.1 != l.1)) {
            let (Some((place, plugin, id)), Some(value)) = (x.plugin_param(track), value.map(f64::from)) else {
                continue;
            };
            if self.live_at(place, plugin).is_some() {
                self.send_plugin_param(place, plugin, id, value);
            } else if self.link.is_none() || self.plugins.catalog().is_none() {
                // Its instance is still to come.
                self.carried.push((place, plugin, id, value));
            }
        }
        let mut edits = Vec::new();
        for (k, x, _) in held.into_iter().filter(|h| h.2.is_none()) {
            let Some((place, plugin, id)) = x.plugin_param(track) else { continue };
            let stepped = self
                .live_at(place, plugin)
                .is_some_and(|l| l.handle.params().iter().any(|p| p.id == id && p.is_stepped()));
            let Some(v) = self.plugin_value(place, plugin, id).filter(|&v| lane_holds(stepped, v)) else { continue };
            edits.extend(self.apply_raw(Edit::SetLaneBase { track, lane: k as u8, value: Some(v as f32) }));
        }
        edits
    }

    /// Loads the files of `sound` that are not loaded yet, within what the
    /// project's other tracks than `track` leave of `budget` frames: those read, and why others
    /// did not load.
    fn load_sound_files(&mut self, track: usize, sound: &TrackData, budget: usize) -> (Vec<String>, Vec<String>) {
        let others = self.project.tracks.iter().enumerate().filter(|&(i, _)| i != track);
        let mut held: std::collections::BTreeSet<&str> = others.flat_map(|(_, t)| t.sample_paths()).collect();
        held.extend(sound.sample_paths().filter(|p| self.bank.contains_key(*p)));
        let frames: usize = held.iter().filter_map(|p| self.bank.get(*p)).map(|s| s.frames()).sum();
        let mut left = budget.saturating_sub(frames + self.clips_used());
        let (mut read, mut failed, mut tried) = (Vec::new(), Vec::new(), std::collections::HashSet::new());
        for p in sound.sample_paths() {
            if self.bank.contains_key(p) || !tried.insert(p) {
                continue;
            }
            match sample_mod::load_within(Path::new(p), left.min(sample_mod::MAX_FRAMES)) {
                Ok(s) => {
                    left -= s.frames();
                    self.bank.insert(p.to_string(), Arc::new(s));
                    read.push(p.to_string());
                }
                Err(e) => failed.push(e),
            }
        }
        (read, failed)
    }

    fn key_plugins(&mut self, p: PluginPicker, key: Key) {
        if self.closes_list(key, Action::Plugins) {
            self.mode = Mode::Normal;
            return;
        }
        let a = self.keys.action(&[Context::Nav], key);
        self.plugins_action(p, a);
    }

    fn plugins_action(&mut self, mut p: PluginPicker, a: Option<Action>) {
        let (ids, rows) = self.plugin_rows(p.target);
        // The list can shrink while it is open, as a new engine tries again.
        p.cursor = p.cursor.min(rows.saturating_sub(1));
        match a {
            Some(Action::Up) => p.cursor = p.cursor.saturating_sub(1),
            Some(Action::Down) => p.cursor = (p.cursor + 1).min(rows.saturating_sub(1)),
            Some(Action::First) => p.cursor = 0,
            Some(Action::Last) => p.cursor = rows.saturating_sub(1),
            Some(Action::Enter) => {
                if let Some(id) = ids.get(p.cursor) {
                    self.mode = Mode::Normal;
                    self.pick_plugin(p.target, id);
                    return;
                }
            }
            _ => {}
        }
        self.mode = Mode::Plugins(p);
    }

    /// Puts plugin `id` where `target` says: the instance is made first,
    /// so a plugin that cannot load changes nothing.
    fn pick_plugin(&mut self, target: PluginFor, id: &str) {
        let Some(plugin) = PluginRef::new(id) else {
            let max = crate::clap::MAX_REFS;
            return self.set_status(format!("Cannot use {id}: too many plugin ids in this session (at most {max})"));
        };
        let name = self.plugins.name(plugin);
        let kind = EffectKind::Plugin(plugin);
        // Picked again: a fresh instance in place, the slot's settings and
        // the plugin's state kept.
        let again = match target {
            PluginFor::Slot(chain, slot) if self.slot_data(chain, slot).map(|d| d.kind) == Some(kind) => {
                Some(PluginPlace::Slot(chain, slot))
            }
            _ => None,
        };
        if again.is_some() {
            self.sync_states();
        }
        let state = again.and_then(|place| self.project.plugin_state(place).cloned());
        // Made first, even with no engine to play it (at the rate the next
        // is likely to have), so one that cannot load changes nothing.
        match self.plugins.make(plugin, target.role(), self.sample_rate, state.as_deref()) {
            Ok(i) => self.ready = Some((plugin, i)),
            Err(e) => return self.plugin_problem(format!("{name} cannot load: {e}")),
        }
        if let PluginFor::Slot(chain, slot) = target {
            if again.is_some() {
                self.attach_place(PluginPlace::Slot(chain, slot), plugin);
                self.ready = None;
                return self.set_status(format!("{} slot {}: {name}, loaded again", self.chain_name(chain), slot + 1));
            }
        }
        match target {
            PluginFor::Track => {
                if self.edit(Edit::AddTrack(InstrumentKind::Plugin(plugin))) {
                    self.track = self.track_count() - 1;
                    self.set_status(format!("Added a {name} track"));
                }
            }
            PluginFor::Slot(chain, slot) => {
                if self.edit(Edit::SetSlot { chain, slot, kind: Some(kind) }) {
                    self.param = param_of_slot(chain, slot, 0);
                    self.set_status(format!("{} slot {}: {name}", self.chain_name(chain), slot + 1));
                }
            }
        }
        // Not taken: the edit was refused.
        self.ready = None;
    }

    /// Changes the effect in the selected slot of the inserts page: the
    /// next or previous kind (`step`), or none.
    fn change_effect(&mut self, step: Option<isize>) {
        let Some((chain, slot, _)) = slot_of_param(self.param, self.track as u8) else { return };
        let current = self.slot_data(chain, slot).map(|d| d.kind);
        let kind = match step {
            None => None,
            Some(step) => {
                let kinds: Vec<Option<EffectKind>> =
                    std::iter::once(None).chain(EffectKind::ALL.into_iter().map(Some)).collect();
                let at = kinds.iter().position(|&k| k == current).unwrap_or(0) as isize;
                kinds[(at + step).rem_euclid(kinds.len() as isize) as usize]
            }
        };
        if kind == current {
            return;
        }
        if self.edit(Edit::SetSlot { chain, slot, kind }) {
            self.param = param_of_slot(chain, slot, 0);
            let what = kind.map_or_else(|| "empty".to_string(), |k| self.effect_label(k));
            self.set_status(format!("{} slot {}: {what}", self.chain_name(chain), slot + 1));
        }
    }

    /// Moves the selected slot's effect one slot earlier or later.
    fn move_effect(&mut self, step: isize) {
        let Some((chain, a, index)) = slot_of_param(self.param, self.track as u8) else { return };
        if self.slot_data(chain, a).is_none() {
            self.set_status(format!("Slot {} is empty: nothing to move", a + 1));
            return;
        }
        let b = a as isize + step;
        if !(0..MAX_SLOTS as isize).contains(&b) {
            return;
        }
        let b = b as u8;
        if self.edit(Edit::SwapSlots { chain, a, b }) {
            self.param = param_of_slot(chain, b, index);
        }
    }

    /// Shows the next chain on the inserts page: the track's, its group's
    /// (if it has one), the master's.
    fn next_insert_chain(&mut self) {
        let grouped = self.track_group().is_some();
        self.inserts_of = match self.inserts_of {
            InsertsOf::Track if grouped => InsertsOf::Group,
            InsertsOf::Track | InsertsOf::Group => InsertsOf::Master,
            InsertsOf::Master => InsertsOf::Track,
        };
        self.param = param_of_slot(self.insert_chain(), 0, 0);
        self.set_status(self.inserts_page_status());
    }

    /// The status line for the Group page, shown for a track in a group.
    fn group_page_status(&self) -> String {
        let name = self.track_group().map_or("", |g| self.project.groups[usize::from(g)].name.as_str());
        format!("{name}: the track's group, its strip and sends ({})", self.next_page_hint(Page::Group))
    }

    /// The group the selected track goes to.
    fn track_group(&self) -> Option<u8> {
        self.project.tracks.get(self.track).and_then(|t| t.group)
    }

    /// Deletes group `g` in one undo step: its tracks go to the master and
    /// the lanes automating it are removed first.
    fn delete_group(&mut self, g: u8) {
        let mut edits = Vec::new();
        for (t, tr) in self.project.tracks.iter().enumerate() {
            if tr.group == Some(g) {
                edits.push(Edit::SetTrackGroup { track: t as u8, group: None });
            }
            for (k, l) in tr.lanes.iter().enumerate() {
                if l.target.and_then(LaneTarget::group) == Some(g) {
                    edits.push(Edit::SetLane { track: t as u8, lane: k as u8, target: None, ramp: false });
                }
            }
        }
        let name = self.project.groups[usize::from(g)].name.clone();
        edits.push(Edit::RemoveGroup(g));
        self.edit_group(edits, "delete group");
        self.set_status(format!("Deleted {name}; its tracks go to the master"));
    }

    fn rename_group(&mut self, text: &str) {
        let Some(g) = self.track_group() else { return };
        let name = project::sanitize_group_name(text);
        if self.project.groups[usize::from(g)].name == name {
            return;
        }
        let meta_before = self.meta();
        self.project.groups[usize::from(g)].name = name;
        self.touch();
        self.redo.clear();
        let meta_after = self.meta();
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before,
            meta_after,
            what: "rename group",
            key: None,
            at: Instant::now(),
            param: None,
        });
    }

    fn rename_track(&mut self, text: &str) {
        let name = project::sanitize_name(text);
        if self.project.tracks.get(self.track).is_none_or(|t| t.name == name) {
            return;
        }
        let meta_before = self.meta();
        // The user's now, even where a sound has the same.
        self.sound_names.remove(&name);
        self.project.tracks[self.track].name = name;
        self.touch();
        self.redo.clear();
        let meta_after = self.meta();
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before,
            meta_after,
            what: "rename",
            key: None,
            at: Instant::now(),
            param: None,
        });
    }

    /// Names the marker on the song entry under the cursor, or with an empty
    /// name removes it, as one undo step.
    fn set_marker(&mut self, name: &str) {
        let entry = self.song_cursor as u16;
        let meta_before = self.meta();
        if let Err(e) = self.project.set_marker(entry, name) {
            self.set_status(format!("Cannot do that: {e}"));
            return;
        }
        let meta_after = self.meta();
        if meta_after == meta_before {
            return;
        }
        let at = u32::from(entry) + 1;
        match self.project.marker_at(entry) {
            Some(m) => self.set_status(format!("Marked entry {at} '{}'", m.name)),
            None => self.set_status(format!("Removed the marker on entry {at}")),
        }
        self.touch();
        self.redo.clear();
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before,
            meta_after,
            what: "marker",
            key: None,
            at: Instant::now(),
            param: None,
        });
    }

    /// The project's scale, on a track whose notes are pitches.
    fn scale_on(&self, track: usize) -> Option<Scale> {
        self.project.scale.filter(|_| self.project.tracks.get(track).is_some_and(TrackData::plays_pitches))
    }

    /// Sets the project's scale from what was typed. With the word `fit`,
    /// for the scale given or the one there is, the notes of the selected
    /// track's pattern outside it move into it, in the same undo step.
    fn set_scale(&mut self, text: &str) {
        let is_fit = |w: &&str| w.eq_ignore_ascii_case("fit");
        let fit = text.split_whitespace().any(|w| is_fit(&w));
        let named: Vec<&str> = text.split_whitespace().filter(|w| !is_fit(w)).collect();
        let scale = match Scale::parse(&named.join(" ")) {
            _ if named.is_empty() => self.project.scale,
            Ok(scale) => scale,
            Err(e) => return self.set_status(format!("Not changed: {e}")),
        };
        let Some(k) = scale else {
            if fit {
                return self.set_status("Not changed: no scale to move the notes into (A minor fit sets one too)");
            }
            self.edit_group_with(Vec::new(), "scale", |p| p.scale = None);
            return self.set_status("No scale");
        };
        let (track, pattern) = (self.track, self.pattern);
        let steps = self.project.tracks.get(track).filter(|t| t.plays_pitches()).map(|t| t.steps[pattern]);
        // Steps past the pattern's end are not seen, so not touched.
        let steps = steps.iter().flatten().take(self.pattern_len()).enumerate();
        let out: Vec<(usize, Step)> =
            steps.filter_map(|(i, s)| Some((i, (*s)?))).filter(|(_, s)| k.outside(s) > 0).collect();
        let count: usize = out.iter().map(|(_, s)| k.outside(s)).sum();
        let edit = |&(i, s): &(usize, Step)| Edit::SetStep {
            track: track as u8,
            pattern: pattern as u8,
            step: i as u8,
            value: Some(k.fitted(s)),
        };
        let edits = if fit { out.iter().map(edit).collect() } else { Vec::new() };
        self.edit_group_with(edits, if fit { "notes into the scale" } else { "scale" }, |p| p.scale = scale);
        let notes = if count == 1 { "1 note" } else { &format!("{count} notes") };
        let place =
            self.project.tracks.get(track).map(|t| format!("{}'s pattern {}", t.name, pattern_name(pattern as u8)));
        let then = match place {
            Some(place) if fit && self.scale_on(track).is_none() => format!(": {place} plays no pitches to move"),
            Some(place) if fit => format!(": moved {notes} of {place} into it"),
            Some(place) if count > 0 => {
                format!(": {notes} of {place} outside it ({}, then fit, moves them)", self.k(Action::Scale))
            }
            _ => String::new(),
        };
        self.set_status(format!("Scale {}{then}", k.name()));
    }

    /// Takes in a tap of the tempo at `now`. Like the tempo keys, taps set
    /// the project's tempo, not that of a song's tempo points; a run of them
    /// is one undo step.
    fn tap_tempo(&mut self, now: Instant) {
        let before = self.taps.count();
        let tapped = self.taps.tap(now);
        let count = self.taps.count();
        if !tapped && count == before {
            return;
        }
        if count <= 1 {
            self.tap_change = None;
        }
        let ours = !self.sealed
            && self.redo.is_empty()
            && self.tap_change.is_some_and(|at| self.undo.back().is_some_and(|c| c.at == at));
        match self.taps.tempo() {
            Some(bpm) if bpm == self.project.tempo => {}
            Some(bpm) if ours => {
                if let Some(applied) = self.apply_raw(Edit::SetTempo(bpm)) {
                    self.touch();
                    self.undo.back_mut().expect("checked above").redo = vec![applied];
                }
            }
            Some(bpm) => {
                let before = self.undo.back().map(|c| c.at);
                self.edit(Edit::SetTempo(bpm));
                self.tap_change = self.undo.back().map(|c| c.at).filter(|&at| Some(at) != before);
            }
            // The key was held down, not tapped: the tempo its first repeat
            // set goes, and the undo step with it.
            None if ours => {
                for e in self.undo.pop_back().expect("checked above").undo {
                    self.apply_raw(e);
                }
                self.tap_change = None;
                self.touch();
            }
            None => {}
        }
        if count >= tap::LEAST {
            let stay = if self.project.has_tempo_points() { "; the song's tempo points stay as they are" } else { "" };
            self.set_status(format!("Tempo {:.0} BPM from {count} taps{stay}", self.project.tempo));
        } else if tapped {
            self.set_status(format!("Tap {count}: go on with the beat, tap {} sets the tempo", tap::LEAST));
        }
    }

    fn key_normal(&mut self, key: Key) {
        if self.clip_view {
            if let Some(a) = self.keys.action(&[Context::Clips, Context::Nav], key) {
                if self.key_clips(a) {
                    return;
                }
            }
        }
        if self.song_view {
            if let Some(a) = self.keys.action(&[Context::Song, Context::Nav], key) {
                if self.key_song(a) {
                    return;
                }
            }
        }
        if let Some(a) = self.keys.action(&[Context::Global], key) {
            self.global_action(a);
            return;
        }
        // The buses and master need no track.
        if self.track_count() == 0
            && !self.song_view
            && !self.clip_view
            && self.focus == Focus::Params
            && matches!(self.page, Page::Mix | Page::Inserts | Page::Plugin)
        {
            self.key_params(key);
            return;
        }
        // The rest acts on the selected track, which the song and clip views
        // hide.
        let track_action = self.keys.action(&[Context::Track], key);
        if self.clip_view {
            return;
        }
        if self.song_view {
            if track_action == Some(Action::PianoRoll) {
                let back = self.k(Action::SongView);
                self.set_status(format!("The song view has no piano roll ({back} returns to the grid)"));
            }
            return;
        }
        if self.track_count() == 0 {
            return;
        }
        if let Some(a) = track_action {
            self.track_action(a);
            return;
        }
        match self.focus {
            Focus::Grid if self.auto_view => self.key_auto(key),
            Focus::Grid if self.roll_active() => self.key_roll(key),
            Focus::Grid => self.key_grid(key),
            Focus::Params => self.key_params(key),
        }
    }

    /// Actions that work anywhere in the editor.
    fn global_action(&mut self, a: Action) {
        match a {
            Action::Play => self.toggle_play(),
            // The song and clip views take every key: the panel shown under
            // them cannot be selected there.
            Action::Focus if self.song_view || self.clip_view => {}
            Action::Focus => {
                self.focus = if self.focus == Focus::Grid { Focus::Params } else { Focus::Grid };
            }
            Action::Help => self.mode = Mode::Help(0),
            Action::Settings => {
                self.settings_page.capture = false;
                // The page shows only its own messages.
                self.status = None;
                self.mode = Mode::Settings;
            }
            Action::MidiInputs => match midi::inputs() {
                Ok(ports) => self.open_midi_picker(ports),
                Err(e) => self.set_status(format!("Cannot list MIDI inputs: {e}")),
            },
            Action::MidiOutputs => match midi::outputs() {
                Ok(ports) => self.open_midi_out_picker(ports),
                Err(e) => self.set_status(format!("Cannot list MIDI outputs: {e}")),
            },
            Action::Metronome => self.toggle_metronome(),
            Action::StepEntry => {
                self.step_entry = !self.step_entry;
                self.entry_held.clear();
                self.entry_notes.clear();
                let status = match (self.step_entry, &self.midi_input) {
                    (false, _) => "Step entry off".to_string(),
                    (true, Some((_, name))) => format!(
                        "Step entry on: notes from {name} write steps at the cursor ({} stops)",
                        self.k(Action::StepEntry)
                    ),
                    (true, None) => {
                        format!("Step entry on, but no MIDI input is open ({} chooses one)", self.k(Action::MidiInputs))
                    }
                };
                self.set_status(status);
            }
            Action::Devices => match audio::output_devices() {
                // An input listing failure only leaves that page empty.
                Ok(devices) => self.open_device_picker(devices, audio::input_devices().unwrap_or_default()),
                Err(e) => self.set_status(format!("Cannot list output devices: {e}")),
            },
            Action::Record => self.toggle_recording(),
            Action::RecordNotes => self.toggle_note_recording(),
            Action::Page => {
                let page = self.page_after(self.page);
                let next = self.next_page_hint(page);
                let status = match page {
                    Page::Strip => format!("Channel strip: high-pass, EQ, compressor, drive, sends ({next})"),
                    Page::Arp => format!("Arpeggiator: held chords as runs of single notes ({next})"),
                    Page::Group => self.group_page_status(),
                    Page::Mix => format!("Buses and master: delay, reverb, limiter ({next})"),
                    Page::Inserts | Page::Plugin => self.inserts_page_status(),
                    Page::Instrument => format!("Instrument parameters ({next})"),
                };
                let back = self.page == Page::Plugin;
                self.page = page;
                // Volume and pan stay put from page to page; anything else
                // goes to the page's first setting, and back from a plugin
                // to its slot.
                let params = self.page_params();
                self.param = match Self::fader_slot(self.param) {
                    _ if back && self.plugin_page.0 == self.insert_chain() => {
                        param_of_slot(self.plugin_page.0, self.plugin_page.1, 0)
                    }
                    Some(k) if params.get(k).is_some_and(|&p| Self::fader_slot(p) == Some(k)) => params[k],
                    _ => self.first_setting(&params),
                };
                self.set_status(status);
            }
            Action::Quit => {
                self.finish_note_recording();
                if self.dirty {
                    self.mode = Mode::Confirm(Confirm::Quit);
                } else {
                    self.quit = true;
                }
            }
            Action::Save => match self.path.clone() {
                Some(p) => self.save_to(p),
                None => self.mode = Mode::Prompt(PromptKind::SaveAs, "untitled.tvo".into()),
            },
            Action::SaveAs => {
                let current = self.path.as_ref().map_or("untitled.tvo".into(), |p| self.shown(p));
                self.mode = Mode::Prompt(PromptKind::SaveAs, current);
            }
            Action::Export => {
                let stem = self
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map_or("tinvo_export".into(), |s| s.to_string_lossy().into_owned());
                self.mode = Mode::Prompt(PromptKind::Export, format!("{stem}.wav"));
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            Action::AddTrack => self.mode = Mode::AddTrack,
            Action::Plugins => {
                let slot = (self.focus == Focus::Params && self.page == Page::Inserts)
                    .then(|| slot_of_param(self.param, self.track as u8))
                    .flatten();
                self.open_plugins(slot.map_or(PluginFor::Track, |(chain, slot, _)| PluginFor::Slot(chain, slot)));
            }
            Action::TempoDown | Action::TempoUp => {
                let d = if a == Action::TempoUp { 1.0 } else { -1.0 };
                self.edit_with(Edit::SetTempo(self.project.tempo.round() + d), true);
            }
            Action::TapTempo => self.tap_tempo(Instant::now()),
            Action::Scale => self.mode = Mode::Prompt(PromptKind::Scale, String::new()),
            Action::SwingDown | Action::SwingUp => {
                let d = if a == Action::SwingUp { 1.0 } else { -1.0 };
                self.edit_with(Edit::SetSwing(self.project.swing.round() + d), true);
            }
            Action::PatternShorter | Action::PatternLonger => {
                let len = self.project.pattern_lens[self.pattern];
                let len = if a == Action::PatternShorter { len.saturating_sub(1) } else { len.saturating_add(1) };
                self.edit_with(Edit::SetPatternLength { pattern: self.pattern as u8, len }, true);
            }
            Action::StepsFiner | Action::StepsCoarser => {
                let all = Division::ALL;
                let i = all.iter().position(|&d| d == self.project.divisions[self.pattern]).unwrap_or(2);
                let i = if a == Action::StepsFiner { (i + 1).min(all.len() - 1) } else { i.saturating_sub(1) };
                self.edit_with(Edit::SetPatternDivision { pattern: self.pattern as u8, division: all[i] }, true);
            }
            Action::BeatsDown | Action::BeatsUp => {
                let m = self.project.meters[self.pattern];
                let beats =
                    if a == Action::BeatsUp { m.beats().saturating_add(1) } else { m.beats().saturating_sub(1) };
                if let Some(meter) = Meter::new(beats, m.unit()) {
                    self.edit_with(Edit::SetPatternMeter { pattern: self.pattern as u8, meter }, true);
                }
            }
            Action::BeatUnit => {
                let m = self.project.meters[self.pattern];
                let units = Meter::UNITS;
                let i = units.iter().position(|&u| u == m.unit()).unwrap_or(1);
                let meter = Meter::new(m.beats(), units[(i + 1) % units.len()]).unwrap_or_default();
                self.edit_with(Edit::SetPatternMeter { pattern: self.pattern as u8, meter }, true);
            }
            Action::NextPattern => self.select_pattern(self.pattern + 1),
            Action::PrevPattern => self.select_pattern(self.pattern + MAX_PATTERNS - 1),
            Action::SongView => {
                self.song_view = !self.song_view;
                self.clip_view &= !self.song_view;
                self.focus = Focus::Grid;
            }
            Action::ClipView => {
                self.clip_view = !self.clip_view;
                self.focus = Focus::Grid;
                if self.clip_view {
                    self.song_view = false;
                    // The view edits an audio track's clips: the first, if
                    // the one selected is not one.
                    if self.clip_track().is_none() {
                        let audio =
                            (0..self.track_count()).find(|&i| self.project.tracks[i].kind == InstrumentKind::Audio);
                        self.track = audio.unwrap_or(self.track);
                    }
                }
            }
            Action::Copy => self.copy_pattern(),
            Action::Paste => match self.clipboard.clone() {
                Some(clip) => self.replace_pattern(Some(clip), "paste"),
                None => {
                    let status = format!("Nothing copied yet ({} copies a pattern)", self.k(Action::Copy));
                    self.set_status(status);
                }
            },
            Action::ClearPattern => self.replace_pattern(None, "clear pattern"),
            _ => {}
        }
    }

    /// Actions on the selected track.
    fn track_action(&mut self, a: Action) {
        match a {
            Action::DeleteTrack => self.mode = Mode::Confirm(Confirm::DeleteTrack),
            Action::RenameTrack => {
                let name = self.project.tracks[self.track].name.clone();
                self.mode = Mode::Prompt(PromptKind::Rename, name);
            }
            Action::Mute => {
                let mute = !self.project.tracks[self.track].mute;
                self.edit(Edit::SetMute { track: self.track as u8, mute });
            }
            Action::MidiChannel => {
                let text = self.project.tracks[self.track].channel.map_or(String::new(), |c| (c + 1).to_string());
                self.mode = Mode::Prompt(PromptKind::Channel, text);
            }
            Action::MidiOut => {
                let on = !self.project.tracks[self.track].midi_out;
                if self.edit(Edit::SetMidiOut { track: self.track as u8, on }) {
                    let t = &self.project.tracks[self.track];
                    let channel = out_channel(t) + 1;
                    let status = match (on, &self.midi_output) {
                        (false, _) => format!("{} sounds again", t.name),
                        (true, Some((_, out))) => format!("{} plays on {out}, channel {channel}", t.name),
                        (true, None) => format!(
                            "{} goes to MIDI channel {channel}, but no MIDI output is open ({} chooses one)",
                            t.name,
                            self.k(Action::MidiOutputs)
                        ),
                    };
                    self.set_status(status);
                }
            }
            Action::Solo => {
                let solo = !self.project.tracks[self.track].solo;
                self.edit(Edit::SetSolo { track: self.track as u8, solo });
            }
            Action::TrackGroup => self.next_group(),
            Action::NewGroup => self.new_group(),
            Action::RenameGroup => match self.project.tracks[self.track].group {
                Some(g) => {
                    let name = self.project.groups[usize::from(g)].name.clone();
                    self.mode = Mode::Prompt(PromptKind::RenameGroup, name);
                }
                None => self.no_group(),
            },
            Action::MuteGroup => match self.project.tracks[self.track].group {
                Some(group) => {
                    let mute = !self.project.groups[usize::from(group)].mute;
                    self.edit(Edit::SetGroupMute { group, mute });
                    let name = &self.project.groups[usize::from(group)].name;
                    self.set_status(format!("{name} {}", if mute { "muted" } else { "unmuted" }));
                }
                None => self.no_group(),
            },
            Action::DeleteGroup => match self.project.tracks[self.track].group {
                Some(g) => self.delete_group(g),
                None => self.no_group(),
            },
            Action::Preview => {
                let b = self.brushes[self.track];
                self.audition(b);
            }
            Action::LoadSample => {
                if matches!(self.project.tracks[self.track].kind, InstrumentKind::Sampler | InstrumentKind::Synth) {
                    let current = self.project.tracks[self.track].sample.clone().unwrap_or_default();
                    self.mode = Mode::Prompt(PromptKind::LoadSample, offered(current));
                } else {
                    let add = self.k(Action::AddTrack);
                    self.set_status(format!(
                        "Samples load into sampler tracks, wavetables into synths ({add}, 7 adds a sampler)"
                    ));
                }
            }
            Action::Sounds => self.open_sounds(),
            Action::Slice => {
                if self.project.tracks[self.track].kind == InstrumentKind::Sampler {
                    self.mode = Mode::Prompt(PromptKind::Slice, self.slice_text.clone());
                } else {
                    let status =
                        format!("Slicing cuts a sampler track's sample ({}, 7 adds one)", self.k(Action::AddTrack));
                    self.set_status(status);
                }
            }
            Action::Automate if self.focus == Focus::Params => self.automate_param(self.param),
            Action::Automate => {
                self.auto_view = !self.auto_view;
                // One view over the grid at a time: what the title says goes
                // back to the grid does.
                if self.auto_view {
                    self.roll = false;
                }
                if self.auto_view && self.project.tracks[self.track].lanes.iter().all(|l| l.target.is_none()) {
                    let status = format!(
                        "No lanes yet: pick a parameter ({}) and press {}",
                        self.k(Action::Focus),
                        self.k(Action::Automate)
                    );
                    self.set_status(status);
                }
            }
            Action::PianoRoll => {
                let kind = self.project.tracks[self.track].kind;
                if kind.is_drum() || kind == InstrumentKind::Audio {
                    self.set_status("The piano roll is for melodic tracks");
                } else {
                    self.roll = !self.roll;
                    if self.roll {
                        self.auto_view = false;
                        self.roll_top.set(None);
                        let t = &self.project.tracks[self.track];
                        let step = t.steps[self.pattern][self.step];
                        self.roll_note = step.map_or(self.brushes[self.track].note, |s| s.note);
                        self.focus = Focus::Grid;
                    }
                }
            }
            _ => {}
        }
    }

    /// Opens the lane for panel parameter `target`, giving it a free lane if
    /// it has none.
    fn automate_param(&mut self, param: usize) {
        if !self.page_params().contains(&param) {
            self.set_status("No parameter here to give a lane");
            return;
        }
        let (label, target, stepped) = if param >= PLUGIN_INDEX {
            let Some((place, plugin, p)) = self.panel_param(param) else { return };
            if !p.is_automatable() || p.is_readonly() {
                self.set_status(format!("{} is not one the plugin lets a lane play", p.name));
                return;
            }
            let stepped = p.is_stepped();
            // A track's insert has its lane on that track.
            if let PluginPlace::Slot(ChainId::Track(t), _) = place {
                self.track = usize::from(t);
            }
            (p.name, LaneTarget::Plugin { at: plugin_at(place), plugin, id: p.id }, stepped)
        } else {
            (self.param_spec(param).label.to_string(), self.target_of_param(param), false)
        };
        let Some(t) = self.project.tracks.get(self.track) else {
            let status =
                format!("Automation lives on a track's lanes: add a track first ({})", self.k(Action::AddTrack));
            self.set_status(status);
            return;
        };
        // A bus or master setting has at most one lane, on whichever track.
        let owner = self
            .project
            .tracks
            .iter()
            .position(|o| o.lanes.iter().any(|l| l.target == Some(target)))
            .filter(|&o| target.is_global() && o != self.track);
        if let Some(o) = owner {
            let name = &self.project.tracks[o].name;
            self.set_status(format!("{label} is automated on a lane of track {} ({name})", o + 1));
            return;
        }
        if let Some(k) = t.lanes.iter().position(|l| l.target == Some(target)) {
            self.lane = k;
        } else if let Some(k) = t.lanes.iter().position(|l| l.target.is_none()) {
            let (track, lane) = (self.track as u8, k as u8);
            let set = Edit::SetLane { track, lane, target: Some(target), ramp: false };
            // A plugin's lane starts with its value now as its base, which
            // it leaves the plugin at where no point is.
            let base = target.plugin_param(track).and_then(|(place, plugin, id)| self.plugin_value(place, plugin, id));
            match base.filter(|&v| lane_holds(stepped, v)) {
                Some(v) => self.edit_group(vec![set, Edit::SetLaneBase { track, lane, value: Some(v as f32) }], "lane"),
                None if !self.edit(set) => return,
                None => {}
            }
            if self.project.tracks[self.track].lanes[k].target != Some(target) {
                return;
            }
            self.lane = k;
            let status = format!(
                "Lane {}: {label}. {} adds a point, {} switches hold and ramp",
                k + 1,
                self.k(Action::Enter),
                self.k(Action::Ramp)
            );
            self.set_status(status);
        } else {
            let status = format!(
                "A track has at most {MAX_LANES} lanes ({} in the automation view frees one)",
                self.k(Action::RemoveLane)
            );
            self.set_status(status);
            return;
        }
        self.auto_view = true;
        self.roll = false;
        self.focus = Focus::Grid;
    }

    /// Automation view keys.
    fn key_auto(&mut self, key: Key) {
        let a = self.keys.action(&[Context::Nav, Context::Auto], key);
        self.auto_action(a);
    }

    fn auto_action(&mut self, action: Option<Action>) {
        let len = self.pattern_len();
        let (track, lane, pattern, step) = (self.track as u8, self.lane as u8, self.pattern as u8, self.step as u8);
        let l = &self.project.tracks[self.track].lanes[self.lane];
        let (target, ramp, point) = (l.target, l.ramp, l.points[self.pattern][self.step]);
        match action {
            Some(Action::Left) => self.step = (self.step + len - 1) % len,
            Some(Action::Right) => self.step = (self.step + 1) % len,
            Some(Action::First) => self.step = 0,
            Some(Action::Last) => self.step = len - 1,
            Some(Action::Up) => self.lane = self.lane.saturating_sub(1),
            Some(Action::Down) => self.lane = (self.lane + 1).min(MAX_LANES - 1),
            _ if target.is_none() => {
                let status = format!(
                    "Lane {} is free: pick a parameter ({}) and press {}",
                    self.lane + 1,
                    self.k(Action::Focus),
                    self.k(Action::Automate)
                );
                self.set_status(status);
            }
            Some(Action::Enter) => {
                // A new point starts at the value already in force there.
                let value = match point {
                    Some(_) => None,
                    None => {
                        let here = self.lane_value(self.lane, self.step);
                        match here.or_else(|| target.and_then(|t| self.target_value(t))) {
                            Some(v) => Some(v),
                            None => {
                                self.set_status("Its plugin is not playing, so there is no value to start from");
                                return;
                            }
                        }
                    }
                };
                self.edit(Edit::SetPoint { track, lane, pattern, step, value });
            }
            Some(Action::Clear) => {
                self.edit(Edit::SetPoint { track, lane, pattern, step, value: None });
            }
            Some(a @ (Action::PointDown | Action::PointUp | Action::PointCoarseDown | Action::PointCoarseUp)) => {
                match point {
                    Some(v) => {
                        let dir = if matches!(a, Action::PointDown | Action::PointCoarseDown) { -1 } else { 1 };
                        let coarse = matches!(a, Action::PointCoarseDown | Action::PointCoarseUp);
                        let Some(value) = target.and_then(|t| self.lane_knob(t)).map(|k| k.nudge(v, dir, coarse))
                        else {
                            self.set_status("Its plugin is not playing, so its range is not known");
                            return;
                        };
                        self.edit_with(Edit::SetPoint { track, lane, pattern, step, value: Some(value) }, true);
                    }
                    None => {
                        let status = format!("No point here: {} adds one", self.k(Action::Enter));
                        self.set_status(status);
                    }
                }
            }
            Some(a @ (Action::Ramp | Action::RemoveLane)) => {
                let (edit, status) = if a == Action::Ramp {
                    let s = if ramp { "Lane holds each point" } else { "Lane ramps between points" };
                    (Edit::SetLane { track, lane, target, ramp: !ramp }, s.to_string())
                } else {
                    let s = format!("Removed lane {} ({} brings it back)", self.lane + 1, self.k(Action::Undo));
                    (Edit::SetLane { track, lane, target: None, ramp: false }, s)
                };
                if self.edit(edit) {
                    self.set_status(status);
                }
            }
            _ => {}
        }
    }

    /// The value lane `k` of the selected track gives at the start of
    /// `step` in the edited pattern, if a point is in force there.
    fn lane_value(&self, k: usize, step: usize) -> Option<f32> {
        let t = &self.project.tracks[self.track];
        let l = &t.lanes[k];
        match l.target? {
            LaneTarget::Plugin { .. } => l.plain_value_at(self.pattern, self.pattern_len(), step),
            x => l.value_at(x.spec(t.kind)?, self.pattern, self.pattern_len(), step),
        }
    }

    /// Song view actions. Returns whether the action was used.
    fn key_song(&mut self, a: Action) -> bool {
        let n = self.project.song.len();
        let c = self.song_cursor;
        let index = c as u16;
        match a {
            Action::Left => self.song_cursor = c.saturating_sub(1),
            Action::Right => self.song_cursor = (c + 1).min(n.saturating_sub(1)),
            Action::First => self.song_cursor = 0,
            Action::Last => self.song_cursor = n.saturating_sub(1),
            Action::Up | Action::Down => {
                let row = self.song_row.min(self.track_count());
                self.song_row = if a == Action::Up { row.saturating_sub(1) } else { (row + 1).min(self.track_count()) };
                // The track row selected here is the track the grid selects.
                if let Some(t) = self.song_track() {
                    self.track = t;
                }
            }
            Action::SongPrev | Action::SongNext if n > 0 => {
                let up = a == Action::SongNext;
                match self.song_track() {
                    None => {
                        let d = if up { 1 } else { MAX_PATTERNS - 1 };
                        let pattern = ((usize::from(self.project.song[c]) + d) % MAX_PATTERNS) as u8;
                        self.edit_with(Edit::SetSongEntry { index, pattern }, true);
                    }
                    Some(t) => {
                        let part = cycle_part(self.project.part(t, c), up);
                        self.edit_with(Edit::SetPart { track: t as u8, index, part }, true);
                    }
                }
            }
            Action::Enter => {
                // Repeat the entry under the cursor with its tracks' parts,
                // or start with the pattern being edited.
                let (at, pattern) = if n == 0 { (0, self.pattern as u8) } else { (c + 1, self.project.song[c]) };
                let insert = Edit::InsertSongEntry { index: at as u16, pattern };
                // The parts below would land on the entry already there.
                if let Err(err) = self.project.inverse(&insert) {
                    self.set_status(format!("Cannot do that: {err}"));
                    return true;
                }
                let mut edits = vec![insert];
                for t in 0..self.track_count() {
                    let part = self.project.part(t, c);
                    if n > 0 && part != Part::Follow {
                        edits.push(Edit::SetPart { track: t as u8, index: at as u16, part });
                    }
                }
                self.edit_group(edits, "add song entry");
                if self.project.song.len() > n {
                    self.song_cursor = at;
                }
            }
            Action::Clear if n > 0 => match self.song_track() {
                None => {
                    self.edit(Edit::RemoveSongEntry(index));
                }
                Some(t) => {
                    self.edit(Edit::SetPart { track: t as u8, index, part: Part::Follow });
                }
            },
            Action::LoopStart if n > 0 => {
                let end = self.project.loop_region.map_or(index, |(_, b)| b.max(index));
                self.edit(Edit::SetLoop(Some((index, end))));
            }
            Action::LoopEnd if n > 0 => {
                let start = self.project.loop_region.map_or(index, |(a, _)| a.min(index));
                self.edit(Edit::SetLoop(Some((start, index))));
            }
            Action::NoLoop => {
                self.edit(Edit::SetLoop(None));
            }
            Action::Marker if n > 0 => {
                let name = self.project.marker_at(index).map_or(String::new(), |m| m.name.clone());
                self.mode = Mode::Prompt(PromptKind::Marker, name);
            }
            // With no marker that way, to the first or last entry.
            Action::PrevMarker => {
                let to = self.project.markers.iter().rev().find(|m| usize::from(m.entry) < c);
                self.song_cursor = to.map_or(0, |m| usize::from(m.entry));
            }
            Action::NextMarker => {
                let to = self.project.markers.iter().find(|m| usize::from(m.entry) > c);
                self.song_cursor = to.map_or(n.saturating_sub(1), |m| usize::from(m.entry));
            }
            Action::LoopSection if n > 0 => {
                if let Some(region) = self.project.section(index) {
                    self.edit(Edit::SetLoop(Some(region)));
                }
            }
            Action::TempoPointDown | Action::TempoPointUp if n > 0 => {
                let d = if a == Action::TempoPointUp { 1.0 } else { -1.0 };
                let here = self.project.tempo_points[c].unwrap_or_else(|| self.project.tempo_in_entry(c, 0) as f32);
                self.edit_with(Edit::SetTempoPoint { index, bpm: Some(here.round() + d) }, true);
            }
            Action::TempoPointClear if n > 0 => {
                self.edit(Edit::SetTempoPoint { index, bpm: None });
            }
            Action::TempoRamp => {
                self.edit(Edit::SetTempoRamp(!self.project.tempo_ramp));
            }
            _ => return false,
        }
        true
    }

    /// The clip view's timeline, at its column length.
    fn clip_timeline(&self) -> Timeline {
        Timeline::new(&self.project, clipview::UNITS[self.clip_unit].0)
    }

    /// The clip view's cursor, inside the song and on a column's start:
    /// the entry and the pulse into it.
    fn clip_cursor(&self, tl: &Timeline) -> (usize, u64) {
        let e = usize::from(self.clip_cursor.0).min(tl.len().saturating_sub(1));
        let p = u64::from(self.clip_cursor.1).min(tl.pulses(e).saturating_sub(1));
        (e, p / tl.unit() * tl.unit())
    }

    fn set_clip_cursor(&mut self, (e, p): (usize, u64)) {
        self.clip_cursor = (e as u16, p as u16);
    }

    /// Puts the clip view's cursor on column `col`.
    fn clip_cursor_to(&mut self, col: usize) {
        if let Some(at) = self.clip_timeline().column_start(col) {
            self.set_clip_cursor(at);
        }
    }

    /// The selected track, if it is an audio track.
    fn clip_track(&self) -> Option<usize> {
        self.project.tracks.get(self.track).is_some_and(|t| t.kind == InstrumentKind::Audio).then_some(self.track)
    }

    /// Where track `t`'s clips sound on `tl`.
    fn clip_spans(&self, t: usize, tl: &Timeline) -> Vec<clipview::Span> {
        clipview::spans(tl, &self.project.tracks[t].clips, |p| self.clip_bank.get(p).map(|a| &**a))
    }

    /// The clip under the clip view's cursor on track `t`, by its index:
    /// the one the cursor's column shows.
    fn cursor_clip(&self, t: usize, tl: &Timeline) -> Option<usize> {
        let (e, p) = self.clip_cursor(tl);
        let col = tl.column(e, p);
        let (t0, t1) = tl.column_span(col)?;
        let spans = self.clip_spans(t, tl);
        let clips = &self.project.tracks[t].clips;
        // The clip picked, while the cursor is where it starts or sounds.
        if let Some((_, at)) = self.clip_pick.filter(|&(pt, _)| pt == t) {
            let picked = spans.iter().find(|s| clips[s.index].at() == at);
            let here = |s: &&clipview::Span| tl.column(usize::from(at.0), u64::from(at.1)) == col || s.sounds_at(t0);
            if let Some(s) = picked.filter(here) {
                return Some(s.index);
            }
        }
        clipview::owner(&spans, t0, t1).map(|i| spans[i].index)
    }

    /// Says how to get an audio track to place clips on.
    fn no_audio_track(&mut self) {
        let any = self.project.tracks.iter().any(|t| t.kind == InstrumentKind::Audio);
        let status = if any {
            format!("Select an audio track ({})", self.keys.labels(&[Action::Up, Action::Down]))
        } else {
            format!("Clips go on audio tracks ({}, then 0, adds one)", self.k(Action::AddTrack))
        };
        self.set_status(status);
    }

    /// Keys of the clip view; false for one it leaves to the others.
    fn key_clips(&mut self, a: Action) -> bool {
        let tl = self.clip_timeline();
        let here = self.clip_cursor(&tl);
        match a {
            Action::Left | Action::Right if !tl.is_empty() => {
                let to = if a == Action::Left { tl.prev(here.0, here.1) } else { tl.next(here.0, here.1) };
                if let Some(to) = to {
                    self.set_clip_cursor(to);
                }
            }
            Action::First => self.clip_cursor = (0, 0),
            Action::Last if !tl.is_empty() => self.clip_cursor_to(tl.columns() - 1),
            Action::Up | Action::Down => {
                let audio: Vec<usize> =
                    (0..self.track_count()).filter(|&i| self.project.tracks[i].kind == InstrumentKind::Audio).collect();
                let next = if a == Action::Up {
                    audio.iter().rev().find(|&&i| i < self.track)
                } else {
                    audio.iter().find(|&&i| i > self.track)
                };
                // Off an audio track, either way leads to the nearest one.
                let next = next.or_else(|| if self.clip_track().is_none() { audio.first() } else { None });
                if let Some(&t) = next {
                    self.track = t;
                }
            }
            Action::PrevClip | Action::NextClip => {
                let Some(t) = self.clip_track() else {
                    self.no_audio_track();
                    return true;
                };
                // In the clips' order, so clips starting in one column are
                // reached one by one.
                let col = tl.column(here.0, here.1);
                let clips = &self.project.tracks[t].clips;
                let spans = self.clip_spans(t, &tl);
                let start = |i: usize| clips[spans[i].index].at();
                let column = |i: usize| tl.column(usize::from(start(i).0), u64::from(start(i).1));
                let now = self.cursor_clip(t, &tl).and_then(|k| spans.iter().position(|s| s.index == k));
                let to = match (a == Action::NextClip, now) {
                    (false, Some(i)) => i.checked_sub(1),
                    (true, Some(i)) => Some(i + 1).filter(|&j| j < spans.len()),
                    (false, None) => (0..spans.len()).rev().find(|&i| column(i) < col),
                    (true, None) => (0..spans.len()).find(|&i| column(i) > col),
                };
                if let Some(i) = to {
                    let at = start(i);
                    self.clip_cursor_to(column(i));
                    self.clip_pick = Some((t, at));
                }
            }
            Action::ClipZoom => {
                self.clip_unit = (self.clip_unit + 1) % clipview::UNITS.len();
                let at = self.clip_cursor(&self.clip_timeline());
                self.set_clip_cursor(at);
                self.set_status(format!("Clip view: columns of {}", clipview::UNITS[self.clip_unit].1));
            }
            Action::Enter => match self.clip_track() {
                None => self.no_audio_track(),
                Some(_) if tl.is_empty() => {
                    let (song, add) = (self.k(Action::SongView), self.k(Action::Enter));
                    self.set_status(format!(
                        "The song is empty: {song} opens the song view, where {add} adds an entry"
                    ));
                }
                Some(t) => {
                    // The file of the clip here, or of the track's last, to
                    // start from.
                    let clips = &self.project.tracks[t].clips;
                    let near = self.cursor_clip(t, &tl).or(clips.len().checked_sub(1));
                    let current = near.map(|k| clips[k].path.clone()).unwrap_or_default();
                    self.mode = Mode::Prompt(PromptKind::PlaceClip, offered(current));
                }
            },
            Action::Clear => self.change_clip(None),
            Action::ClipEarlier | Action::ClipLater => self.change_clip(Some((Nudge::Move, a == Action::ClipLater))),
            Action::ClipStartEarlier | Action::ClipStartLater => {
                self.change_clip(Some((Nudge::Start, a == Action::ClipStartLater)));
            }
            Action::ClipEndEarlier | Action::ClipEndLater => {
                self.change_clip(Some((Nudge::End, a == Action::ClipEndLater)));
            }
            Action::FadeInShorter | Action::FadeInLonger => {
                self.change_clip(Some((Nudge::FadeIn, a == Action::FadeInLonger)));
            }
            Action::FadeOutShorter | Action::FadeOutLonger => {
                self.change_clip(Some((Nudge::FadeOut, a == Action::FadeOutLonger)));
            }
            Action::ClipGainDown | Action::ClipGainUp => self.change_clip(Some((Nudge::Gain, a == Action::ClipGainUp))),
            Action::ClipSplit => self.split_clip(),
            Action::ClipStretch => self.ask_rework(PromptKind::ClipStretch),
            Action::ClipTranspose => self.ask_rework(PromptKind::ClipTranspose),
            Action::ClipTune => self.ask_rework(PromptKind::ClipTune),
            Action::TakeNext | Action::TakePrev => self.cycle_take(a == Action::TakeNext),
            _ => return false,
        }
        true
    }

    /// Changes the clip under the clip view's cursor as `how` asks
    /// ([`clipview::nudge`]), or removes it, as an undo step; quick repeats
    /// of one change on one track make one step.
    fn change_clip(&mut self, how: Option<(Nudge, bool)>) {
        let Some(t) = self.clip_track() else { return self.no_audio_track() };
        let tl = self.clip_timeline();
        let Some(k) = self.cursor_clip(t, &tl) else {
            let place = self.k(Action::Enter);
            return self.set_status(format!("No clip under the cursor ({place} places one)"));
        };
        let mut clips = self.project.tracks[t].clips.to_vec();
        let before = clips[k].at();
        let Some((what, later)) = how else {
            let gone = clips.remove(k);
            self.set_clips(t, clips, "remove clip", None);
            return self
                .set_status(format!("Removed {}", clipview::describe(&gone, None).trim_end_matches(" (missing)")));
        };
        let Some(audio) = self.clip_bank.get(&clips[k].path).map(Arc::clone) else {
            let path = clips[k].path.clone();
            return self.set_status(format!(
                "Cannot change the clip: {path} is missing; put it back and open the project again"
            ));
        };
        let (new, cursor) = match clipview::nudge(&tl, &clips[k], &audio, what, later) {
            Ok(done) => done,
            Err(why) => return self.set_status(why),
        };
        clips[k] = new.clone();
        clips.sort_by_key(ClipData::at);
        if clips.windows(2).any(|w| w[0].at() == w[1].at()) {
            return self.set_status("Another clip starts there");
        }
        if let Some(why) = crate::clip::list_problem(&clips) {
            return self.set_status(format!("Cannot do that: {why}"));
        }
        // A streamed clip's new start is read into memory.
        let budget = sample_mod::PROJECT_FRAMES;
        if what == Nudge::Start && self.project_cost(t, &clips, &self.clip_bank) > budget.max(self.project_cost_now()) {
            return self.set_status("Cannot trim: the clip's new start takes more memory than the project has left");
        }
        let (name, kind) = match what {
            Nudge::Move => ("move clip", 0),
            Nudge::Start | Nudge::End => ("trim clip", if what == Nudge::Start { 1 } else { 2 }),
            Nudge::FadeIn | Nudge::FadeOut => ("fade clip", if what == Nudge::FadeIn { 3 } else { 4 }),
            Nudge::Gain => ("clip gain", 5),
        };
        self.set_clips(t, clips, name, Some((kind, before, new.at())));
        if let Some(r) = self.reworking.as_mut().filter(|r| r.track == Some(t) && r.clip.at() == before) {
            (r.clip.entry, r.clip.pulse) = new.at();
        }
        self.clip_pick = Some((t, new.at()));
        // After an end trim, the last column the clip sounds in, which the
        // next clip may take before its end.
        let cursor = if what == Nudge::End {
            let clips = &self.project.tracks[t].clips;
            let spans = self.clip_spans(t, &tl);
            let span = spans.iter().find(|s| clips[s.index].at() == new.at());
            let last = span.and_then(|s| tl.position((s.end - clipview::EPSILON).max(s.start)));
            last.map(|(e, p)| (e, p as u64 / tl.unit() * tl.unit()))
        } else {
            cursor
        };
        if let Some(at) = cursor {
            self.set_clip_cursor(at);
        }
        self.set_status(clipview::describe(&new, Some(&audio)));
    }

    /// Puts `clips` in place of audio track `track`'s, as an undo step.
    /// A change to one clip (`merge`: what it changes, where the clip
    /// started and where it starts now) joins the last step when it quickly
    /// repeats that step's change on the same clip.
    fn set_clips(&mut self, track: usize, clips: Vec<ClipData>, what: &'static str, merge: Option<ClipMerge>) {
        self.set_clips_with(track, clips, None, what, merge);
    }

    /// [`App::set_clips`], also putting `takes` (if given) in place of the
    /// track's, in the same undo step.
    fn set_clips_with(
        &mut self,
        track: usize,
        clips: Vec<ClipData>,
        takes: Option<Vec<ClipData>>,
        what: &'static str,
        merge: Option<ClipMerge>,
    ) {
        // Apart from every key an edit merges by: those start below it.
        let key = merge.map(|(kind, ..)| (u8::MAX, kind, track as u8, 0));
        let same_clip = merge.is_some_and(|(kind, before, _)| self.clip_merge == Some((track, kind, before)));
        self.clip_merge = merge.map(|(kind, _, after)| (track, kind, after));
        let meta_before = self.meta();
        self.project.tracks[track].clips = clips.into();
        if let Some(takes) = takes {
            self.project.tracks[track].takes = takes.into();
        }
        self.send_clips(track);
        self.touch();
        self.redo.clear();
        let (now, meta_after) = (Instant::now(), self.meta());
        if let (Some(k), false, true, Some(last)) = (key, self.sealed, same_clip, self.undo.back_mut()) {
            if last.key == Some(k) && now.duration_since(last.at) < COALESCE_WINDOW {
                last.meta_after = meta_after;
                last.at = now;
                return;
            }
        }
        self.push_change(Change {
            undo: Vec::new(),
            redo: Vec::new(),
            meta_before,
            meta_after,
            what,
            key,
            at: now,
            param: None,
        });
    }

    /// For a take punched in `a` seconds into the song over `clips` (its
    /// track's, as they were), which lasts `secs` of the punch's `full`
    /// seconds: the clip that was playing where it ends (from before it or
    /// from inside it), as a clip playing on from there, crossfading in. A
    /// take that ends where an entry starts (`on_entry`) hands over there.
    /// One stopped elsewhere, where a clip from before plays on, or one
    /// from inside that plays on past the punch, is not placed, as no clip
    /// can start there.
    fn carried_on(
        &self,
        clips: &[ClipData],
        tl: &Timeline,
        a: f64,
        (secs, full): (f64, f64),
        on_entry: bool,
    ) -> Result<Option<ClipData>, String> {
        let end = a + secs;
        let spans = clipview::spans(tl, clips, |p| self.clip_bank.get(p).map(|a| &**a));
        // What a take placed before ran on for into a crossfade starts inside.
        let before = |s: &clipview::Span| s.start < a - clipview::EPSILON;
        let past = |s: &clipview::Span, t: f64| {
            let least = if before(s) { 0.0 } else { CARRIED_LEAST };
            t < tl.end() - clipview::EPSILON && s.start < t - clipview::EPSILON && s.sounds_at(t + least)
        };
        let Some(s) = spans.iter().find(|s| past(s, end)) else {
            return Ok(None);
        };
        if !on_entry {
            if !before(s) && !past(s, a + full) {
                return Ok(None);
            }
            return Err("it stopped inside the punch while a clip plays on: let it run to the region's end".into());
        }
        let Some((e, p)) = tl.position(end + clipview::EPSILON) else { return Ok(None) };
        if p.round() != 0.0 || e >= tl.len() {
            return Ok(None);
        }
        let r = &clips[s.index];
        let Some(audio) = self.clip_bank.get(&r.path) else { return Ok(None) };
        let rate = f64::from(audio.sample_rate());
        let skip = ((end - s.start) * rate).round() as u64;
        let Some(len) = r.len.checked_sub(skip).filter(|&l| l > 0) else { return Ok(None) };
        let fade_in = crossfade(rate).min(len);
        Ok(Some(ClipData {
            entry: e as u16,
            pulse: 0,
            start: r.start + skip,
            len,
            fade_in,
            fade_out: r.fade_out.min(len),
            ..r.clone()
        }))
    }

    /// Splits the clip under the clip view's cursor where the cursor's
    /// column starts, as an undo step: the second part starts there, from
    /// the file's frame the first got to, and fades in over the 3 ms the
    /// first fades out in as it is cut off.
    fn split_clip(&mut self) {
        let Some(t) = self.clip_track() else { return self.no_audio_track() };
        let tl = self.clip_timeline();
        let Some(k) = self.cursor_clip(t, &tl) else {
            return self.set_status(format!("No clip under the cursor ({} places one)", self.k(Action::Enter)));
        };
        let (e, p) = self.clip_cursor(&tl);
        let spans = self.clip_spans(t, &tl);
        let Some(span) = spans.iter().find(|s| s.index == k).copied() else { return };
        let c = self.project.tracks[t].clips[k].clone();
        let Some(audio) = self.clip_bank.get(&c.path).map(Arc::clone) else {
            return self.set_status("Its file is missing: it can be removed, not changed");
        };
        let at = tl.seconds(e, p as f64);
        let rate = f64::from(audio.sample_rate());
        let first = ((at - span.start) * rate).round();
        if at <= span.start + clipview::EPSILON || at >= span.end - clipview::EPSILON || first < 1.0 {
            return self.set_status("Split where the clip plays, after its start: move the cursor into it");
        }
        let first = first as u64;
        if first >= c.len || first < c.fade_in || c.len - first < c.fade_out {
            return self.set_status("Split outside the clip's fades: shorten them first");
        }
        // Room for the crossfade on both sides of the split.
        if c.len - first < 2 * crossfade(rate) + 2 {
            return self.set_status("Too near the clip's end to split");
        }
        let len = c.len - first;
        // Playing on into the second part, so it is still playing when that
        // starts, and fades out as it is cut off there.
        let left = ClipData { len: first + (crossfade(rate) + 2).min(len), fade_out: 0, ..c.clone() };
        let right = ClipData {
            entry: e as u16,
            pulse: p as u16,
            start: c.start + first,
            len,
            fade_in: crossfade(rate).min(len),
            ..c.clone()
        };
        let mut clips = self.project.tracks[t].clips.to_vec();
        clips[k] = left;
        clips.insert(clips.partition_point(|x| x.at() < right.at()), right.clone());
        if let Some(why) = crate::clip::list_problem(&clips) {
            return self.set_status(format!("Cannot split: {why}"));
        }
        // A streamed file's second part keeps a start of its own in memory.
        let budget = sample_mod::PROJECT_FRAMES.max(self.project_cost_now());
        if self.project_cost(t, &clips, &self.clip_bank) > budget {
            return self
                .set_status("Cannot split: the second part's start takes more memory than the project has left");
        }
        self.set_clips(t, clips, "split clip", None);
        self.clip_pick = Some((t, right.at()));
        self.set_status(format!("Split: {}", clipview::describe(&right, Some(&audio))));
    }

    /// Which of audio track `t`'s takes clip `c` plays, by its file and where
    /// in it the clip starts (within a frame of where the take puts the
    /// clip's place on the song).
    fn take_of(&self, t: usize, tl: &Timeline, c: &ClipData) -> Option<usize> {
        let rate = f64::from(self.clip_bank.get(&c.path)?.sample_rate());
        let at = tl.seconds(usize::from(c.entry), f64::from(c.pulse));
        self.project.tracks[t].takes.iter().position(|k| {
            let from = k.start as f64 + (at - tl.seconds(usize::from(k.entry), f64::from(k.pulse))) * rate;
            k.path == c.path && (from - c.start as f64).abs() <= 1.0 && c.start + c.len <= k.start + k.len
        })
    }

    /// Puts in place of the clip under the clip view's cursor the same span
    /// of the song from the track's next (`later`) or previous take that
    /// holds it whole, as an undo step; its gain kept, its fades as long.
    /// The span is where the clip plays, up to the song's end, and on as far
    /// as the clip's own length if the take has it, so a crossfade into
    /// the clip after it stays. Only the take taken is loaded.
    fn cycle_take(&mut self, later: bool) {
        let Some(t) = self.clip_track() else { return self.no_audio_track() };
        let tl = self.clip_timeline();
        let Some(k) = self.cursor_clip(t, &tl) else {
            return self.set_status(format!("No clip under the cursor ({} places one)", self.k(Action::Enter)));
        };
        let takes = self.project.tracks[t].takes.to_vec();
        if takes.is_empty() {
            let rec = self.k(Action::Record);
            return self.set_status(format!("This track has no takes: {rec} records one while the song plays"));
        }
        let spans = self.clip_spans(t, &tl);
        let Some(span) = spans.iter().find(|s| s.index == k).copied() else { return };
        let c = self.project.tracks[t].clips[k].clone();
        let Some(old) = self.clip_bank.get(&c.path) else {
            return self.set_status("Its file is missing: it can be removed, not changed");
        };
        let old_rate = f64::from(old.sample_rate());
        let (from, to) = (span.start, span.end.min(tl.end()));
        let own_end = span.start + clipview::played(&c, old) as f64 / old_rate;
        let n = takes.len();
        let order: Vec<usize> = match (self.take_of(t, &tl, &c), later) {
            (Some(i), true) => (i + 1..n).chain(0..i).collect(),
            (Some(i), false) => (0..i).rev().chain((i + 1..n).rev()).collect(),
            (None, true) => (0..n).collect(),
            (None, false) => (0..n).rev().collect(),
        };
        let mut why = None;
        for i in order {
            let kt = &takes[i];
            // Its rate and length from the header, unless it is loaded.
            let (rate, frames) = match self.clip_bank.get(&kt.path) {
                Some(a) => (f64::from(a.sample_rate()), a.frames() as u64),
                None => match wav_header(Path::new(&kt.path)) {
                    Ok(info) => (f64::from(info.sample_rate), info.frames),
                    Err(e) => {
                        why = Some(e);
                        continue;
                    }
                },
            };
            let at = tl.seconds(usize::from(kt.entry), f64::from(kt.pulse));
            let frame = |s: f64| ((s - at) * rate).round();
            let (a, b) = (frame(from), frame(to));
            let limit = (kt.start + kt.len).min(frames);
            if a < 0.0 || b <= a || kt.start + b as u64 > limit {
                continue;
            }
            // Where the next clip cuts this one off, into a crossfade, the
            // take must play on too.
            let own = frame(own_end).max(b);
            let needs = own.min(b + (crossfade(rate) + 2) as f64);
            if span.end < own_end.min(tl.end()) - clipview::EPSILON && kt.start + needs as u64 > limit {
                continue;
            }
            let start = kt.start + a as u64;
            let end = (kt.start + own as u64).min(limit);
            let len = end - start;
            let scale = |f: u64| ((f as f64 * rate / old_rate).round() as u64).min(len);
            let new = ClipData {
                path: kt.path.clone(),
                start,
                len,
                fade_in: scale(c.fade_in),
                fade_out: scale(c.fade_out),
                ..c.clone()
            };
            // The same frames again: on to the next.
            if new.path == c.path && new.start == c.start && new.len == c.len {
                continue;
            }
            let mut clips = self.project.tracks[t].clips.to_vec();
            clips[k] = new.clone();
            let mut bank = self.clip_bank.clone();
            let audio = match bank.get(&kt.path) {
                Some(a) => Arc::clone(a),
                None => {
                    let left = sample_mod::PROJECT_FRAMES.saturating_sub(self.project_cost(t, &clips, &bank));
                    match crate::clip::load_within(Path::new(&kt.path), left, &self.streamer) {
                        Ok(a) => Arc::new(a),
                        Err(e) => {
                            why = Some(e);
                            continue;
                        }
                    }
                }
            };
            bank.insert(kt.path.clone(), Arc::clone(&audio));
            let budget = sample_mod::PROJECT_FRAMES.max(self.project_cost_now());
            if self.project_cost(t, &clips, &bank) > budget {
                why = Some("its audio is more than the project has left".into());
                continue;
            }
            self.clip_bank.insert(kt.path.clone(), Arc::clone(&audio));
            self.set_clips(t, clips, "comp take", None);
            self.clip_pick = Some((t, new.at()));
            return self.set_status(format!("Take {} of {n}: {}", i + 1, clipview::describe(&new, Some(&audio))));
        }
        self.set_status(match why {
            Some(e) => format!("No other take holds the whole of this clip that can be used ({e})"),
            None => "No other take holds the whole of this clip".into(),
        });
    }

    /// The clip under the clip view's cursor, with its track and its audio,
    /// for a rework; or why there is none.
    fn clip_to_rework(&self) -> Result<(usize, ClipData, Arc<crate::clip::ClipAudio>), String> {
        let t = self.clip_track().ok_or("the clips are on audio tracks")?;
        let k = self.cursor_clip(t, &self.clip_timeline()).ok_or("there is no clip under the cursor")?;
        let c = self.project.tracks[t].clips[k].clone();
        let audio = self.clip_bank.get(&c.path).map(Arc::clone);
        Ok((t, c, audio.ok_or("the clip's file is missing")?))
    }

    /// Asks how to rework the clip under the clip view's cursor, or stops
    /// the work going on.
    fn ask_rework(&mut self, kind: PromptKind) {
        if let Some(r) = &mut self.reworking {
            r.stopped = true;
            r.job.stop();
            return;
        }
        if self.clip_track().is_none() {
            return self.no_audio_track();
        }
        let (_, c, audio) = match self.clip_to_rework() {
            Ok(clip) => clip,
            Err(e) => return self.set_status(format!("Cannot do that: {e}")),
        };
        let text = match kind {
            // As long as it is, to be changed.
            PromptKind::ClipStretch => self.length_text(&c, &audio),
            PromptKind::ClipTune => self.tune_text.clone(),
            _ => String::new(),
        };
        self.mode = Mode::Prompt(kind, text);
    }

    /// Clip `c`'s length in beats as the stretch prompt offers it.
    fn length_text(&self, c: &ClipData, audio: &crate::clip::ClipAudio) -> String {
        let beats = format!("{:.3}", rework::beats(&self.clip_timeline(), c, audio));
        beats.trim_end_matches('0').trim_end_matches('.').to_string()
    }

    /// Starts reworking the clip under the clip view's cursor as `text`,
    /// given to the prompt `kind`, says; [`App::tick_rework`] puts the new
    /// audio in its place.
    fn rework_clip(&mut self, kind: PromptKind, text: &str) -> Result<(), String> {
        let (t, clip, audio) = self.clip_to_rework()?;
        let len = clipview::played(&clip, &audio);
        let work = match kind {
            PromptKind::ClipStretch => {
                let ratio = rework::Length::parse(text)?.ratio(&self.clip_timeline(), &clip, &audio)?;
                // The length offered, or one within what it is rounded to.
                let offered = text.trim() == self.length_text(&clip, &audio);
                if offered || (ratio - 1.0).abs() <= 1e-3 || (ratio * len as f64).round().max(1.0) as u64 == len {
                    return Err("the clip is that long already".into());
                }
                Work::Stretch(ratio)
            }
            PromptKind::ClipTranspose => Work::Transpose(rework::Interval::parse(text)?),
            _ => {
                let tuning = crate::warp::tune::Tuning::parse(text)?;
                self.tune_text = tuning.text();
                Work::Tune(tuning)
            }
        };
        let stem = Path::new(&clip.path).file_stem().map_or("clip".into(), |s| s.to_string_lossy());
        let to = record_mod::next_take_path_except(&self.audio_folder(), &stem, work.done(), self.named_files());
        if let Some(why) = sample_mod::unstorable(&sample_mod::absolute(&to.display().to_string()).to_string_lossy()) {
            return Err(why.into());
        }
        let order = rework::Order { audio, start: clip.start, len: clip.len, work, to };
        let job = rework::Job::start(order)?;
        let only = self.project.tracks[t].clips.iter().filter(|c| c.plays_as(&clip)).count() == 1;
        self.reworking = Some(Reworking { job, work, clip, track: Some(t), only, stopped: false });
        let key = match kind {
            PromptKind::ClipStretch => Action::ClipStretch,
            PromptKind::ClipTranspose => Action::ClipTranspose,
            _ => Action::ClipTune,
        };
        self.set_status(format!("Working on the clip ({} stops)", self.k(key)));
        Ok(())
    }

    /// Puts a clip's reworked audio in its place once it is done.
    fn tick_rework(&mut self) {
        // Not while it may be thrown away with the project.
        if self.quit_confirmed || self.mode == Mode::Confirm(Confirm::Quit) {
            return;
        }
        let Some(r) = self.reworking.take_if(|r| r.job.is_finished()) else { return };
        let (work, clip, track) = (r.work, r.clip, r.track);
        let status = match r.job.finish() {
            Ok(_) if r.stopped => format!("Stopped: the clip was not {}", work.done()),
            Ok(made) => match self.place_rework(work, &clip, r.only, track, made) {
                Ok(status) => status,
                Err(e) => format!("The clip was not {}: {e}", work.done()),
            },
            Err(rework::Failure::Stopped) => format!("Stopped: the clip was not {}", work.done()),
            Err(rework::Failure::Why(e)) => format!("The clip was not {}: {e}", work.done()),
        };
        self.set_status(status);
    }

    /// Puts `made` in place of `clip` of audio track `track`, as one undo
    /// step; what else changed about the clip meanwhile stays.
    fn place_rework(
        &mut self,
        work: Work,
        clip: &ClipData,
        only: bool,
        track: Option<usize>,
        made: rework::Made,
    ) -> Result<String, String> {
        let t = track.filter(|&t| self.project.tracks.get(t).is_some_and(|t| t.kind == InstrumentKind::Audio));
        let t = t.ok_or("its track is gone")?;
        let mut clips = self.project.tracks[t].clips.to_vec();
        // Where it was, or wherever it went if no other plays the same.
        let mut playing = (0..clips.len()).filter(|&k| clips[k].plays_as(clip));
        let there = playing.clone().find(|&k| clips[k].at() == clip.at());
        let k = there.or_else(|| playing.next().filter(|_| only && playing.next().is_none()));
        let k = k.ok_or("it was changed or removed meanwhile")?;
        let (_, path) = made.writer.finish_new_except(self.named_files())?;
        let placed = self.place_reworked(t, k, &mut clips, &path, (made.start, made.len), work);
        if placed.is_err() {
            // Nothing plays it, and it can be made again.
            let _ = std::fs::remove_file(&path);
        }
        placed
    }

    /// [`App::place_rework`], the new audio being `len` frames from `start`
    /// of the file at `path`, for clip `k` of `clips`, track `t`'s.
    fn place_reworked(
        &mut self,
        t: usize,
        k: usize,
        clips: &mut [ClipData],
        path: &Path,
        (start, len): (u64, u64),
        work: Work,
    ) -> Result<String, String> {
        let path = sample_mod::absolute(&path.display().to_string());
        let key = path.to_string_lossy().into_owned();
        if let Some(why) = sample_mod::unstorable(&key) {
            return Err(why.into());
        }
        let old = clips[k].clone();
        let scaled = |fade: u64| ((fade as f64 * work.ratio()).round() as u64).min(len);
        let new = ClipData {
            path: key.clone(),
            start,
            len,
            fade_in: scaled(old.fade_in),
            fade_out: scaled(old.fade_out),
            ..old.clone()
        };
        clips[k] = new.clone();
        if let Some(why) = crate::clip::list_problem(clips) {
            return Err(why);
        }
        let mut bank = self.clip_bank.clone();
        bank.remove(&key);
        let left = sample_mod::PROJECT_FRAMES.saturating_sub(self.project_cost(t, clips, &bank));
        let audio = Arc::new(crate::clip::load_within(&path, left, &self.streamer)?);
        bank.insert(key.clone(), Arc::clone(&audio));
        if self.project_cost(t, clips, &bank) > sample_mod::PROJECT_FRAMES {
            return Err(format!("it takes more than the {left} values of audio the project has left"));
        }
        self.clip_bank.insert(key, Arc::clone(&audio));
        self.set_clips(t, clips.to_vec(), work.step(), None);
        self.clip_pick = Some((t, new.at()));
        let mut done = work.done().to_string();
        done[..1].make_ascii_uppercase();
        let how = match work {
            Work::Stretch(_) => {
                format!(" to {:.2} beats", rework::beats(&self.clip_timeline(), &new, &audio))
            }
            Work::Transpose(i) => format!(" by {:+} semitones", i.semitones),
            Work::Tune(tuning) => format!(" to {}", tuning.text()),
        };
        Ok(format!("{done}{how}: {}", clipview::describe(&new, Some(&audio))))
    }

    /// What the project's samples and clips take of their budget now.
    fn project_cost_now(&self) -> usize {
        self.project_cost(usize::MAX, &[], &self.clip_bank)
    }

    /// What the project's samples and clips would take of their budget were
    /// audio track `track` to hold `clips`, with the clip audio `bank`
    /// holds ([`crate::clip::cost`]): a file only a replaced clip plays,
    /// or one `bank` leaves out, is not counted.
    fn project_cost(&self, track: usize, clips: &[ClipData], bank: &ClipBank) -> usize {
        let mut samples: Vec<&str> = self.project.tracks.iter().flat_map(TrackData::sample_paths).collect();
        samples.sort_unstable();
        samples.dedup();
        let tracks = self.project.tracks.iter().enumerate().filter(|&(i, _)| i != track);
        let others = tracks.flat_map(|(_, t)| t.clips.iter()).chain(clips);
        samples.iter().filter_map(|k| self.bank.get(*k)).map(|s| s.frames()).sum::<usize>()
            + crate::clip::cost(others, bank)
    }

    /// Places the WAV file at `text` on audio track `track`, whole, at the
    /// clip view's cursor, in place of a clip starting there, as an undo
    /// step. The file is read again even if loaded, and every track
    /// playing it plays it as it is now.
    fn place_clip(&mut self, track: usize, text: &str) -> Result<(), String> {
        if self.project.tracks.get(track).is_none_or(|t| t.kind != InstrumentKind::Audio) {
            return Err("Clips go on audio tracks".into());
        }
        let tl = self.clip_timeline();
        if tl.is_empty() {
            return Err("Cannot place a clip: the song is empty".into());
        }
        let (e, p) = self.clip_cursor(&tl);
        let path = self.typed_path(text);
        let key = path.to_string_lossy().into_owned();
        if let Some(why) = sample_mod::unstorable(&key) {
            return Err(why.into());
        }
        let at = (e as u16, p as u16);
        let mut clips: Vec<ClipData> =
            self.project.tracks[track].clips.iter().filter(|c| c.at() != at).cloned().collect();
        if clips.len() >= crate::clip::MAX_CLIPS {
            return Err(format!("Cannot place the clip: a track holds at most {} clips", crate::clip::MAX_CLIPS));
        }
        // Read again: what the file takes now counts, not what it took.
        let mut bank = self.clip_bank.clone();
        bank.remove(&key);
        let used = self.project_cost(track, &clips, &bank);
        let left = sample_mod::PROJECT_FRAMES.saturating_sub(used);
        let audio =
            crate::clip::load_within(&path, left, &self.streamer).map_err(|e| format!("Cannot place the clip: {e}"))?;
        let clip = ClipData::new(key.clone(), at.0, at.1, audio.frames() as u64);
        clips.insert(clips.partition_point(|c| c.at() < at), clip.clone());
        if let Some(why) = crate::clip::list_problem(&clips) {
            return Err(format!("Cannot place the clip: {why}"));
        }
        bank.insert(key.clone(), Arc::new(audio));
        if self.project_cost(track, &clips, &bank) > sample_mod::PROJECT_FRAMES {
            return Err(format!(
                "Cannot place the clip: the starts of the clips on it take more than the {left} values left"
            ));
        }
        let audio = Arc::clone(&bank[&key]);
        let channels = if audio.channels() > 1 { "stereo" } else { "mono" };
        let status = format!(
            "Placed {} · {} Hz {channels} · entry {}, pulse {}",
            clipview::describe(&clip, Some(&audio)),
            audio.sample_rate(),
            e + 1,
            p
        );
        self.clip_bank.insert(key.clone(), audio);
        for i in 0..self.track_count() {
            if i != track && self.project.tracks[i].clip_paths().any(|p| p == key) {
                self.send_clips(i);
            }
        }
        self.set_clips(track, clips, "place clip", None);
        self.clip_pick = Some((track, at));
        self.set_status(status);
        Ok(())
    }

    fn key_grid(&mut self, key: Key) {
        let len = self.pattern_len();
        match self.keys.action(&[Context::Nav, Context::Step], key) {
            Some(Action::Left) => self.step = (self.step + len - 1) % len,
            Some(Action::Right) => self.step = (self.step + 1) % len,
            Some(Action::First) => self.step = 0,
            Some(Action::Last) => self.step = len - 1,
            Some(Action::Up) => self.track = self.track.saturating_sub(1),
            Some(Action::Down) => self.track += 1,
            Some(Action::Enter) => self.toggle_step(),
            Some(Action::Clear) => self.clear_step(),
            Some(a) => self.step_action(a),
            None => {}
        }
    }

    fn clear_step(&mut self) {
        self.edit(Edit::SetStep {
            track: self.track as u8,
            pattern: self.pattern as u8,
            step: self.step as u8,
            value: None,
        });
    }

    /// Step actions, shared by the grid and the piano roll.
    fn step_action(&mut self, a: Action) {
        match a {
            Action::PitchDown | Action::PitchUp => {
                let (up, scale) = (a == Action::PitchUp, self.scale_on(self.track));
                let moved = |s: Step| match scale {
                    Some(k) => k.moved(s, up),
                    None => s.transposed(if up { 1 } else { -1 }),
                };
                self.modify_step(|s| *s = moved(*s), true);
            }
            Action::OctaveDown => self.modify_step(|s| *s = s.transposed(-12), true),
            Action::OctaveUp => self.modify_step(|s| *s = s.transposed(12), true),
            Action::Chord if !self.project.tracks[self.track].kind.is_drum() => {
                let scale = self.scale_on(self.track);
                self.modify_step(|s| *s = next_chord(*s, scale), true);
                let step = self.project.tracks[self.track].steps[self.pattern][self.step];
                let s = step.unwrap_or(self.brushes[self.track]);
                if let Some(k) = scale.filter(|_| s.note_count() == 1 && next_chord(s, scale) == s) {
                    self.set_status(format!("{} has no chord on {}", k.name(), note_name(s.note)));
                }
            }
            Action::Earlier => self.modify_step(|s| s.offset = (s.offset - 1).max(-MAX_OFFSET), false),
            Action::Later => self.modify_step(|s| s.offset = (s.offset + 1).min(MAX_OFFSET), false),
            Action::VelocityDown => self.modify_step(|s| s.velocity = s.velocity.saturating_sub(8).max(1), true),
            Action::VelocityUp => self.modify_step(|s| s.velocity = s.velocity.saturating_add(8).min(127), true),
            Action::Shorter => self.modify_step(|s| s.length = s.length.saturating_sub(1).max(1), false),
            Action::Longer => self.modify_step(|s| s.length = s.length.saturating_add(1).min(MAX_STEPS as u8), false),
            // Chance moves in tens but can still reach 1 % at the bottom.
            Action::ChanceDown => self.modify_step(|s| s.chance = s.chance.saturating_sub(10).max(1), false),
            Action::ChanceUp => self.modify_step(|s| s.chance = (s.chance + 10).min(100), false),
            Action::Ratchet => self.modify_step(|s| s.ratchet = s.ratchet % MAX_RATCHET + 1, true),
            _ => {}
        }
    }

    fn key_roll(&mut self, key: Key) {
        let len = self.pattern_len();
        match self.keys.action(&[Context::Nav, Context::Roll, Context::Step], key) {
            Some(Action::Left) => self.step = (self.step + len - 1) % len,
            Some(Action::Right) => self.step = (self.step + 1) % len,
            Some(Action::First) => self.step = 0,
            Some(Action::Last) => self.step = len - 1,
            Some(Action::Up) => self.roll_note = (self.roll_note + 1).min(127),
            Some(Action::Down) => self.roll_note = self.roll_note.saturating_sub(1),
            Some(Action::RollOctaveUp) => self.roll_note = self.roll_note.saturating_add(12).min(127),
            Some(Action::RollOctaveDown) => self.roll_note = self.roll_note.saturating_sub(12),
            Some(Action::Enter) => self.toggle_roll_note(),
            Some(Action::Clear) => self.clear_step(),
            Some(a) => self.step_action(a),
            None => {}
        }
    }

    /// Adds or removes the cursor pitch in the cursor step's chord.
    fn toggle_roll_note(&mut self) {
        let (track, pattern, step, note) = (self.track as u8, self.pattern as u8, self.step as u8, self.roll_note);
        let brush = self.brushes[self.track];
        let value = match self.project.tracks[self.track].steps[self.pattern][self.step] {
            None => Some(Step { note, chord: [0; MAX_CHORD - 1], ..brush }.sanitized()),
            Some(s) if s.has_note(note) => s.without_note(note),
            Some(s) => match s.with_note(note) {
                Some(v) => Some(v),
                None => {
                    self.set_status(format!("A step holds at most {MAX_CHORD} notes"));
                    return;
                }
            },
        };
        let adding = value.is_some_and(|v| v.has_note(note));
        if self.edit(Edit::SetStep { track, pattern, step, value }) && adding {
            self.audition(Step::new(note, brush.velocity, 1));
        }
    }

    fn toggle_step(&mut self) {
        let (track, pattern, step) = (self.track as u8, self.pattern as u8, self.step as u8);
        let value = match self.project.tracks[self.track].steps[self.pattern][self.step] {
            Some(_) => None,
            None => Some(self.brushes[self.track]),
        };
        if self.edit(Edit::SetStep { track, pattern, step, value }) {
            if let Some(s) = value {
                self.audition(s);
            }
        }
    }

    /// Changes the step under the cursor, or the brush if the step is empty.
    fn modify_step(&mut self, f: impl Fn(&mut Step), audition: bool) {
        let current = self.project.tracks[self.track].steps[self.pattern][self.step];
        let mut s = current.unwrap_or(self.brushes[self.track]);
        f(&mut s);
        self.brushes[self.track] = s;
        if current.is_some() {
            let (track, pattern, step) = (self.track as u8, self.pattern as u8, self.step as u8);
            self.edit_with(Edit::SetStep { track, pattern, step, value: Some(s) }, true);
        }
        if audition {
            self.audition(s);
        }
        if current.is_none() {
            self.set_status(format!("New steps: {}", step_summary(&s, self.scale_on(self.track).is_some())));
        }
    }

    fn key_params(&mut self, key: Key) {
        let a = self.keys.action(&[Context::Nav, Context::Params], key);
        self.params_action(a);
    }

    fn params_action(&mut self, a: Option<Action>) {
        // Also on a page with nothing to select, such as a plugin's with no
        // parameters, which may still have a window.
        if a == Some(Action::PluginWindow) {
            return self.toggle_plugin_window();
        }
        let page = self.page_params();
        if page.is_empty() {
            return;
        }
        // Another track's group chain, say, or a plugin's parameter it now
        // hides, is not this page's.
        if !page.contains(&self.param)
            && (matches!(self.page, Page::Inserts | Page::Plugin) || self.param >= PLUGIN_INDEX)
        {
            self.param = page[0];
        }
        let i = self.param;
        let at = page.iter().position(|&p| p == i).unwrap_or(0);
        let effects = matches!(
            a,
            Some(
                Action::PrevEffect
                    | Action::NextEffect
                    | Action::EffectEarlier
                    | Action::EffectLater
                    | Action::RemoveEffect
                    | Action::InsertChain
            )
        );
        if effects && self.page != Page::Inserts {
            self.set_status(format!("Effects are on the inserts page ({})", self.k(Action::Page)));
            return;
        }
        match a {
            Some(Action::PrevEffect) => self.change_effect(Some(-1)),
            Some(Action::NextEffect) => self.change_effect(Some(1)),
            Some(Action::RemoveEffect) => self.change_effect(None),
            Some(Action::EffectEarlier) => self.move_effect(-1),
            Some(Action::EffectLater) => self.move_effect(1),
            Some(Action::InsertChain) => self.next_insert_chain(),
            Some(Action::Up) => self.param = page[at.saturating_sub(1)],
            Some(Action::Down) => self.param = page[(at + 1).min(page.len() - 1)],
            Some(a @ (Action::Left | Action::Right | Action::CoarseUp | Action::CoarseDown)) => {
                let dir = if matches!(a, Action::Left | Action::CoarseDown) { -1 } else { 1 };
                let coarse = matches!(a, Action::CoarseUp | Action::CoarseDown);
                if let Some((place, plugin, p)) = self.panel_param(i) {
                    let Some(v) = self.plugin_value(place, plugin, p.id) else { return };
                    self.set_plugin_value(place, plugin, &p, plugin_nudge(&p, v, dir, coarse), true);
                    return;
                }
                let Some(v) = self.knob(i).map(|k| k.nudge(self.param_value(i), dir, coarse)) else { return };
                self.set_param_value(i, v, true);
            }
            Some(Action::Default) => {
                if let Some((place, plugin, p)) = self.panel_param(i) {
                    self.set_plugin_value(place, plugin, &p, p.default, false);
                    return;
                }
                let Some(d) = self.knob(i).map(|k| k.default()) else { return };
                self.set_param_value(i, d, false);
            }
            Some(Action::MidiLearn) => self.learn(i),
            Some(Action::Enter) if self.page == Page::Inserts => self.open_plugin_page(),
            _ => {}
        }
    }

    /// The parameter panel parameter `i` is, as controllers name it: the
    /// track it is on, if one track's, and its target.
    fn control_target(&self, i: usize) -> Option<(Option<u8>, LaneTarget)> {
        let track = self.track as u8;
        let (track, target) = match self.panel_param(i) {
            Some((place, plugin, p)) => {
                // A track's insert is on that track, whichever is selected.
                let track = if let PluginPlace::Slot(ChainId::Track(t), _) = place { t } else { track };
                (track, LaneTarget::Plugin { at: plugin_at(place), plugin, id: p.id })
            }
            None if i >= PLUGIN_INDEX => return None,
            None => (track, self.target_of_param(i)),
        };
        Some(((!target.is_global()).then_some(track), target))
    }

    /// Waits for a controller to give panel parameter `i`.
    fn learn(&mut self, i: usize) {
        let Some((track, target)) = self.control_target(i) else { return };
        if let Some((_, _, p)) = self.panel_param(i) {
            if !p.is_automatable() || p.is_readonly() {
                self.set_status(format!("{} is not one the plugin lets a controller move", p.name));
                return;
            }
        }
        if let Some((chain, slot, _)) = slot_of_param(i, self.track as u8) {
            if self.slot_data(chain, slot).is_none() {
                self.set_status(format!("Slot {} is empty: no parameter to move", slot + 1));
                return;
            }
        }
        let Some(label) = self.knob_on(track, target).map(|k| k.label()) else { return };
        if self.midi_input.is_none() {
            self.set_status(format!("No MIDI input is open: {} opens one", self.k(Action::MidiInputs)));
            return;
        }
        let again = self.k(Action::MidiLearn);
        self.set_status(match self.project.control_of(track, target) {
            Some(c) => format!("{label} is on {}: move another, or {again} takes it off", control_name(c)),
            None => format!("Move a knob or fader for {label} (Esc: none)"),
        });
        self.learning = Some(Learning { track, target, label });
    }

    /// Ends the wait of `l` with no controller moved; `off` takes off the one
    /// it had.
    fn end_learning(&mut self, l: Learning, off: bool) {
        match self.project.control_of(l.track, l.target).copied().filter(|_| off) {
            Some(c) => {
                self.edit_group_with(Vec::new(), "MIDI controller", |p| p.clear_control(l.track, l.target));
                self.set_status(format!("{} no longer moves {}", control_name(&c), l.label));
            }
            None => self.set_status(format!("No controller moved: {} is as it was", l.label)),
        }
    }

    /// Handles controller `controller` of the MIDI input on `channel`, moved
    /// to `value`: a parameter waiting for one takes it; otherwise it moves
    /// its parameter.
    pub fn midi_control(&mut self, channel: u8, controller: u8, value: u8) {
        self.midi_seen = Some(Instant::now());
        let at = midi::unit(value);
        let before = self.turned.insert((channel, controller), Turned { at, set: None });
        if let Some(l) = self.learning.take() {
            let c = Control { channel, controller, track: l.track, target: l.target };
            let had = self.project.controls.iter().find(|o| (o.channel, o.controller) == (channel, controller));
            let had = had.filter(|o| (o.track, o.target) != (l.track, l.target));
            let instead = had.and_then(|o| Some(format!(", no longer {}", self.knob_on(o.track, o.target)?.label())));
            let mut set = Ok(());
            self.edit_group_with(Vec::new(), "MIDI controller", |p| set = p.set_control(c));
            self.set_status(match set {
                Ok(()) => format!("{} moves {}{}", control_name(&c), l.label, instead.unwrap_or_default()),
                Err(e) => format!("Cannot do that: {e}"),
            });
            return;
        }
        let on = |c: &&Control| (c.channel, c.controller) == (channel, controller);
        let Some(&c) = self.project.controls.iter().find(on) else { return };
        let set = self.turn(&c, at, before);
        if let Some(t) = self.turned.get_mut(&(channel, controller)) {
            t.set = set;
        }
    }

    /// Moves `c`'s parameter to `at`, from 0 to 1 along its range, `before`
    /// being where the controller was. One that stands elsewhere, as after a
    /// change made here, is left until the controller passes it, so it never
    /// jumps; a choice or a switch follows at once. Returns what it set.
    fn turn(&mut self, c: &Control, at: f32, before: Option<Turned>) -> Option<f32> {
        // One step of a controller.
        const NEAR: f32 = 1.0 / 126.0;
        let (track, target) = (c.track.unwrap_or(0), c.target);
        let value = |a: &Self| match target.plugin_param(track) {
            Some((place, plugin, id)) => a.plugin_value(place, plugin, id).map(|v| v as f32),
            None => a.project.value_of(track, target),
        };
        let now = value(self)?;
        let knob = self.knob_on(c.track, target)?;
        let (is, label) = (knob.to_unit(now), knob.label());
        let held = before.and_then(|b| b.set).is_some_and(|v| (v - is).abs() < 0.002);
        let passed = before.is_some_and(|b| (b.at.min(at)..=b.at.max(at)).contains(&is));
        if !(held || passed || knob.is_stepped() || (at - is).abs() <= NEAR) {
            let way = if at < is { "up" } else { "down" };
            let status = format!("{label} is at {}: turn {} {way} to it", knob.format(now), control_name(c));
            self.set_status(status);
            return None;
        }
        let to = knob.at_unit(at);
        let plugin = match &knob {
            Knob::Plugin(p, _) => Some(p.clone()),
            Knob::Spec(_) => None,
        };
        self.turning = true;
        match (target.plugin_param(track), plugin) {
            (Some((place, plugin, _)), Some(p)) => self.set_plugin_value(place, plugin, &p, to, true),
            _ => {
                if let Some(e) = edit_of_target(track, target, to as f32) {
                    self.edit_with(e, true);
                }
            }
        }
        self.turning = false;
        let now = value(self)?;
        let knob = self.knob_on(c.track, target)?;
        let on = c.track.and_then(|t| self.project.tracks.get(usize::from(t)));
        let on = on.map_or(String::new(), |t| format!("{}: ", t.name));
        let (is, status) = (knob.to_unit(now), format!("{on}{label} {}", knob.format(now)));
        self.set_status(status);
        Some(is)
    }

    pub fn save_to(&mut self, path: PathBuf) {
        // Saving to another file moves the session there, lock and all; a
        // file another session has open is refused.
        let moving = self.lock.as_ref().is_none_or(|l| !l.is_for(&path));
        let (lock, unlocked) = match self.save_check(&path, moving) {
            Ok(taken) => taken,
            Err(e) => return self.set_status(format!("Not saved: {e}")),
        };
        let shown = self.shown(&path);
        let failed = self.sync_for_save();
        match self.project.save(&path) {
            Ok(()) => {
                // A state that could not be saved, or saved before its
                // plugin had a value sent to it, is still unsaved.
                self.dirty = !failed.is_empty() || self.unsettled;
                if unlocked.is_some() {
                    // Another session may have the file there, and its
                    // autosave: this one stops autosaving instead.
                    self.autosave.discard();
                    self.autosave = Autosave::default();
                } else {
                    self.autosave.saved(&path, self.revision);
                }
                self.set_status(match (unlocked, failed.first()) {
                    (_, Some(f)) => format!("Saved {shown}, but {f}; its last saved state was kept"),
                    (Some(why), None) => {
                        format!("Saved {shown}, but {why}; another session could open it too, and it is not autosaved")
                    }
                    (None, None) => format!("Saved {shown}"),
                });
                self.saved_files = files_of(&self.project);
                self.path = Some(path);
                // The old project is let go of even if the new one could
                // not be locked.
                if moving {
                    self.lock = lock;
                }
            }
            Err(e) => self.set_status(format!("Save failed: {shown}: {e}")),
        }
    }

    /// The files the undo history or the project's saved file still play,
    /// besides those the project does: nothing is written over them.
    fn kept_files(&self) -> Vec<String> {
        // Steps share their tracks' lists: each list is gone through once.
        let mut lists = std::collections::HashSet::new();
        let mut files: std::collections::HashSet<&str> = self.saved_files.iter().map(String::as_str).collect();
        for c in self.undo.iter().chain(&self.redo) {
            for m in c.meta_before.tracks.iter().chain(&c.meta_after.tracks) {
                files.extend(m.sample.as_deref());
                if lists.insert(Arc::as_ptr(&m.zones).cast::<()>()) {
                    files.extend(m.zones.iter().map(|z| z.path.as_str()));
                }
                for l in [&m.clips, &m.takes] {
                    if lists.insert(Arc::as_ptr(l).cast::<()>()) {
                        files.extend(l.iter().map(|c| c.path.as_str()));
                    }
                }
            }
        }
        files.into_iter().map(str::to_string).collect()
    }

    /// Why an export to `path` is refused, if it is
    /// ([`render::check_destination_keeping`]).
    fn check_destination(&self, path: &Path) -> Result<(), String> {
        let kept = self.kept_files();
        render::check_destination_keeping(&self.project, self.path.as_deref(), path, kept.iter().map(String::as_str))
    }

    /// Why saving to `path` is refused, if it is: a file the project needs,
    /// a project another session has open, or one with the autosave of a
    /// session that did not end, which saving would delete. Otherwise the
    /// lock taken when `moving` there, or why it could not be taken.
    fn save_check(&self, path: &Path, moving: bool) -> Result<(Option<Lock>, Option<String>), String> {
        let kept = self.kept_files();
        render::check_overwrite_keeping(&self.project, None, path, kept.iter().map(String::as_str))
            .map_err(|e| format!("{} {e}", self.shown(path)))?;
        if !moving {
            return Ok((None, None));
        }
        let taken = match Lock::acquire(path) {
            Ok(l) => (Some(l), None),
            Err(e @ lock::Error::Held(_)) => return Err(e.describe(path)),
            // Saving matters more than locking; the save reports a
            // directory it cannot write to.
            Err(e) => (None, Some(e.describe(path))),
        };
        // This session's own autosave is replaced by the save, as always.
        let other = autosave::path_for(Some(path)).filter(|a| self.autosave.path() != Some(a.as_path()));
        if other.is_some() && autosave::pending(path) {
            let name = path.display();
            return Err(format!(
                "{name} has an autosave of a session that did not end; open {name} to recover it first"
            ));
        }
        Ok(taken)
    }

    /// The export source, with `Pattern` meaning the pattern being edited.
    fn export_render_source(&self) -> Source {
        match self.export_source {
            Source::Pattern(_) => Source::Pattern(self.pattern as u8),
            s => s,
        }
    }

    fn export_source_label(&self) -> String {
        match render::resolve(&self.project, self.export_render_source()) {
            Source::Song => "song".into(),
            Source::Region => {
                self.project.active_loop().and_then(|r| self.project.range_name(r)).unwrap_or("loop region".into())
            }
            Source::Pattern(p) => format!("pattern {}", pattern_name(p)),
            Source::Auto => unreachable!("resolved"),
        }
    }

    /// Exports to `path`, replacing a file there.
    pub fn export_to(&mut self, path: &Path) {
        self.export(path, true);
    }

    /// Exports to `path`, or to the first free name after it if a file is
    /// there by the time the export is written.
    pub fn export_new(&mut self, path: &Path) {
        self.export(path, false);
    }

    /// What a WAV export renders.
    fn export_options(&self) -> RenderOptions {
        RenderOptions {
            sample_rate: self.sample_rate,
            loops: self.export_loops,
            source: self.export_render_source(),
            ..Default::default()
        }
    }

    fn export(&mut self, path: &Path, replace: bool) {
        let failed = self.sync_states();
        if let Err(e) = self.check_destination(path) {
            return self.set_status(format!("Not exported: {} {e}", self.shown(path)));
        }
        if crate::smf::is_midi_path(path) {
            let loops = self.export_loops;
            if loops > crate::smf::MAX_LOOPS {
                let max = crate::smf::MAX_LOOPS;
                return self.set_status(format!("A MIDI file takes at most {max} repeats, not {loops}"));
            }
            let source = self.export_render_source();
            match crate::smf::save(&self.project, source, loops, path) {
                Ok(()) => {
                    let what = self.export_source_label();
                    let passes = if loops == 1 { String::new() } else { format!(" ×{loops}") };
                    self.set_status(format!("Exported {what}{passes} as a MIDI file to {}", self.shown(path)));
                }
                Err(e) => self.set_status(format!("Export failed: {e}")),
            }
            return;
        }
        let opts = self.export_options();
        if let Err(e) = render::check_length(&self.project, &opts, self.export_format) {
            return self.set_status(format!("Not exported: {e}"));
        }
        // A track whose sample did not load would be silent in the file.
        let missing =
            self.project.tracks.iter().flat_map(TrackData::sample_paths).find(|p| !self.bank.contains_key(*p));
        if let Some(p) = missing {
            // Loading puts a file in as the selected track's sample, not as a
            // zone: the hint names the track whose sample it is.
            let owner = self.project.tracks.iter().find(|t| t.sample.as_deref() == Some(p));
            let why = match owner {
                Some(t) => {
                    let load = self.k(Action::LoadSample);
                    format!("the sample {p} of {} is missing; {load} on that track loads it again", t.name)
                }
                None => format!("the zone file {p} is missing; put it back and open the project again"),
            };
            return self.set_status(format!("Not exported: {why}"));
        }
        let mut plugins: Box<dyn render::PluginSource> = if self.project.plugin_places().is_empty() {
            Box::new(render::NoPlugins)
        } else {
            match self.plugins.catalog() {
                // SAFETY: the editor's catalog, which its maker promised to
                // trust, on the editor's thread, which plays CLAP's main
                // thread. The export's host is its own, so its requests
                // are not the editor's.
                Some(c) => Box::new(unsafe { render::CatalogPlugins::new(c.clone()) }),
                None => return self.set_status(format!("Not exported: {}", self.plugins.why_no_catalog())),
            }
        };
        if render::plays_clips(&self.project, opts.source) {
            let missing =
                self.project.tracks.iter().flat_map(TrackData::clip_paths).find(|p| !self.clip_bank.contains_key(*p));
            if let Some(p) = missing {
                return self.set_status(format!(
                    "Not exported: the clip file {p} is missing; put it back and open the project again"
                ));
            }
            if let Some(e) =
                self.project.short_clip(&self.clip_bank, render::entries_played(&self.project, opts.source))
            {
                return self.set_status(format!("Not exported: {e}"));
            }
        }
        // A file another program puts at the name meanwhile is kept: the
        // export takes the next free name the project does not give a file.
        let named = self.named_files();
        let started = Instant::now();
        let samples = self.track_samples();
        let mut meter = ExportMeter::new(self.sample_rate);
        // The plugins playing live are served while it renders: what they
        // ask of the main thread cannot wait for the whole export.
        let (live, mut asked) = (&mut self.plugins, Vec::new());
        let mut served = Instant::now();
        let create = if replace { wav::FileWriter::create_over } else { wav::FileWriter::create };
        let result = create(path, 2, self.sample_rate, self.export_format).and_then(|mut file| {
            let frames =
                render::render_into(&self.project, &samples, &self.clip_bank, &opts, &mut *plugins, &mut |b| {
                    asked.extend(live.poll());
                    // Their timers, descriptors and windows too, as often as a
                    // frame is drawn.
                    if served.elapsed() >= FRAME {
                        served = Instant::now();
                        let (fds, round) = live.fds();
                        let mut wake = Wake { fds, ..Wake::default() };
                        // One that cannot be checked waits for the next frame.
                        let _ = term::check_descriptors(&mut wake);
                        live.serve_main_thread(&wake.ready, round);
                    }
                    meter.push(b);
                    file.write(b)
                })?;
            let (stats, to) =
                if replace { (file.finish()?, path.to_path_buf()) } else { file.finish_new_except(named)? };
            Ok((frames, stats, to))
        });
        self.bring_home();
        self.serve_plugins(asked);
        match result {
            Ok((frames, stats, to)) => {
                let secs = frames as f32 / self.sample_rate as f32;
                let clip = if stats.clipped > 0 {
                    format!(", {} samples CLIPPED - lower the master", stats.clipped)
                } else {
                    String::new()
                };
                // A plugin whose state could not be saved played as last
                // saved.
                let stale = failed.first().map_or(String::new(), |f| format!("; {f}, so it played as last saved"));
                self.set_status(format!(
                    "Exported {:.1} s {} to {} in {:.2} s ({}{clip}){stale}",
                    secs,
                    self.export_format.label(),
                    self.shown(&to),
                    started.elapsed().as_secs_f32(),
                    meter.finish().summary(),
                ));
            }
            Err(e) => self.set_status(format!("Export failed: {e}")),
        }
    }

    // ---------------------------------------------------------------- drawing

    /// Records that `target` is drawn on row `y` from `x` for `width` cells.
    fn hit(&self, x: u16, y: u16, width: u16, target: Target) {
        self.hits.borrow_mut().push(Hit { x, y, width, target });
    }

    /// What the last frame drew at `(x, y)`; of overlapping spans, the one
    /// drawn last.
    fn target_at(&self, x: u16, y: u16) -> Option<Target> {
        let hits = self.hits.borrow();
        hits.iter().rev().find(|h| h.y == y && x >= h.x && x - h.x < h.width).map(|h| h.target)
    }

    pub fn draw(&self, s: &mut Screen) {
        self.hits.borrow_mut().clear();
        s.set_canvas(self.style(Role::Canvas));
        s.clear();
        let (w, h) = (s.width(), s.height());
        self.hidden.set(w < MIN_W || h < MIN_H);
        if self.hidden.get() {
            s.put(0, 0, &format!("TINVO needs at least {MIN_W}x{MIN_H} (now {w}x{h})"), self.style(Role::Warning));
            s.put(0, 1, "Keys and clicks wait until it is larger", self.style(Role::Hint));
            return;
        }
        if let Mode::Help(top) = self.mode {
            self.draw_help(s, top);
            return;
        }
        if let Mode::Devices(p) = &self.mode {
            self.draw_devices(s, p);
            return;
        }
        if let Mode::MidiInputs(p) = &self.mode {
            self.draw_midi(s, p);
            return;
        }
        if let Mode::Plugins(p) = &self.mode {
            self.draw_plugins(s, p);
            return;
        }
        if let Mode::Sounds(p) = &self.mode {
            self.draw_sounds(s, p);
            return;
        }
        if matches!(self.mode, Mode::Settings | Mode::Prompt(PromptKind::Style(_), _)) {
            self.draw_settings(s);
            return;
        }
        self.draw_header(s, w);
        let params_rows = self.params_rows(w, h);
        // header, ruler, separator, params block, status line
        let track_rows = h.saturating_sub(2 + 1 + params_rows + 1).max(1);
        if self.clip_view {
            self.draw_clips(s, w, track_rows);
        } else if self.song_view {
            self.draw_song(s, w, track_rows);
        } else if self.auto_view && self.track < self.track_count() {
            self.draw_auto(s, w, track_rows);
        } else if self.roll_active() {
            self.draw_roll(s, w, track_rows);
        } else {
            self.draw_grid(s, w, track_rows);
        }
        let sep_y = 2 + track_rows;
        self.draw_params(s, w, sep_y);
        self.draw_status(s, w, h - 1);
    }

    fn draw_header(&self, s: &mut Screen, w: u16) {
        let bar = self.style(Role::Header);
        s.fill(0, 0, w, ' ', bar);
        let mut x = s.put(0, 0, " TINVO ", bar.bold());
        let (txt, st) = if self.playing { ("▶ PLAY ", self.style(Role::HeaderPlay)) } else { ("■ STOP ", bar) };
        let n = s.put(x, 0, txt, st);
        self.hit(x, 0, n, Target::Play);
        x += n;
        let file = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or("untitled".into(), |n| n.to_string_lossy().into_owned());
        let playing = match self.play_pos {
            Some(PlayPosition { entry: Some(e), pattern, .. }) => {
                format!("song {}/{} ({})  ", e + 1, self.project.song.len(), pattern_name(pattern))
            }
            Some(p) if usize::from(p.pattern) != self.pattern => format!("playing {}  ", pattern_name(p.pattern)),
            _ => String::new(),
        };
        let dirty = if self.dirty { "*" } else { "" };
        let (pattern, division, meter) = (
            pattern_name(self.pattern as u8),
            self.project.divisions[self.pattern].name(),
            self.project.meters[self.pattern].name(),
        );
        // Swing is shown at its least too, for the wheel to raise it.
        let full = [
            (self.tempo_label(), Target::Tempo),
            (format!("swing {:.0}%  ", self.project.swing), Target::Swing),
            (format!("pattern {pattern}"), Target::Pattern),
            (format!(" · {} steps", self.pattern_len()), Target::Length),
            (format!(" of {division}"), Target::Division),
            (format!(" in {meter}  "), Target::Meter),
        ];
        let compact = [
            (format!(" {:.0} BPM ", self.tempo_now()), Target::Tempo),
            (format!("sw {:.0}% ", self.project.swing), Target::Swing),
            (format!("pat {pattern}"), Target::Pattern),
            (format!(" ·{}", self.pattern_len()), Target::Length),
            (format!(" {division}"), Target::Division),
            (format!(" {meter} "), Target::Meter),
        ];
        // The full labels while they leave room for the file's name, the
        // meter and what is being recorded; else the short ones.
        let width = |c: &[(String, Target)]| c.iter().map(|(t, _)| screen::text_width(t)).sum::<usize>() as u16;
        let roomy = |c: &[(String, Target)]| x + width(c) + HEADER_ROOM <= w;
        // The scale joins them where there is room for it too, before the
        // labels are whole.
        let labels = match self.project.scale.map(Scale::name) {
            Some(k) => {
                let with = |c: &[(String, Target)], label: String| [c, &[(label, Target::Scale)]].concat();
                let (whole, short) = (with(&full, format!("{k}  ")), with(&compact, format!("{k} ")));
                [whole, short, full.to_vec()].into_iter().find(|c| roomy(c))
            }
            None => Some(full.to_vec()).filter(|c| roomy(c)),
        };
        for (text, target) in labels.unwrap_or_else(|| compact.to_vec()) {
            let n = s.put(x, 0, &text, bar);
            self.hit(x, 0, n, target);
            x += n;
        }
        // What is right of the controls is for the news below; it may cover
        // the file's name, never a control.
        let controls = x;
        let short_term = self.loudness[1];
        let lufs = if short_term.is_nan() { String::new() } else { format!("{short_term:.1} LUFS  ") };
        let rec = match (&self.take, self.count_in, &self.note_rec) {
            (Some(t), ..) => {
                let secs = t.recorder.seconds();
                let level = if t.level > 0.0 { format!("{:.0} dB", gain_to_db(t.level)) } else { "-inf".into() };
                format!("● REC {}:{:04.1} IN {level}  ", (secs / 60.0) as u32, secs % 60.0)
            }
            (None, Some((beat, beats)), _) => format!("COUNT {beat}/{beats}  "),
            (None, None, Some(_)) => "● REC NOTES  ".to_string(),
            _ if self.reworking.is_some() => {
                let done = |r: &Reworking| format!("{} {:.0}%  ", r.work.doing(), 100.0 * r.job.done());
                self.reworking.as_ref().map_or(String::new(), done)
            }
            _ if self.step_entry => "REC  ".to_string(),
            _ => String::new(),
        };
        // What has to be seen whatever the width: that it records.
        let rec_short = match (&self.take, self.count_in, &self.note_rec) {
            (Some(_), ..) | (None, None, Some(_)) => "● REC ",
            (None, Some(_), _) => "COUNT ",
            _ if self.step_entry => "REC ",
            _ => "",
        };
        let midi = match (&self.midi_input, self.midi_seen) {
            (None, _) => "",
            (Some(_), Some(t)) if t.elapsed() < Duration::from_millis(150) => "MIDI●  ",
            (Some(_), _) => "MIDI○  ",
        };
        let midi = if self.metronome == Metronome::On { format!("CLICK  {midi}") } else { midi.to_string() };
        let cpu = format!("CPU {:4.1}%  ", self.cpu * 100.0);
        let meter_w = 10u16;
        let room = w.saturating_sub(controls);
        // The meter gives way to the recording's mark and the unsaved one.
        let must = screen::text_width(rec_short) as u16 + screen::text_width(dirty) as u16 + 1;
        let meter = room > meter_w + must;
        let end = if meter { w - meter_w - 1 } else { w };
        // The file's name keeps some room too: the news beside it gives way,
        // all but the recording's mark.
        let name_room = screen::text_width(&file).min(HEADER_NAME);
        // The longest that fits: recording comes first, then the CPU, the
        // loudness and the device.
        let right = [
            format!(" {rec}{midi}{lufs}{}  {cpu}", self.audio_label),
            format!(" {rec}{midi}{lufs}{cpu}"),
            format!(" {rec}{midi}{cpu}"),
            format!(" {rec}{midi}"),
            format!(" {rec}"),
            format!(" {rec_short}"),
        ]
        .into_iter()
        .enumerate()
        .find(|(i, r)| {
            let name = if *i == 5 { 0 } else { name_room };
            screen::text_width(r) + screen::text_width(dirty) + name <= usize::from(end.saturating_sub(controls))
        })
        .map(|(_, r)| r)
        .filter(|r| !r.trim().is_empty());
        let rx = right.as_ref().map_or(end, |r| end - screen::text_width(r) as u16);
        // The file's name in what is left, its end cut off rather than the
        // unsaved mark.
        let space = usize::from(rx.saturating_sub(controls)).saturating_sub(screen::text_width(dirty) + 1);
        // What plays goes before the name is cut; the grid shows it too.
        let whole = format!("{playing}{file}");
        let name = if screen::text_width(&whole) <= space {
            whole
        } else if screen::text_width(&file) <= space {
            file
        } else if space >= 2 {
            screen::shorten(&file, space).into_owned()
        } else {
            String::new()
        };
        s.put(controls, 0, &format!("{name}{dirty} "), bar);
        if let Some(right) = right {
            s.put(rx, 0, &right, bar);
        }
        self.hit(controls, 0, w - controls, Target::Inert);
        if meter {
            let peak = self.master_meter[0].max(self.master_meter[1]);
            self.draw_meter(s, w - meter_w - 1, 0, meter_w, peak, bar.bg);
        }
    }

    /// A prompt's label, `what` then `help` then `end` on its line when
    /// that leaves room to type; else `what` and `end` there, and `help`
    /// on the line above (row `y - 1` of a screen `w` wide), so it is
    /// still seen.
    fn prompt_with_help(&self, s: &mut Screen, y: u16, w: u16, what: &str, help: &str, end: &str) -> String {
        let long = format!("{what} {help}{end}");
        if screen::text_width(&long) + MIN_INPUT <= usize::from(w) {
            return long;
        }
        if y > 0 {
            let style = self.style(Role::Hint);
            s.fill(0, y - 1, w, ' ', style);
            s.put(0, y - 1, help, style);
        }
        format!("{what}{end}")
    }

    /// Whether synth track `t` is set to play its own wavetable file, on an
    /// oscillator playing a table, and has none.
    fn wants_wavetable_file(&self, t: &TrackData) -> bool {
        let specs = InstrumentKind::Synth.params();
        // The base value, or any an automation lane takes it to.
        let shows = |id: &str, text: &str| {
            specs.iter().position(|s| s.id == id).is_some_and(|i| {
                let lane = Some(LaneTarget::Track(2 + i as u8));
                let points =
                    t.lanes.iter().filter(|l| l.target == lane).flat_map(|l| l.points.iter().flatten().flatten());
                std::iter::once(&t.params[i]).chain(points).any(|&v| specs[i].format(v) == text)
            })
        };
        t.sample.is_none() && shows("wavetable", "file") && (shows("osc1_wave", "table") || shows("osc2_wave", "table"))
    }

    /// The tempo playing now: the entry's, while a song with tempo points
    /// plays, else the set one.
    fn tempo_now(&self) -> f64 {
        let p = &self.project;
        match self.play_pos {
            Some(PlayPosition { entry: Some(e), pulse, .. })
                if p.has_tempo_points() && usize::from(e) < p.song.len() =>
            {
                p.tempo_in_entry(usize::from(e), u64::from(pulse))
            }
            _ => f64::from(p.tempo),
        }
    }

    /// The tempo in the top bar: the set tempo, and while the song's tempo
    /// points set another, that one first.
    fn tempo_label(&self) -> String {
        let (now, set) = (self.tempo_now(), f64::from(self.project.tempo));
        if (now - set).abs() >= 0.5 { format!(" {now:.0} BPM (set {set:.0})  ") } else { format!(" {set:.0} BPM  ") }
    }

    fn visible_steps(&self, w: u16) -> (usize, usize) {
        let len = self.pattern_len();
        let cap = usize::from((w - LEFT) / CELL).max(1);
        let first = (self.step / cap) * cap;
        (first, (first + cap).min(len))
    }

    /// Beat labels and the playhead marker above the step columns.
    fn draw_ruler(&self, s: &mut Screen, w: u16) {
        s.put(LEFT - 1, 1, "│", self.style(Role::Dim));
        let (first, last) = self.visible_steps(w);
        self.hit(LEFT, 1, (last - first) as u16 * CELL, Target::Ruler);
        for (x, label) in ruler_labels(&self.beats(first, last)) {
            s.put(x, 1, &label, self.style(Role::Beat));
        }
        for (col, i) in (first..last).enumerate() {
            let x = LEFT + col as u16 * CELL;
            if self.play_step(self.track) == Some(i) {
                s.put(x + 2, 1, "▼", self.style(Role::Playhead));
            }
        }
    }

    /// Pitches sounding at each step of the edited pattern because an
    /// earlier note there is still held. A note longer than what is left of
    /// the pattern holds into its first steps, as it sounds when the pattern
    /// repeats.
    fn held_notes(&self) -> [u128; MAX_STEPS] {
        let t = &self.project.tracks[self.track];
        let len = self.pattern_len();
        let mut held = [0u128; MAX_STEPS];
        for (j, step) in t.steps[self.pattern].iter().enumerate().take(len) {
            let Some(st) = step.filter(|st| st.ratchet == 1) else { continue };
            let mask = st.notes().fold(0u128, |m, n| m | 1 << n);
            for k in 1..usize::from(st.length).min(len) {
                held[(j + k) % len] |= mask;
            }
        }
        held
    }

    fn draw_roll(&self, s: &mut Screen, w: u16, rows: u16) {
        let dim = self.style(Role::Dim);
        let t = &self.project.tracks[self.track];
        let title = view_title("Piano roll", &t.name, &self.k(Action::PianoRoll));
        s.put(1, 1, &title, self.style(Role::Title));
        self.draw_ruler(s, w);
        let (first, last) = self.visible_steps(w);
        let held = self.held_notes();
        let song_line = self.song_line_shown(rows);
        if song_line {
            self.draw_song_line(s, w, 1 + rows);
        }
        // The view starts with the cursor pitch in the middle and scrolls
        // only as far as the cursor leaves it.
        let rows = (rows - u16::from(song_line)).min(128);
        let note = u16::from(self.roll_note);
        let top = match self.roll_top.get().map(u16::from) {
            None => note + rows / 2,
            Some(t) if note > t => note,
            Some(t) if note + rows <= t => note + rows - 1,
            Some(t) => t,
        }
        .clamp(rows - 1, 127);
        self.roll_top.set(Some(top as u8));
        let scale = self.scale_on(self.track);
        for row in 0..rows {
            let y = 2 + row;
            let pitch = (top - row) as u8;
            self.hit(0, y, LEFT, Target::Pitch(pitch));
            let black = matches!(pitch % 12, 1 | 3 | 6 | 8 | 10);
            let in_scale = scale.map(|k| k.contains(pitch));
            let label_style = if pitch == self.roll_note {
                self.style(Role::PitchCursor)
            } else if pitch % 12 == 0 {
                self.style(Role::PitchC)
            } else if in_scale == Some(true) {
                self.style(Role::InScale)
            } else {
                dim
            };
            s.put(LEFT - 6, y, &format!("{:>4}", note_name(pitch)), label_style);
            // Told by a mark as well as its colour, also under the cursor.
            if in_scale == Some(true) {
                s.put(LEFT - 2, y, "•", self.style(Role::InScale));
            }
            // The rows to keep to stand out: with a scale, its own rather
            // than the white keys'.
            let faded = in_scale.map_or(black, |k| !k);
            s.put(LEFT - 1, y, if black { "▌" } else { "│" }, dim);
            for (col, i) in (first..last).enumerate() {
                let x = LEFT + col as u16 * CELL;
                let step = t.steps[self.pattern][i];
                let (text, mut st) = match step {
                    Some(sp) if sp.has_note(pitch) => {
                        let (block, role) = match in_scale {
                            Some(false) => ('□', Role::OffScale),
                            _ if sp.chance < 100 => ('▒', Role::Chance),
                            _ => ('■', Role::Note),
                        };
                        let r = if sp.ratchet > 1 { char::from(b'0' + sp.ratchet) } else { block };
                        (format!("{block}{block}{r}"), self.style(role))
                    }
                    _ if held[i] >> pitch & 1 == 1 => ("───".to_string(), self.style(Role::Held)),
                    _ if faded => (" · ".to_string(), self.style(Role::BlackKey)),
                    _ if self.beat_at(i).is_some() => (" · ".to_string(), self.style(Role::Beat)),
                    _ => (" · ".to_string(), dim),
                };
                // A note outside the scale keeps its own background, which
                // its colour is read on.
                if self.play_step(self.track) == Some(i) && st.bg == Color::Default {
                    st.bg = self.style(Role::PlayColumn).bg;
                }
                if i == self.step && pitch == self.roll_note {
                    st = self.style(Role::Cursor);
                } else if i == self.step && st.bg == Color::Default {
                    st.bg = self.style(Role::CursorColumn).bg;
                }
                s.put(x, y, &text, st);
                self.hit(x, y, CELL, Target::Note(i, pitch));
            }
        }
    }

    /// The selected track's lanes over the steps of the edited pattern:
    /// bright cells are points, dim ones the value in force.
    fn draw_auto(&self, s: &mut Screen, w: u16, rows: u16) {
        const GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let t = &self.project.tracks[self.track];
        let dim = self.style(Role::Dim);
        // From the panel, A gives a parameter a lane: the way back to the
        // grid starts with leaving the panel.
        let back = match self.focus {
            Focus::Params => format!("{} {}", self.k(Action::Focus), self.k(Action::Automate)),
            _ => self.k(Action::Automate),
        };
        let title = view_title("Automation", &t.name, &back);
        s.put(1, 1, &title, self.style(Role::Title));
        self.draw_ruler(s, w);
        let (first, last) = self.visible_steps(w);
        // The lanes that fit, scrolled to keep the selected one in view.
        let fit = usize::from(rows).max(1);
        let top = self.lane.saturating_sub(fit - 1);
        for (k, l) in t.lanes.iter().enumerate().skip(top).take(fit) {
            let y = 2 + (k - top) as u16;
            let selected = k == self.lane;
            s.put(0, y, if selected { "▸" } else { " " }, self.style(Role::Selected));
            let knob = l.target.and_then(|x| self.lane_knob(x));
            let how = if l.ramp { "ramp" } else { "hold" };
            let label = match (&knob, l.target) {
                (Some(kn), _) => format!("{} {} {how}", k + 1, screen::pad(&kn.label(), 16)),
                (None, Some(LaneTarget::Plugin { id, .. })) => {
                    format!("{} {} {how}", k + 1, screen::pad(&format!("parameter {id}"), 16))
                }
                (None, _) => format!("{} (free)", k + 1),
            };
            s.put(1, y, &label, self.style(if selected { Role::SelectedName } else { Role::Text }));
            s.put(LEFT - 1, y, "│", dim);
            self.hit(0, y, LEFT, Target::Lane(k));
            for (col, i) in (first..last).enumerate() {
                let x = LEFT + col as u16 * CELL;
                let value = knob.as_ref().and_then(|kn| kn.value_at(l, self.pattern, self.pattern_len(), i));
                let glyph = |v: f32| GLYPHS[(knob.as_ref().map_or(0.0, |kn| kn.to_unit(v)) * 7.0).round() as usize];
                let (text, mut st) = match (l.points[self.pattern][i], value) {
                    (Some(_), Some(v)) => (format!(" {} ", glyph(v)), self.style(Role::Point)),
                    (None, Some(v)) => (format!(" {} ", glyph(v)), self.style(Role::Value)),
                    // A plugin's not playing: where its points are.
                    (Some(_), None) => (" • ".to_string(), self.style(Role::Point)),
                    _ if self.beat_at(i).is_some() => (" · ".to_string(), self.style(Role::Beat)),
                    _ => (" · ".to_string(), dim),
                };
                if self.play_step(self.track) == Some(i) {
                    st.bg = self.style(Role::PlayColumn).bg;
                }
                if selected && i == self.step {
                    st = self.style(Role::Cursor);
                }
                s.put(x, y, &text, st);
                self.hit(x, y, CELL, Target::Point(k, i));
            }
        }
        let info_y = 2 + MAX_LANES as u16 + 1;
        if info_y < 2 + rows {
            let l = &t.lanes[self.lane];
            let info = match (l.target, l.target.and_then(|x| self.lane_knob(x))) {
                (None, _) => format!(
                    "Free lane. In the parameter panel ({}), {} gives the selected parameter a lane.",
                    self.k(Action::Focus),
                    self.k(Action::Automate)
                ),
                (Some(_), None) => {
                    "A plugin's parameter: its plugin is not playing, so only its points show".to_string()
                }
                (Some(target), Some(kn)) => {
                    let at = format!("{} at step {}: ", kn.label(), self.step + 1);
                    match (l.points[self.pattern][self.step], self.lane_value(self.lane, self.step)) {
                        (Some(v), _) => format!("{at}{} (point)", kn.format(v)),
                        (None, Some(v)) => format!("{at}{} ({})", kn.format(v), if l.ramp { "ramp" } else { "held" }),
                        (None, None) => match self.target_value(target) {
                            Some(v) => format!("{at}knob value {}", kn.format(v)),
                            None => format!("{at}no point"),
                        },
                    }
                }
            };
            s.put(1, info_y, &info, self.style(Role::Beat));
        }
        if self.song_line_shown(rows) {
            self.draw_song_line(s, w, 1 + rows);
        }
    }

    /// Whether the piano roll and the automation view, given `rows` rows,
    /// end with the song line.
    fn song_line_shown(&self, rows: u16) -> bool {
        rows >= SONG_LINE_ROWS && !self.project.song.is_empty()
    }

    /// The selected track through the song, on row `y`: the pattern it
    /// plays in each entry (`-` a rest), bright where that is the pattern
    /// being edited, the entry playing now in the play column's colour.
    /// Entries are shown a screenful at a time, with the one playing, or
    /// else the song cursor's.
    fn draw_song_line(&self, s: &mut Screen, w: u16, y: u16) {
        let p = &self.project;
        let edited = self.pattern as u8;
        let used = (0..p.song.len()).filter(|&e| self.entry_pattern(self.track, e) == Some(edited)).count();
        let label = match used {
            0 => format!("Song: {} in no entry", pattern_name(edited)),
            n => format!("Song: {} in {n} of {} entries", pattern_name(edited), p.song.len()),
        };
        s.put(1, y, &label, self.style(Role::Beat));
        s.put(LEFT - 1, y, "│", self.style(Role::Dim));
        self.hit(0, y, LEFT, Target::Inert);
        let cap = usize::from(w.saturating_sub(LEFT) / 2).max(1);
        let playing = self.play_pos.and_then(|q| q.entry).map(usize::from);
        let first = playing.unwrap_or(self.song_cursor).min(p.song.len() - 1) / cap * cap;
        for (col, e) in (first..(first + cap).min(p.song.len())).enumerate() {
            let x = LEFT + col as u16 * 2;
            let (c, mut st) = match self.entry_pattern(self.track, e) {
                Some(q) if q == edited => (pattern_name(q), self.style(Role::Entry).bold()),
                Some(q) => (pattern_name(q), self.style(Role::Dim)),
                None => ('-', self.style(Role::Dim)),
            };
            if playing == Some(e) {
                st.bg = self.style(Role::PlayColumn).bg;
            }
            s.put(x, y, &format!("{c} "), st);
            self.hit(x, y, 2, Target::SongCell(e));
        }
    }

    /// The song: a line of markers, then the entries as columns: the song's
    /// own row of patterns, and below it what each track plays (`·` the
    /// entry's pattern, a pattern of its own, or `-` a rest). `[` and `]`
    /// mark the loop region, `|` a marker.
    fn draw_song(&self, s: &mut Screen, w: u16, rows: u16) {
        let p = &self.project;
        let secs = p.song_seconds();
        let lp = match p.loop_region {
            Some((a, b)) if p.active_loop().is_some() => format!("loop {}-{}", a + 1, b + 1),
            Some(_) => "loop region past the end".into(),
            None => "no loop".into(),
        };
        let mut title = format!(
            "Song · {} entries · {}:{:02} · {lp}",
            p.song.len(),
            (secs / 60.0).floor() as u64,
            (secs % 60.0).floor() as u64
        );
        let section = p.section(self.song_cursor as u16);
        if let Some(m) = section.and_then(|(a, _)| p.marker_at(a)) {
            title.push_str(&format!(" · in {}", m.name));
        }
        if p.has_tempo_points() && self.song_cursor < p.song.len() {
            let (bpm, slope) = p.entry_tempo(self.song_cursor);
            let end = bpm + slope * p.pattern_pulses(p.song[self.song_cursor]) as f64 / 6.0;
            if slope == 0.0 {
                title.push_str(&format!(" · {bpm:.0} BPM"));
            } else {
                title.push_str(&format!(" · {bpm:.0}→{end:.0} BPM"));
            }
        }
        s.put(1, 1, &screen::shorten(&title, usize::from(w - 1)), self.style(Role::Title));
        let keys = self.key_hints(&[
            (&[Action::Up, Action::Down], "row"),
            (&[Action::SongPrev, Action::SongNext], "pattern"),
            (&[Action::Enter], "repeat"),
            (&[Action::Clear], "remove"),
            (&[Action::LoopStart, Action::LoopEnd], "loop"),
            (&[Action::NoLoop], "no loop"),
            (&[Action::Marker], "marker"),
            (&[Action::PrevMarker, Action::NextMarker], "jump"),
            (&[Action::LoopSection], "loop section"),
            (&[Action::TempoPointDown, Action::TempoPointUp], "tempo"),
            (&[Action::TempoPointClear], "no tempo"),
            (&[Action::TempoRamp], "ramp"),
            (&[Action::Play], "play"),
        ]);
        let keys = fit_hints(&keys, &format!("{} grid", self.k(Action::SongView)), usize::from(w - 1));
        // On its own row, below the Tempo row.
        if rows > 3 {
            s.put(1, 1 + rows, &keys, self.style(Role::Dim));
        }
        if p.song.is_empty() {
            let hint = format!(
                "The song is empty. {} adds pattern {}.",
                self.k(Action::Enter),
                pattern_name(self.pattern as u8)
            );
            s.put(2, 3, &hint, self.style(Role::Warning));
            return;
        }
        let marker_style = self.style(Role::Marker);
        if p.markers.is_empty() {
            let hint = format!("No markers. {} names the entry under the cursor.", self.k(Action::Marker));
            s.put(1, 2, &hint, self.style(Role::Dim));
        } else {
            let mut x = 1;
            for (i, m) in p.markers.iter().enumerate() {
                let text = format!("|{} {}", m.name, m.entry + 1);
                let width = s.put(x, 2, &text, marker_style);
                self.hit(x, 2, width, Target::Marker(i));
                x = x.saturating_add(width + 2);
            }
        }
        // Entries are shown a screenful at a time, like steps in the grid.
        let cap = usize::from(w.saturating_sub(SONG_LEFT + 1) / 4).max(1);
        let first = (self.song_cursor / cap) * cap;
        let last = (first + cap).min(p.song.len());
        let loop_region = p.active_loop();
        let playing = self.play_pos.and_then(|q| q.entry).map(usize::from);
        let row = self.song_row.min(self.track_count());
        let dim = self.style(Role::Dim);
        let label = |r: usize| if r == row { Role::SelectedName } else { Role::Text };
        s.put(0, 3, if row == 0 { "▸" } else { " " }, self.style(Role::Selected));
        s.put(1, 3, "   Song", self.style(label(0)));
        s.put(1, 4, if p.tempo_ramp { "   Tempo ramp" } else { "   Tempo" }, self.style(Role::Text));
        for (col, i) in (first..last).enumerate() {
            let x = SONG_LEFT + col as u16 * 4;
            let (text, mut st) = match p.tempo_points[i] {
                Some(bpm) => (format!("{bpm:>3.0} "), self.style(Role::Entry)),
                None if p.entry_tempo(i).1 != 0.0 => (" ~ ".to_string(), dim),
                None => (" · ".to_string(), dim),
            };
            if playing == Some(i) {
                st.bg = self.style(Role::PlayColumn).bg;
            }
            s.put(x, 4, &text, st);
            self.hit(x, 4, 4, Target::TempoPoint(i));
        }
        // The track rows below the song's, scrolled to keep the cursor's.
        let visible = usize::from(rows.saturating_sub(4));
        let top = row.saturating_sub(visible).min(self.track_count().saturating_sub(visible));
        for (k, t) in (top..self.track_count().min(top + visible)).enumerate() {
            let y = 5 + k as u16;
            s.put(0, y, if row == t + 1 { "▸" } else { " " }, self.style(Role::Selected));
            s.put(1, y, &format!("{:>2} {}", t + 1, screen::pad(&p.tracks[t].name, 10)), self.style(label(t + 1)));
            for (col, i) in (first..last).enumerate() {
                let x = SONG_LEFT + col as u16 * 4;
                let (text, mut st) = match p.part(t, i) {
                    Part::Follow => (" · ".to_string(), dim),
                    Part::Pattern(q) => (format!(" {} ", pattern_name(q)), self.style(Role::Entry)),
                    Part::Rest => (" - ".to_string(), dim),
                };
                if playing == Some(i) {
                    st.bg = self.style(Role::PlayColumn).bg;
                }
                if i == self.song_cursor && row == t + 1 {
                    st = self.style(Role::Cursor);
                }
                s.put(x, y, &text, st);
                self.hit(x, y, 4, Target::Part(i, t));
            }
        }
        for (col, i) in (first..last).enumerate() {
            let pat = p.song[i];
            let (x, y) = (SONG_LEFT + col as u16 * 4, 3);
            let inside = loop_region.is_some_and(|(a, b)| (usize::from(a)..=usize::from(b)).contains(&i));
            let marked = p.marker_at(i as u16).is_some();
            let open = match (loop_region.is_some_and(|(a, _)| usize::from(a) == i), marked) {
                (true, _) => '[',
                (false, true) => '|',
                (false, false) => ' ',
            };
            let close = if loop_region.is_some_and(|(_, b)| usize::from(b) == i) { ']' } else { ' ' };
            let mut st = self.style(if inside { Role::EntryLoop } else { Role::Entry });
            if playing == Some(i) {
                st.bg = self.style(Role::PlayColumn).bg;
            }
            let cursor = i == self.song_cursor && row == 0;
            if cursor {
                st = self.style(Role::Cursor);
            } else if i == self.song_cursor {
                st.bg = self.style(Role::CursorColumn).bg;
            }
            s.put(x, y, &format!("{open}{}{close}", pattern_name(pat)), st);
            if marked && !cursor {
                s.put(x, y, &open.to_string(), marker_style);
            }
            self.hit(x, y, 4, Target::Entry(i));
        }
    }

    /// The clip view: a title naming the clip under the cursor, a ruler of
    /// the song's entries (their patterns) and beats, then a row for each
    /// audio track, its clips drawn as how loud they play in each column
    /// (block characters), where each starts in a colour of its own.
    fn draw_clips(&self, s: &mut Screen, w: u16, rows: u16) {
        let p = &self.project;
        let tl = self.clip_timeline();
        let dim = self.style(Role::Dim);
        let keys = self.key_hints(&[
            (&[Action::Left, Action::Right], "column"),
            (&[Action::Up, Action::Down], "track"),
            (&[Action::Enter], "place"),
            (&[Action::Clear], "remove"),
            (&[Action::ClipEarlier, Action::ClipLater], "move"),
            (&[Action::ClipStartEarlier, Action::ClipStartLater], "start"),
            (&[Action::ClipEndEarlier, Action::ClipEndLater], "end"),
            (&[Action::FadeInShorter, Action::FadeInLonger], "fade in"),
            (&[Action::FadeOutShorter, Action::FadeOutLonger], "fade out"),
            (&[Action::ClipGainDown, Action::ClipGainUp], "gain"),
            (&[Action::ClipZoom], "columns"),
            (&[Action::PrevClip, Action::NextClip], "clip"),
            (&[Action::ClipSplit], "split"),
            (&[Action::TakePrev, Action::TakeNext], "take"),
            (&[Action::ClipStretch], "stretch"),
            (&[Action::ClipTranspose], "transpose"),
            (&[Action::ClipTune], "tune"),
            (&[Action::Record], "record"),
            (&[Action::Play], "play"),
        ]);
        let keys = fit_hints(&keys, &format!("{} grid", self.k(Action::ClipView)), usize::from(w - 1));
        // On its own row, below the tracks.
        if rows > 3 {
            s.put(1, 1 + rows, &keys, dim);
        }
        let selected = self.clip_track();
        let mut title = format!("Clips · columns of {}", clipview::UNITS[self.clip_unit].1);
        if let Some(t) = selected.filter(|_| !tl.is_empty()) {
            let clip = self.cursor_clip(t, &tl).map(|i| &p.tracks[t].clips[i]);
            let what = match clip {
                Some(c) => {
                    let what = clipview::describe(c, self.clip_bank.get(&c.path).map(|a| &**a));
                    // From a take the track keeps: which, of how many.
                    match self.take_of(t, &Timeline::new(p, 1), c) {
                        Some(i) => format!("{what} · take {} of {}", i + 1, p.tracks[t].takes.len()),
                        None => what,
                    }
                }
                None => format!("no clip here ({} places one)", self.k(Action::Enter)),
            };
            // Those anchored past their entry's end, as after the entry got
            // shorter, play nowhere, so are drawn nowhere.
            let hidden = match p.tracks[t].clips.len() - self.clip_spans(t, &tl).len() {
                0 => String::new(),
                n => format!(" ({n} unplayed, past their entry's end)"),
            };
            title.push_str(&format!(" · {}{hidden}: {what}", p.tracks[t].name));
        }
        s.put(1, 1, &screen::shorten(&title, usize::from(w - 1)), self.style(Role::Title));
        let audio: Vec<usize> =
            (0..self.track_count()).filter(|&i| p.tracks[i].kind == InstrumentKind::Audio).collect();
        if audio.is_empty() {
            let hint = format!("No audio tracks. {}, then 0, adds one.", self.k(Action::AddTrack));
            s.put(2, 3, &hint, self.style(Role::Warning));
            return;
        }
        if tl.is_empty() {
            let (song, add) = (self.k(Action::SongView), self.k(Action::Enter));
            let hint = format!("The song is empty. {song} opens the song view, where {add} adds an entry.");
            s.put(2, 3, &hint, self.style(Role::Warning));
            return;
        }
        let here = self.clip_cursor(&tl);
        let cursor_col = tl.column(here.0, here.1);
        // Columns are shown a screenful at a time, like steps in the grid.
        let cap = usize::from(w.saturating_sub(SONG_LEFT + 1)).max(1);
        let first = cursor_col / cap * cap;
        let last = (first + cap).min(tl.columns());
        let playing = self.play_pos.filter(|_| self.playing).and_then(|q| q.entry);
        let play_col = playing.map(|e| tl.column(usize::from(e), u64::from(self.play_pos.map_or(0, |q| q.pulse))));
        let loop_region = p.active_loop();
        s.put(1, 2, "   Song", self.style(Role::Text));
        s.put(SONG_LEFT - 1, 2, "│", dim);
        for (x, col) in (first..last).enumerate() {
            let x = SONG_LEFT + x as u16;
            let Some((e, pulse)) = tl.column_start(col) else { continue };
            let pattern = p.song[e];
            let (ch, mut st) = if pulse == 0 {
                let looped = loop_region.is_some_and(|(a, b)| (usize::from(a)..=usize::from(b)).contains(&e));
                let role = match p.marker_at(e as u16) {
                    Some(_) => Role::Marker,
                    None if looped => Role::EntryLoop,
                    None => Role::Entry,
                };
                // Underlined too, for the loop to be seen without its colour
                // and under a marker's.
                (pattern_name(pattern), self.style(role).underlined(looped))
            } else {
                match p.meters[usize::from(pattern)].beat_at(pulse as u32) {
                    Some((_, 1)) => ('|', self.style(Role::Beat)),
                    Some(_) => ('·', self.style(Role::Beat)),
                    None => (' ', dim),
                }
            };
            if play_col == Some(col) {
                st.bg = self.style(Role::PlayColumn).bg;
            } else if col == cursor_col {
                st.bg = self.style(Role::CursorColumn).bg;
            }
            s.put(x, 2, &ch.to_string(), st);
            self.hit(x, 2, 1, Target::ClipColumn(col));
        }
        // The audio tracks, scrolled to keep the selected one in view.
        let visible = usize::from(rows.saturating_sub(2)).max(1);
        let row = audio.iter().position(|&t| Some(t) == selected).unwrap_or(0);
        let top = (row + 1).saturating_sub(visible);
        for (r, &t) in audio.iter().enumerate().skip(top).take(visible) {
            let y = 3 + (r - top) as u16;
            let track = &p.tracks[t];
            let on = Some(t) == selected;
            s.put(0, y, if on { "▸" } else { " " }, self.style(Role::Selected));
            let room = if track.mute { 8 } else { 10 };
            let name = format!("{:>2} {}", t + 1, screen::pad(&track.name, room));
            s.put(1, y, &name, self.style(if on { Role::SelectedName } else { Role::Text }));
            if track.mute {
                s.put(SONG_LEFT - 2, y, "M", self.style(Role::Mute));
            }
            s.put(SONG_LEFT - 1, y, "│", dim);
            self.hit(0, y, SONG_LEFT, Target::ClipCell(t, cursor_col));
            let spans = self.clip_spans(t, &tl);
            let under = if on { self.cursor_clip(t, &tl) } else { None };
            for (x, col) in (first..last).enumerate() {
                let x = SONG_LEFT + x as u16;
                let Some((t0, t1)) = tl.column_span(col) else { continue };
                let (ch, mut st) = match clipview::owner(&spans, t0, t1).map(|i| spans[i]) {
                    None => (' ', dim),
                    Some(span) => {
                        let c = &track.clips[span.index];
                        match self.clip_bank.get(&c.path) {
                            None => ('?', self.style(Role::Warning)),
                            Some(a) => {
                                let role = match (t0..t1).contains(&span.start) {
                                    true => Role::ClipStart,
                                    false if under == Some(span.index) => Role::ClipSelected,
                                    false => Role::Clip,
                                };
                                (clipview::glyph(clipview::level(c, a, &span, t0, t1)), self.style(role))
                            }
                        }
                    }
                };
                if track.mute && ch != ' ' {
                    st.fg = self.style(Role::Muted).fg;
                }
                if play_col == Some(col) {
                    st.bg = self.style(Role::PlayColumn).bg;
                }
                if on && col == cursor_col {
                    st = self.style(Role::Cursor);
                }
                s.put(x, y, &ch.to_string(), st);
                self.hit(x, y, 1, Target::ClipCell(t, col));
            }
        }
    }

    fn draw_grid(&self, s: &mut Screen, w: u16, rows: u16) {
        let dim = self.style(Role::Dim);
        // Column positions match the track rows drawn below.
        s.put(1, 1, " # Track        Type", dim);
        s.put(26, 1, "M S", dim);
        s.put(30, 1, "Level", dim);
        self.draw_ruler(s, w);
        let (first, last) = self.visible_steps(w);

        let n = self.track_count();
        if n == 0 {
            let hint = format!("No tracks. Press '{}' to add one.", self.k(Action::AddTrack));
            s.put(2, 2, &hint, self.style(Role::Warning));
            return;
        }
        let visible = usize::from(rows);
        let top = if self.track < visible { 0 } else { self.track + 1 - visible };
        for (row, ti) in (top..n.min(top + visible)).enumerate() {
            let y = 2 + row as u16;
            let t = &self.project.tracks[ti];
            let selected = ti == self.track;
            let name_style = self.style(if selected { Role::SelectedName } else { Role::Text });
            s.put(0, y, if selected { "▸" } else { " " }, self.style(Role::Selected));
            let label = self.kind_label(t.kind);
            let kind = match t.channel {
                _ if t.midi_out => format!("{}→{:>2}", screen::pad(&label, 5), out_channel(t) + 1),
                Some(c) => format!("{} {:>2}", screen::pad(&label, 5), c + 1),
                None => label,
            };
            // A muted group's tracks are silent too: its tag says so.
            let group_muted = t.group.is_some_and(|g| self.project.groups.get(usize::from(g)).is_some_and(|g| g.mute));
            let name = match t.group {
                Some(g) if group_muted => format!("G{}× {}", u32::from(g) + 1, t.name),
                Some(g) => format!("G{} {}", u32::from(g) + 1, t.name),
                None => t.name.clone(),
            };
            // Cut and padded by columns: a wide name must not push the
            // mute and solo marks out of their columns.
            s.put(1, y, &format!("{:>2} {} {}", ti + 1, screen::pad(&name, 12), screen::pad(&kind, 8)), name_style);
            // Told by the letter as well as its colour: capital when on.
            s.put(26, y, if t.mute { "M" } else { "m" }, if t.mute { self.style(Role::Mute) } else { dim });
            s.put(28, y, if t.solo { "S" } else { "s" }, if t.solo { self.style(Role::Solo) } else { dim });
            self.draw_meter(s, 30, y, 5, self.meters[ti], Color::Default);
            s.put(LEFT - 1, y, "│", dim);
            self.hit(0, y, LEFT, Target::Track(ti));
            self.hit(26, y, 1, Target::Mute(ti));
            self.hit(28, y, 1, Target::Solo(ti));
            if t.kind == InstrumentKind::Audio {
                // It has no steps: what it plays is in the clip view.
                let clips = match t.clips.len() {
                    1 => "1 clip".to_string(),
                    n => format!("{n} clips"),
                };
                s.put(LEFT, y, &format!(" {clips} · {} opens the clip view", self.k(Action::ClipView)), dim);
                self.hit(LEFT, y, w.saturating_sub(LEFT), Target::Track(ti));
                continue;
            }

            let scale = self.scale_on(ti);
            for (col, i) in (first..last).enumerate() {
                let x = LEFT + col as u16 * CELL;
                let outside = scale.is_some_and(|k| t.steps[self.pattern][i].is_some_and(|step| k.outside(&step) > 0));
                let (text, mut st) = match t.steps[self.pattern][i] {
                    Some(step) => {
                        // Drum cells have room for a ratchet digit; note names fill all three.
                        let text = if t.kind.is_drum() {
                            let r = if step.ratchet > 1 { char::from(b'0' + step.ratchet) } else { ' ' };
                            format!(" {}{r}", velocity_glyph(step.velocity))
                        } else {
                            format!("{:<3}", cell_note_name(step.note))
                        };
                        let role = match (step.chance < 100, t.kind.is_drum(), step.note_count() > 1) {
                            _ if outside => Role::OffScale,
                            (true, ..) => Role::Chance,
                            (false, true, _) => Role::Drum,
                            (false, false, true) => Role::Chord,
                            (false, false, false) => Role::Note,
                        };
                        (text, self.style(role))
                    }
                    None if self.beat_at(i).is_some() => (" · ".to_string(), self.style(Role::Beat)),
                    None => (" · ".to_string(), dim),
                };
                // Told by more than a colour: a chord is bold, a step that
                // may not play underlined.
                if let Some(step) = t.steps[self.pattern][i] {
                    st.bold |= step.note_count() > 1;
                    st = st.underlined(step.chance < 100);
                }
                // Greyed out on its own background, a note outside the scale
                // could not be read; the track's M still says it is muted.
                if (t.mute || group_muted) && t.steps[self.pattern][i].is_some() && !outside {
                    st.fg = self.style(Role::Muted).fg;
                }
                if self.play_step(ti) == Some(i) && st.bg == Color::Default {
                    st.bg = self.style(Role::PlayColumn).bg;
                }
                if selected && i == self.step {
                    st = self.style(if self.focus == Focus::Grid { Role::Cursor } else { Role::CursorIdle });
                }
                s.put(x, y, &text, st);
                self.hit(x, y, CELL, Target::Step(ti, i));
            }
        }
    }

    /// Rows of the panel, its title included, on a `w` by `h` screen: all
    /// its parameters, or as many as leave the grid its rows.
    fn params_rows(&self, w: u16, h: u16) -> u16 {
        let cols = (w / PARAM_COL).max(1) as usize;
        let needed = self.page_params().len().div_ceil(cols) as u16 + 1;
        // header, ruler, the grid's rows, a blank line, the status line; and
        // at most half of what is left, so the view above keeps its rows
        // (the panel shows a page of parameters at a time).
        let half = h.saturating_sub(4) / 2;
        needed.min(h.saturating_sub(2 + MIN_GRID_ROWS + 2).max(2)).min(half.max(2))
    }

    fn draw_params(&self, s: &mut Screen, w: u16, y: u16) {
        let dim = self.style(Role::Dim);
        s.fill(0, y, w, '─', dim);
        let rows = self.params_rows(w, s.height());
        for row in y..y + rows {
            self.hit(0, row, w, Target::Panel);
        }
        // Parameters that do not fit are shown a screenful of rows at a
        // time, the one with the selected parameter.
        let cols = (w / PARAM_COL).max(1) as usize;
        let params = self.page_params();
        let (shown, total) = (usize::from(rows - 1).max(1), params.len().div_ceil(cols));
        let selected_row = params.iter().position(|&i| i == self.param).unwrap_or(0) / cols;
        let first_row = selected_row / shown * shown;
        let part = if total > shown {
            format!("· {}/{} ", first_row / shown + 1, total.div_ceil(shown))
        } else {
            String::new()
        };
        let moved_by = |i: usize| self.control_target(i).and_then(|(track, x)| self.project.control_of(track, x));
        let part = match (&self.learning, moved_by(self.param).filter(|_| self.focus == Focus::Params)) {
            (Some(l), _) => format!("{part}· move a knob for {} ", l.label),
            (None, Some(c)) => format!("{part}· {} ", control_name(c)),
            (None, None) => part,
        };
        let track = self.project.tracks.get(self.track);
        let title = match (self.page, track) {
            (Page::Inserts, _) => {
                let chain = self.insert_chain();
                let what = match chain {
                    ChainId::Track(_) => "inserts, after the strip",
                    ChainId::Group(_) => "group inserts, after its strip",
                    ChainId::Master => "master inserts, before the limiter",
                };
                let n = self.project.chain(chain).map_or(0, |c| c.iter().flatten().count());
                let effects = if n == 1 { "effect" } else { "effects" };
                format!(" {} · {what} · {n} {effects} ", self.chain_name(chain))
            }
            // Shared by all tracks, so shown with or without one.
            (Page::Mix, _) => {
                let lufs = |v: f32| if v.is_nan() { "  -  ".to_string() } else { format!("{v:5.1}") };
                let [m, st, i] = self.loudness.map(lufs);
                let limiter = reduction_text(self.limiter_reduction);
                let whole = format!(" Buses & master (all tracks) · limiter {limiter} · M {m} S {st} I {i} LUFS ");
                let room = usize::from(w.saturating_sub(2)).saturating_sub(screen::text_width(&part));
                if screen::text_width(&whole) <= room {
                    whole
                } else {
                    format!(" Master · {limiter} · M {m} S {st} I {i} LUFS ")
                }
            }
            (Page::Plugin, _) => {
                let (chain, slot) = (self.plugin_page.0, self.plugin_page.1 + 1);
                match self.panel_plugin() {
                    Some((place, plugin)) => {
                        let how = match self.live_at(place, plugin) {
                            None => " · not playing",
                            Some(l) if !l.saves => " · at its defaults",
                            Some(_) => "",
                        };
                        let window = self.window_mark(place, plugin);
                        let name = self.plugins.name(plugin);
                        format!(" {} slot {slot} · {name}{how}{window} ", self.chain_name(chain))
                    }
                    None => format!(" {} slot {slot} · no plugin ", self.chain_name(chain)),
                }
            }
            (_, None) => return,
            (Page::Group, Some(t)) if t.group.is_some() => {
                let g = t.group.map_or(0, usize::from);
                let members = self.project.tracks.iter().filter(|o| o.group == t.group).count();
                let tracks = if members == 1 { "track" } else { "tracks" };
                let muted = if self.project.groups[g].mute { " · MUTED" } else { "" };
                format!(
                    " {}{muted} · group of {members} {tracks} · comp {} ",
                    self.project.groups[g].name,
                    reduction_text(self.group_reduction[g])
                )
            }
            (page, Some(t)) => {
                let page = match page {
                    Page::Arp if arp::plays(t.kind) => " · arpeggiator".to_string(),
                    Page::Strip | Page::Arp | Page::Group => {
                        format!(" · channel strip · comp {}", reduction_text(self.reduction[self.track]))
                    }
                    _ => String::new(),
                };
                match t.kind {
                    InstrumentKind::Sampler | InstrumentKind::Synth if t.sample.is_some() || !t.zones.is_empty() => {
                        let file = t.sample.as_deref().map(|path| {
                            Path::new(path)
                                .file_name()
                                .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
                        });
                        let zones = match t.zones.len() {
                            0 => None,
                            1 => Some("1 zone".to_string()),
                            n => Some(format!("{n} zones")),
                        };
                        let what: Vec<String> = file.into_iter().chain(zones).collect();
                        let gone: std::collections::HashSet<&str> =
                            t.sample_paths().filter(|p| !self.bank.contains_key(*p)).collect();
                        let missing = match gone.len() {
                            0 => String::new(),
                            1 if t.zones.is_empty() => " (missing)".to_string(),
                            1 => " (1 file missing)".to_string(),
                            n => format!(" ({n} files missing)"),
                        };
                        let what = what.join(" + ");
                        let what = if t.kind == InstrumentKind::Synth { format!("wavetable {what}") } else { what };
                        format!(" {} · {} · {what}{missing}{page} ", t.name, self.kind_label(t.kind))
                    }
                    InstrumentKind::Sampler => {
                        format!(" {} · Sampler · no sample, press {}{page} ", t.name, self.k(Action::LoadSample))
                    }
                    // Set to play its own file, which it has not: say how to
                    // load one.
                    InstrumentKind::Synth if self.wants_wavetable_file(t) => {
                        format!(" {} · Synth · no wavetable file, press {}{page} ", t.name, self.k(Action::LoadSample))
                    }
                    kind => {
                        let window = match kind.plugin() {
                            Some(r) if self.page == Page::Instrument => {
                                self.window_mark(PluginPlace::Track(self.track as u8), r)
                            }
                            _ => "",
                        };
                        format!(" {} · {}{window}{page} ", t.name, self.kind_label(kind))
                    }
                }
            }
        };
        let title_style = self.style(if self.focus == Focus::Params { Role::PanelFocus } else { Role::Panel });
        // What follows the title is never cut: which of the panel's pages
        // it is, and a group's level.
        let group = self.track_group().filter(|_| self.page == Page::Group);
        let after = screen::text_width(&part) + if group.is_some() { 10 } else { 0 };
        let title = screen::shorten(&title, usize::from(w.saturating_sub(2)).saturating_sub(after));
        let x = s.put(2, y, &title, title_style);
        let x = 2 + x + s.put(2 + x, y, &part, title_style);
        if let Some(g) = group {
            self.draw_meter(s, x + 1, y, 8, self.group_meters[usize::from(g)], Color::Default);
        }
        // An audio track has clips, and no steps to say anything of.
        if let Some(t) = track.filter(|t| self.page != Page::Mix && t.kind != InstrumentKind::Audio) {
            let scaled = self.scale_on(self.track).is_some();
            let brush = match t.steps[self.pattern].get(self.step).copied().flatten() {
                Some(s) => format!(" step {}: {} ", self.step + 1, step_summary(&s, scaled)),
                None => format!(" new step: {} ", step_summary(&self.brushes[self.track], scaled)),
            };
            // It gives way to the title, which may say what is missing.
            let bx = w.saturating_sub(screen::text_width(&brush) as u16 + 2);
            let taken = if group.is_some() { x + 10 } else { x };
            if bx > taken {
                s.put(bx, y, &brush, dim);
            }
        }
        for (slot, i) in params.into_iter().enumerate() {
            let (row, col) = (slot / cols, slot % cols);
            if !(first_row..first_row + shown).contains(&row) {
                continue;
            }
            let x = col as u16 * PARAM_COL + 1;
            let yy = y + 1 + (row - first_row) as u16;
            let (label, value) = self.param_text(i);
            let mark = if moved_by(i).is_some() { '•' } else { ' ' };
            let text = param_cell(&label, mark, &value);
            let role = if i == self.param && self.focus == Focus::Params {
                Role::Cursor
            } else if i == self.param {
                Role::ParamSelected
            } else {
                Role::Text
            };
            s.put(x, yy, &text, self.style(role));
            self.hit(x, yy, PARAM_COL - 1, Target::Param(i));
        }
    }

    /// Each group of actions' keys with what they do, for [`fit_hints`].
    fn key_hints(&self, hints: &[(&[Action], &str)]) -> Vec<String> {
        hints.iter().map(|(a, what)| format!("{} {what}", self.keys.labels(a))).collect()
    }

    /// The bottom line's key hints for what has the keys, most useful
    /// first; the key list's hint is not among them (see [`App::hint_line`]).
    fn hints(&self) -> Vec<String> {
        let k = &self.keys;
        let one = |a: Action, what: &str| format!("{} {what}", k.label(a));
        let two = |a: &[Action], what: &str| format!("{} {what}", k.labels(a));
        if self.clip_view {
            return vec![
                two(&[Action::Left, Action::Right, Action::Up, Action::Down], "move"),
                one(Action::Enter, "place clip"),
                two(&[Action::ClipEarlier, Action::ClipLater], "clip"),
                two(&[Action::ClipGainDown, Action::ClipGainUp], "gain"),
                one(Action::ClipSplit, "split"),
                two(&[Action::TakePrev, Action::TakeNext], "take"),
                one(Action::ClipStretch, "stretch"),
                one(Action::ClipTune, "tune"),
                one(Action::Record, "record"),
                one(Action::Undo, "undo"),
                one(Action::Play, "play"),
                one(Action::ClipView, "grid"),
            ];
        }
        if self.song_view {
            return vec![
                two(&[Action::Left, Action::Right, Action::Up, Action::Down], "move"),
                two(&[Action::SongPrev, Action::SongNext], "pattern"),
                one(Action::Enter, "repeat"),
                one(Action::Clear, "remove"),
                two(&[Action::LoopStart, Action::LoopEnd], "loop"),
                one(Action::Marker, "marker"),
                one(Action::Undo, "undo"),
                one(Action::Play, "play"),
                one(Action::SongView, "grid"),
            ];
        }
        match self.focus {
            Focus::Grid if self.auto_view => vec![
                two(&[Action::Left, Action::Right], "step"),
                two(&[Action::Up, Action::Down], "lane"),
                one(Action::Enter, "point"),
                two(&[Action::PointDown, Action::PointUp], "value"),
                two(&[Action::PointCoarseDown, Action::PointCoarseUp], "coarse"),
                one(Action::Ramp, "hold-ramp"),
                one(Action::RemoveLane, "remove lane"),
                one(Action::Automate, "grid"),
                one(Action::Undo, "undo"),
            ],
            Focus::Grid if self.track_count() == 0 => vec![
                one(Action::AddTrack, "add a track"),
                one(Action::Plugins, "add a plugin"),
                one(Action::Undo, "undo"),
                one(Action::Settings, "settings"),
                one(Action::Quit, "quit"),
            ],
            Focus::Grid => vec![
                two(&[Action::Left, Action::Right, Action::Up, Action::Down], "move"),
                one(Action::Enter, "step"),
                two(&[Action::PitchDown, Action::PitchUp], "pitch"),
                two(&[Action::VelocityDown, Action::VelocityUp], "vel"),
                two(&[Action::Shorter, Action::Longer], "len"),
                two(&[Action::ChanceDown, Action::ChanceUp], "chance"),
                one(Action::Ratchet, "ratchet"),
                one(Action::Undo, "undo"),
                one(Action::Play, "play"),
            ],
            Focus::Params if self.page == Page::Inserts => vec![
                two(&[Action::Up, Action::Down], "select"),
                two(&[Action::Left, Action::Right], "adjust"),
                two(&[Action::PrevEffect, Action::NextEffect], "effect"),
                two(&[Action::EffectEarlier, Action::EffectLater], "move"),
                one(Action::RemoveEffect, "remove"),
                one(Action::InsertChain, "chain"),
                one(Action::PluginWindow, "plugin window"),
                one(Action::Default, "default"),
                one(Action::Page, "page"),
                one(Action::Automate, "automate"),
                one(Action::Focus, "grid"),
            ],
            Focus::Params => {
                let mut hints = vec![
                    two(&[Action::Up, Action::Down], "select"),
                    two(&[Action::Left, Action::Right], "adjust"),
                    two(&[Action::CoarseUp, Action::CoarseDown], "coarse"),
                    one(Action::Default, "default"),
                    one(Action::Page, "page"),
                    one(Action::Automate, "automate"),
                    one(Action::Mute, "mute"),
                    one(Action::Solo, "solo"),
                    one(Action::Focus, "grid"),
                ];
                if self.panel_plugin().is_some() {
                    hints.insert(2, one(Action::PluginWindow, "window"));
                }
                hints
            }
        }
    }

    /// The hints that fit in `w` columns, whole, always ending with the key
    /// list's: the one hint that leads to all the others.
    fn hint_line(&self, w: usize) -> String {
        fit_hints(&self.hints(), &format!("{} help", self.k(Action::Help)), w)
    }

    /// A text prompt from column `x` to `w`: the label, cut if it would
    /// leave the text less than [`MIN_INPUT`] columns, then the end of the
    /// text (where typing goes) and the cursor.
    fn draw_input(&self, s: &mut Screen, x: u16, y: u16, w: u16, label: &str, text: &str) {
        let room = usize::from(w.saturating_sub(x));
        let label = screen::fit(label, room.saturating_sub(MIN_INPUT));
        let x = x + s.put(x, y, label, self.style(Role::Prompt));
        let input = self.style(Role::Input);
        let (before, after) = text.split_at(cursor_byte(text, self.prompt_back));
        // The character under the cursor, with its marks.
        let under =
            after.char_indices().skip(1).find(|&(_, c)| screen::char_width(c) != 0).map_or(after.len(), |(i, _)| i);
        let (under, rest) = after.split_at(under);
        let fits = usize::from(w.saturating_sub(x)).saturating_sub(screen::text_width(under).max(1));
        let x = x + s.put(x, y, screen::fit_end(before, fits), input);
        if under.is_empty() {
            s.put(x, y, "█", input);
        } else {
            // Drawn the other way round.
            let inverse = Style { fg: input.bg, bg: input.fg, ..input };
            let inverse = if inverse.bg == Color::Default { inverse.on(Color::White) } else { inverse };
            let n = s.put(x, y, under, inverse);
            s.put(x + n, y, rest, input);
        }
    }

    fn draw_status(&self, s: &mut Screen, w: u16, y: u16) {
        s.fill(0, y, w, ' ', self.style(Role::StatusBar));
        let prompt = self.style(Role::Prompt);
        match &self.mode {
            Mode::Prompt(kind, text) => {
                let label = match kind {
                    PromptKind::SaveAs => "Save as: ".to_string(),
                    PromptKind::Rename => "Track name: ".to_string(),
                    PromptKind::SaveSound => "Save sound as: ".to_string(),
                    PromptKind::LoadSound => "Load sound: ".to_string(),
                    PromptKind::RenameGroup => "Group name: ".to_string(),
                    PromptKind::LoadSample
                        if self.project.tracks.get(self.track).is_some_and(|t| t.kind == InstrumentKind::Synth) =>
                    {
                        "Load WAV wavetable: ".to_string()
                    }
                    PromptKind::LoadSample => "Load WAV sample or SFZ instrument: ".to_string(),
                    PromptKind::PlaceClip => "Place WAV clip: ".to_string(),
                    PromptKind::ClipStretch => {
                        let help = "(beats, 96bpm: its own tempo, 110%: of its length)";
                        self.prompt_with_help(s, y, w, "Stretch clip to", help, ": ")
                    }
                    PromptKind::ClipTranspose => {
                        let help = "(+3, -0.5; 2 voice keeps one voice's character)";
                        self.prompt_with_help(s, y, w, "Transpose clip by semitones", help, ": ")
                    }
                    PromptKind::ClipTune => {
                        let help = "(A minor, F#m, chromatic; strength %, speed ms)";
                        self.prompt_with_help(s, y, w, "Tune clip to", help, ": ")
                    }
                    PromptKind::Scale => {
                        let now = self.project.scale.map_or("none".into(), Scale::name);
                        let help = "(A minor, F# dorian, off; fit: move the track's notes into it)";
                        self.prompt_with_help(s, y, w, &format!("Scale [{now}]"), help, ": ")
                    }
                    PromptKind::Slice => {
                        format!("Slice into equal parts (2-{}), or t [sensitivity 0-100]: ", crate::slice::MAX_SLICES)
                    }
                    PromptKind::Marker => {
                        format!("Marker on entry {} (empty removes it): ", self.song_cursor + 1)
                    }
                    PromptKind::Style(r) => style_prompt(*r),
                    PromptKind::Channel => {
                        let help = "that plays the track (empty: while selected)";
                        self.prompt_with_help(s, y, w, "MIDI channel 1-16", help, ": ")
                    }
                    PromptKind::Export => {
                        // A long section name is cut, never the repeats after it.
                        let source = self.export_source_label();
                        let source = match source.strip_suffix('\'') {
                            _ if screen::text_width(&source) <= EXPORT_NAME => source,
                            // A quoted name keeps its closing quote.
                            Some(open) => format!("{}…'", screen::fit(open, EXPORT_NAME - 2)),
                            None => screen::shorten(&source, EXPORT_NAME).into_owned(),
                        };
                        let what = format!("Export [{}, {source} ×{}]", self.export_format.label(), self.export_loops);
                        let help = "(←→ what, Tab format, ↑↓ repeats; .mid for MIDI)";
                        self.prompt_with_help(s, y, w, &what, help, " file: ")
                    }
                };
                self.draw_input(s, 0, y, w, &self.cut_label(label, text), text);
            }
            Mode::Confirm(Confirm::Quit) => {
                s.put(0, y, "Unsaved changes. Quit anyway? (y/n)", prompt);
            }
            Mode::Confirm(Confirm::DeleteTrack) => {
                let name = self.project.tracks.get(self.track).map_or("", |t| t.name.as_str());
                s.put(0, y, &format!("Delete track '{name}'? (y/n)"), prompt);
            }
            Mode::Confirm(Confirm::SaveOver(path) | Confirm::ExportOver(path) | Confirm::SoundOver(path)) => {
                let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
                let name = crate::tui::printable_line(&name);
                // The question is always seen: a long name loses its start.
                const ASK: &str = " exists. Replace it? (y/n)";
                // Columns, not characters: a wide character takes two.
                let room = usize::from(w).saturating_sub(ASK.len()).max(2);
                let name = if crate::tui::screen::text_width(&name) <= room {
                    name
                } else {
                    format!("…{}", crate::tui::screen::fit_end(&name, room - 1))
                };
                s.put(0, y, &format!("{name}{ASK}"), prompt);
            }
            Mode::AddTrack => {
                let fits = screen::text_width(ADD_TRACK_PROMPT) <= usize::from(w);
                s.put(0, y, if fits { ADD_TRACK_PROMPT } else { ADD_TRACK_SHORT }, prompt);
            }
            _ => match self.news() {
                Some(m) => self.draw_news(s, y, m),
                None => {
                    s.put(0, y, &self.hint_line(usize::from(w)), self.style(Role::Hint));
                }
            },
        }
    }
}

/// A line of the key list: the keys, then the action's name and what it
/// does; a heading has no keys.
struct HelpLine {
    keys: String,
    text: String,
    heading: bool,
}

impl App {
    fn draw_midi(&self, s: &mut Screen, p: &MidiPicker) {
        let dim = self.style(Role::Dim);
        let (open, what) = if p.output { (&self.midi_output, "output") } else { (&self.midi_input, "input") };
        s.put(2, 1, &format!("MIDI {what}"), self.style(Role::Title));
        let now = open.as_ref().map_or("off", |(_, n)| n.as_str());
        let about = if p.output {
            let clock = if self.midi_out.clock { "on" } else { "off" };
            let delay = self.midi_out.delay_ms();
            format!(
                "Now: {now}.  Tracks set to MIDI out ({}) play here; clock {clock}, delay {delay} ms (settings)",
                self.k(Action::MidiOut)
            )
        } else {
            format!("Now: {now}")
        };
        s.put(2, 2, &screen::shorten(&about, list_cols(s)), dim);
        let current = open.as_ref().map(|(id, _)| id.as_str());
        let mut entries = vec![(format!("None (MIDI {what} off)"), current.is_none())];
        entries.extend(p.ports.iter().map(|port| (port.name.clone(), current == Some(port.id.as_str()))));
        if p.ports.is_empty() {
            entries.push((format!("(no MIDI {what}s connected)"), false));
        }
        self.draw_list(s, &entries, p.cursor);
        let hints = self.key_hints(&[(&[Action::Up, Action::Down], "choose"), (&[Action::Enter], "open")]);
        self.draw_list_end(s, &fit_hints(&hints, "Esc cancel", list_cols(s)));
    }

    fn draw_sounds(&self, s: &mut Screen, p: &SoundPicker) {
        let dim = self.style(Role::Dim);
        let Some(t) = self.project.tracks.get(self.track) else { return };
        let title = format!("Sounds, for track {} ({})", self.track + 1, t.name);
        s.put(2, 1, &screen::shorten(&title, list_cols(s)), self.style(Role::Title));
        let about = match self.sounds_dir() {
            Some(d) => {
                format!("The track keeps its notes, volume and pan. Yours are in {}", crate::fsutil::shown(&d))
            }
            None => "The track keeps its notes, volume and pan.".to_string(),
        };
        s.put(2, 2, &screen::shorten(&about, list_cols(s)), dim);
        // Each row: what it says, and the entry it is (headings are none).
        let mut rows = vec![
            (format!("  Save the sound of {}...", t.name), Some(0)),
            ("  Load a sound from another file...".to_string(), Some(1)),
        ];
        let mut group = "";
        for (i, e) in p.sounds.iter().enumerate().map(|(i, e)| (SOUND_ROWS + i, e)) {
            if e.group() != group {
                group = e.group();
                rows.push((group.to_string(), None));
            }
            let kind = match e.instrument.as_deref() {
                Some(i) => InstrumentKind::from_id(i).map_or(i, |k| k.label()),
                None => "not a sound",
            };
            let mark = if p.loaded == Some(i) { '●' } else { ' ' };
            let name = screen::pad(&e.name, screen::text_width(&e.name).max(18));
            rows.push((format!("{mark} {name} {kind}"), Some(i)));
        }
        let visible = usize::from(s.height().saturating_sub(7)).max(1);
        let at = rows.iter().position(|r| r.1 == Some(p.cursor)).unwrap_or(0);
        // With what comes next in view, and the heading above.
        let centred = at.saturating_sub(visible / 2);
        let first = match p.top.get() {
            Some(top) if (top..top + visible).contains(&at) => top,
            // A row further, or two past a heading, scrolls by as much.
            Some(top) if (top + visible..top + visible + 2).contains(&at) => at + 1 - visible,
            Some(top) if at < top && at + 2 >= top => at - usize::from(at > 0 && rows[at - 1].1.is_none()),
            _ => centred,
        };
        let first = first.min(rows.len().saturating_sub(visible));
        p.top.set(Some(first));
        let widest = rows.iter().map(|(line, _)| screen::text_width(line) + 1).max().unwrap_or(0).min(list_cols(s));
        for (y, (line, item)) in rows.iter().skip(first).take(visible).enumerate() {
            let y = 4 + y as u16;
            let role = match item {
                None => Role::Title,
                Some(i) if *i == p.cursor => Role::ListCursor,
                Some(_) => Role::Text,
            };
            let n = s.put(2, y, &screen::pad(&screen::shorten(line, widest), widest), self.style(role));
            if let Some(i) = item {
                self.hit(2, y, n, Target::Item(*i));
            }
        }
        let hints = self.key_hints(&[
            (&[Action::Up, Action::Down], "choose"),
            (&[Action::Left, Action::Right], "group"),
            (&[Action::Enter], "use"),
            (&[Action::Play], "play"),
        ]);
        self.draw_list_end(s, &fit_hints(&hints, "Esc close", list_cols(s)));
    }

    fn draw_plugins(&self, s: &mut Screen, p: &PluginPicker) {
        let dim = self.style(Role::Dim);
        let (title, current) = match p.target {
            PluginFor::Track => ("CLAP instruments, for a new track".to_string(), None),
            PluginFor::Slot(chain, slot) => (
                format!("CLAP effects, for {} slot {}", self.chain_name(chain), slot + 1),
                self.slot_data(chain, slot).and_then(|d| d.kind.plugin()),
            ),
        };
        s.put(2, 1, &screen::shorten(&title, list_cols(s)), self.style(Role::Title));
        let choices = self.plugins.choices(p.target.role());
        let about = match (self.plugins.catalog(), self.plugins.scan_error()) {
            _ if self.plugins.scanning() => "Reading the installed plugins...".to_string(),
            (None, Some(e)) => format!("The plugin scan failed: {e}"),
            (None, None) => "No plugins were read".to_string(),
            (Some(_), _) => {
                format!("{} found in CLAP's folders and CLAP_PATH (tinvo plugins lists every file)", choices.len())
            }
        };
        s.put(2, 2, &screen::shorten(&about, list_cols(s)), dim);
        let mut entries: Vec<(String, bool)> = choices
            .iter()
            .map(|c| {
                let by = if c.vendor.is_empty() { String::new() } else { format!("  {}", c.vendor) };
                (format!("{}{by}  ({})", c.name, c.id), current.is_some_and(|r| r.id() == c.id))
            })
            .collect();
        entries.extend(self.plugins.problems().iter().map(|line| (format!("! {line}"), false)));
        if entries.is_empty() {
            entries.push(("(none to choose from)".to_string(), false));
        }
        self.draw_list(s, &entries, p.cursor);
        let hints = self.key_hints(&[(&[Action::Up, Action::Down], "choose"), (&[Action::Enter], "use")]);
        self.draw_list_end(s, &fit_hints(&hints, "Esc close", list_cols(s)));
    }

    fn draw_devices(&self, s: &mut Screen, p: &DevicePicker) {
        let (on, off) = (self.style(Role::TabOn), self.style(Role::Dim));
        let x = s.put(2, 1, " Audio output ", if p.input_page { off } else { on });
        let x2 = s.put(3 + x, 1, " Audio input ", if p.input_page { on } else { off });
        self.hit(2, 1, x, Target::Tab(false));
        self.hit(3 + x, 1, x2, Target::Tab(true));
        let (pages, choose) = ([Action::Left, Action::Right], [Action::Up, Action::Down]);
        if p.input_page {
            let current = self.input_device.as_deref();
            let mut entries = vec![("System default".to_string(), current.is_none())];
            for d in &p.inputs {
                let default = if d.is_default { "  (default)" } else { "" };
                entries.push((format!("{}{default}", d.name), current == Some(d.id.as_str())));
            }
            let what = format!("Records into the selected sampler or audio track with {}", self.k(Action::Record));
            s.put(2, 2, &screen::shorten(&what, list_cols(s)), off);
            self.draw_list(s, &entries, p.input_cursor);
            let hints = self.key_hints(&[(&pages, "output/input"), (&choose, "choose"), (&[Action::Enter], "use")]);
            self.draw_list_end(s, &fit_hints(&hints, "Esc cancel", list_cols(s)));
            return;
        }
        let now = format!("Now: {}", self.audio_label);
        s.put(2, 2, &screen::shorten(&now, list_cols(s)), off);
        let current = self.audio_config.device.as_deref();
        let mut entries = vec![("System default (follows changes)".to_string(), current.is_none())];
        for d in &p.devices {
            let default = if d.is_default { "  (default)" } else { "" };
            entries.push((format!("{}{default}", d.name), current == Some(d.id.as_str())));
        }
        self.draw_list(s, &entries, p.cursor);
        let ll = if p.low_latency { "on" } else { "off" };
        // What it can change comes first; moving about explains itself.
        let hints = self.key_hints(&[
            (&[Action::Enter], "switch"),
            (&[Action::Focus], &format!("low latency: {ll}")),
            (&pages, "output/input"),
            (&choose, "choose"),
        ]);
        self.draw_list_end(s, &fit_hints(&hints, "Esc cancel", list_cols(s)));
    }

    fn draw_settings(&self, s: &mut Screen) {
        let h = s.height();
        let page = &self.settings_page;
        let (on, off) = (self.style(Role::TabOn), self.style(Role::Dim));
        let mut x = 2;
        for (i, tab) in SettingsTab::ALL.iter().enumerate() {
            let n = s.put(x, 1, tab.title(), if *tab == page.tab { on } else { off });
            self.hit(x, 1, n, Target::SettingsTab(i));
            x += n + 1;
        }
        let file = match &self.settings_path {
            Some(p) => format!("Changes apply at once; closing this page saves them to {}", p.display()),
            None => "Changes apply until TINVO quits: there is no settings folder".to_string(),
        };
        s.put(2, 2, &screen::shorten(&file, list_cols(s)), off);
        let cursor = page.cursor[page.tab as usize];
        let text = self.style(Role::Text);
        // Each row: what it says, its style, and the entry it is (headings
        // are none), with a sample of a colour role after it.
        let mut rows: Vec<(String, Style, Option<usize>, Option<Role>)> = Vec::new();
        match page.tab {
            SettingsTab::Keys => {
                let mut context = None;
                for (i, a) in actions_by_context().into_iter().enumerate() {
                    if context != Some(a.context()) {
                        context = Some(a.context());
                        rows.push((a.context().title().to_string(), self.style(Role::Title), None, None));
                    }
                    let mark = if self.keys.keys(a) == a.defaults() { ' ' } else { '*' };
                    let keys = self.keys.all_labels(a);
                    rows.push((format!("{mark} {:<18} {keys:<20} {}", a.id(), a.help()), text, Some(i), None));
                }
            }
            SettingsTab::Colours => {
                rows.push((format!("  {:<18} {}", "base theme", self.theme_base), text, Some(0), None));
                let base = Theme::built_in(self.theme_base).unwrap_or_default();
                for (i, &r) in Role::ALL.iter().enumerate() {
                    let mark = if self.theme.get(r) == base.get(r) { ' ' } else { '*' };
                    let name = theme_mod::style_name(self.theme.get(r));
                    rows.push((format!("{mark} {:<18} {name:<28}", r.id()), text, Some(i + 1), Some(r)));
                }
            }
            SettingsTab::Options => {
                let settings = self.settings();
                for (i, (name, values, help)) in OPTIONS.iter().enumerate() {
                    let v = settings.option(i);
                    let mark = if v == 0 { ' ' } else { '*' };
                    rows.push((format!("{mark} {name:<18} {:<8} {help}", values[v]), text, Some(i), None));
                }
            }
        }
        // What the selected entry does, in full, below the list: the rows
        // cut it at the screen's edge.
        let about = match page.tab {
            SettingsTab::Keys => actions_by_context().get(cursor).map(|a| a.help()),
            SettingsTab::Colours => cursor.checked_sub(1).and_then(|i| Role::ALL.get(i)).map(|r| r.help()),
            SettingsTab::Options => OPTIONS.get(cursor).map(|o| o.2),
        };
        let about = about.map_or(Vec::new(), |t| wrap(t, list_cols(s).max(20)));
        let room = usize::from(h.saturating_sub(7));
        let about: Vec<String> = if room >= about.len() + 4 { about } else { Vec::new() };
        let visible = (room - if about.is_empty() { 0 } else { about.len() + 1 }).max(1);
        for (k, line) in about.iter().enumerate() {
            s.put(2, (4 + visible + 1 + k) as u16, line, off);
        }
        let at = rows.iter().position(|r| r.2 == Some(cursor)).unwrap_or(0);
        // The heading above the first entry stays in view with it.
        let first = at.saturating_sub(visible - 1);
        for (y, (line, style, item, role)) in rows.iter().skip(first).take(visible).enumerate() {
            let y = 4 + y as u16;
            let st = if *item == Some(cursor) { self.style(Role::ListCursor) } else { *style };
            // Entries are all as wide, as the cursor's bar and for clicks: a
            // colour's leaves room for its sample.
            let cols = if page.tab == SettingsTab::Colours { 49 } else { list_cols(s) };
            let line = screen::shorten(line, cols);
            let line = if item.is_some() { screen::pad(&line, cols) } else { line.into_owned() };
            let n = s.put(2, y, &line, st);
            if let Some(i) = item {
                self.hit(2, y, n, Target::Item(*i));
            }
            if let Some(r) = role {
                s.put(3 + n, y, " Sample ", self.style(*r));
            }
        }
        if let Mode::Prompt(PromptKind::Style(r), text) = &self.mode {
            self.draw_input(s, 2, h.saturating_sub(2), s.width(), &self.cut_label(style_prompt(*r), text), text);
            return;
        }
        let hint = if page.capture {
            let a = actions_by_context()[page.cursor[0]];
            format!("Press the key to add to {} (Esc: none)", a.id())
        } else {
            let what: &[&str] = match page.tab {
                SettingsTab::Keys => &["Enter add a key", "Del remove the last"],
                SettingsTab::Colours if cursor == 0 => &["Enter next theme"],
                SettingsTab::Colours => &["Enter change"],
                SettingsTab::Options => &["Enter switch"],
            };
            let hints = [what, &["r default", "←→ page", "↑↓ choose"]].concat();
            fit_hints(&hints, "Esc close", list_cols(s))
        };
        self.draw_list_end(s, &hint);
    }

    /// A prompt's label; where typing or pasting more into `text` is cut it
    /// says why, first, so a long label cannot hide it.
    fn cut_label(&self, label: String, text: &str) -> String {
        if text.len() + 4 > MAX_PROMPT {
            format!("[{MAX_PROMPT} bytes, full] {label}")
        } else if self.paste_cut {
            format!("[paste cut] {label}")
        } else {
            label
        }
    }

    /// A list's entries from row 4 down to above the hint line, keeping the
    /// cursor's row on screen; `●` marks the one in use.
    fn draw_list(&self, s: &mut Screen, entries: &[(String, bool)], cursor: usize) {
        let rows = usize::from(s.height().saturating_sub(7)).max(1);
        let first = cursor.saturating_sub(rows - 1);
        // All as wide as the widest, so the cursor's bar keeps its length as
        // it moves and a click beside a short name counts.
        let widest = entries.iter().map(|(name, _)| screen::text_width(name)).max().unwrap_or(0);
        let cols = widest.min(list_cols(s).saturating_sub(3));
        for (row, (i, (name, chosen))) in entries.iter().enumerate().skip(first).take(rows).enumerate() {
            let mark = if *chosen { "● " } else { "  " };
            let st = self.style(if i == cursor { Role::ListCursor } else { Role::Text });
            let line = format!("{mark}{} ", screen::pad(&screen::shorten(name, cols), cols));
            let n = s.put(2, 4 + row as u16, &line, st);
            self.hit(2, 4 + row as u16, n, Target::Item(i));
        }
    }

    /// Every action with its keys, by context, then the keys that cannot
    /// be changed.
    fn help_lines(&self) -> Vec<HelpLine> {
        let heading = |text: &str| HelpLine { keys: String::new(), text: text.to_string(), heading: true };
        // Keys, the action's name (padded) and what it does.
        let mut entries: Vec<(String, String, String)> = Vec::new();
        let mut lines = Vec::new();
        for ctx in Context::ALL {
            entries.push((String::new(), String::new(), ctx.title().to_string()));
            for a in Action::ALL.iter().filter(|a| a.context() == ctx) {
                entries.push((self.keys.all_labels(*a), format!("{:<18} ", a.id()), a.help().to_string()));
            }
        }
        entries.push((String::new(), String::new(), "Fixed keys".into()));
        // A list also closes on quit's keys, which settings can change, so
        // they are named as they are now.
        let close = format!(
            "close a list; so do quit's keys ({}) and the key that shows that list",
            self.keys.all_labels(Action::Quit)
        );
        for (keys, text) in [
            ("y n", "answer a question (quit, delete a track, replace a file)"),
            (
                "0-9",
                "the type of a new track, after add_track (8: a CLAP plugin, from a list; 9: the FM synth; 0: an audio track)",
            ),
            ("Esc Ctrl+C", "cancel a prompt"),
            ("Esc", close.as_str()),
            ("Enter Del r Esc", "on the settings page: add a key or change a setting, remove a key, default, close"),
            ("←→ Tab ↑↓", "in the export prompt: what to export, format, repeats"),
            ("Home End ←→ Del", "in other prompts: move in the text, erase after the cursor"),
        ] {
            entries.push((keys.to_string(), String::new(), text.to_string()));
        }
        // Descriptions wrap under themselves rather than run off the screen;
        // keys too many for their column get a line of their own.
        let cols = usize::from(self.help_width.get().saturating_sub(HELP_TEXT + 1)).max(20);
        for (keys, name, text) in entries {
            if keys.is_empty() {
                lines.push(heading(&text));
                continue;
            }
            let mut keys = keys;
            if screen::text_width(&keys) > usize::from(HELP_TEXT - 3) {
                lines.push(HelpLine { keys: std::mem::take(&mut keys), text: String::new(), heading: false });
            }
            // Wrapped in what the name leaves, and continued under itself.
            let indent = screen::text_width(&name);
            for (i, part) in wrap(&text, cols.saturating_sub(indent).max(10)).into_iter().enumerate() {
                let keys = if i == 0 { std::mem::take(&mut keys) } else { String::new() };
                let text = if i == 0 { format!("{name}{part}") } else { format!("{:indent$}{part}", "") };
                lines.push(HelpLine { keys, text, heading: false });
            }
        }
        lines
    }

    fn draw_help(&self, s: &mut Screen, top: usize) {
        self.help_width.set(s.width());
        let lines = self.help_lines();
        let rows = usize::from(s.height().saturating_sub(2)).max(1);
        self.help_rows.set(rows);
        let top = top.min(lines.len().saturating_sub(rows));
        let more = if top + rows < lines.len() { "  ↓ more" } else { "" };
        let title = format!("TINVO keys  {}-{} of {}{more}  ", top + 1, (top + rows).min(lines.len()), lines.len());
        let x = 1 + s.put(1, 0, &title, self.style(Role::Title));
        let scroll = format!("{} PgUp PgDn scroll", self.keys.labels(&[Action::Up, Action::Down]));
        let change = format!("{} change them", self.k(Action::Settings));
        let hints = fit_hints(&[scroll, change], "any other key closes", usize::from(s.width().saturating_sub(x)));
        s.put(x, 0, &hints, self.style(Role::Dim));
        for (row, line) in lines.iter().skip(top).take(rows).enumerate() {
            let y = row as u16 + 2;
            if line.heading {
                s.put(1, y, &line.text, self.style(Role::Title));
            } else {
                s.put(2, y, &line.keys, self.style(Role::HelpKey));
                s.put(HELP_TEXT, y, &line.text, self.style(Role::Text));
            }
        }
    }

    /// Level meter on a -48..0 dBFS scale. Its blocks leave the top of the
    /// row free, so the meters of tracks below each other stay apart.
    fn draw_meter(&self, s: &mut Screen, x: u16, y: u16, width: u16, level: f32, bg: Color) {
        let db = gain_to_db(level);
        let frac = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
        let filled = (frac * f32::from(width)).round() as u16;
        let role = if level >= 1.0 {
            Role::MeterClip
        } else if db > -6.0 {
            Role::MeterHigh
        } else {
            Role::MeterLow
        };
        s.fill(x, y, filled, '▇', Style::fg(self.style(role).fg).on(bg));
        s.fill(x + filled, y, width - filled, '·', Style::fg(self.style(Role::MeterEmpty).fg).on(bg));
    }
}

/// `s` with the next chord shape of [`CHORDS`] on its lowest note, which in
/// `scale` is the next whose notes are all in it. A note outside it has no
/// place in it to build a chord on, and takes the shapes it does without.
fn next_chord(s: Step, scale: Option<Scale>) -> Step {
    let scale = scale.filter(|k| k.contains(s.note));
    let listed = |&i: &usize| match scale {
        Some(k) => CHORDS[i].1.iter().all(|&iv| k.contains(s.note.saturating_add(iv))),
        None => CHORDS[i].2,
    };
    let here = CHORDS.iter().position(|c| c.1 == s.chord && (scale.is_some() || c.2));
    let next = here.and_then(|i| (1..CHORDS.len()).map(|d| (i + d) % CHORDS.len()).find(listed)).unwrap_or(0);
    Step { chord: CHORDS[next].1, ..s }.sanitized()
}

/// A step for the status line: its notes and velocity.
fn step_label(s: &Step, kind: InstrumentKind) -> String {
    if kind.is_drum() {
        return format!("hit v{}", s.velocity);
    }
    let names: Vec<String> = s.notes().map(crate::instrument::note_name).collect();
    format!("{} v{}", names.join(" "), s.velocity)
}

/// A gain reduction for display: "GR -3.2 dB", or "GR  0.0 dB" when idle.
fn reduction_text(db: f32) -> String {
    if db >= 0.05 { format!("GR {:4.1} dB", -db) } else { "GR  0.0 dB".to_string() }
}

/// A step for the panel's title; with a scale set (`scaled`), its chords are
/// named too.
fn step_summary(s: &Step, scaled: bool) -> String {
    let mut t = note_name(s.note);
    if s.note_count() > 1 {
        match CHORDS.iter().find(|c| c.1 == s.chord && (scaled || c.2)) {
            Some((name, ..)) => t += name,
            None => {
                for n in s.notes().skip(1) {
                    t += "+";
                    t += &note_name(n);
                }
            }
        }
    }
    t += &format!(" v{} len{}", s.velocity, s.length);
    if s.offset != 0 {
        t += &format!(" {:+}t", s.offset);
    }
    if s.chance < 100 {
        t += &format!(" {}%", s.chance);
    }
    if s.ratchet > 1 {
        t += &format!(" x{}", s.ratchet);
    }
    t
}

fn velocity_glyph(v: u8) -> char {
    match v {
        96.. => '█',
        64..=95 => '▆',
        32..=63 => '▄',
        _ => '▂',
    }
}

pub use crate::instrument::note_name;

/// A parameter's cell in the panel: its name, `mark` and its value at the
/// right, cut and padded by columns, as a plugin's names may be wide.
fn param_cell(label: &str, mark: char, value: &str) -> String {
    let value = screen::fit(value, 9);
    let gap = 9 - screen::text_width(value);
    format!("{}{mark}{:gap$}{value}", screen::pad(label, 15), "")
}

/// The columns of a line of a full-screen list, inside its margins.
fn list_cols(s: &Screen) -> usize {
    usize::from(s.width().saturating_sub(4))
}

/// As many of `hints` as fit in `cols` columns, whole and in their order,
/// then `last`, which is there at any width: the way out, or to the rest.
fn fit_hints<T: AsRef<str>>(hints: &[T], last: &str, cols: usize) -> String {
    let mut line = String::new();
    for h in hints.iter().map(AsRef::as_ref) {
        if screen::text_width(&line) + screen::text_width(h) + 2 + screen::text_width(last) > cols {
            break;
        }
        line.push_str(h);
        line.push_str("  ");
    }
    line + last
}

/// The news `text` in lines of `cols` columns, at most `most` of them; an
/// `…` ends the last where more was cut.
fn news_lines(text: &str, cols: usize, most: usize) -> Vec<String> {
    let cols = cols.max(1);
    if screen::text_width(text) <= cols {
        return vec![text.to_string()];
    }
    let mut lines = wrap(text, cols);
    if lines.len() > most {
        let rest = lines.split_off(most - 1).join(" ");
        lines.push(screen::shorten(&rest, cols).into_owned());
    }
    lines
}

/// How long the news `text` stays: longer the longer it takes to read.
fn news_time(text: &str) -> Duration {
    let past = screen::text_width(text).saturating_sub(NEWS_COLUMNS);
    Duration::from_secs(STATUS_SECONDS + past.div_ceil(NEWS_COLUMNS_A_SECOND) as u64)
}

/// `text` in lines of at most `cols` columns, broken between words; a word
/// longer than a line, such as a path, goes on in the next.
fn wrap(text: &str, cols: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let need = screen::text_width(&line) + usize::from(!line.is_empty()) + screen::text_width(word);
        if need > cols && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        let mut word = word;
        while screen::text_width(word) > cols {
            let part = match screen::fit(word, cols) {
                // A wide character in a single column: cut, or this would
                // never end.
                "" => break,
                part => part,
            };
            lines.push(part.to_string());
            word = &word[part.len()..];
        }
        line.push_str(screen::fit(word, cols));
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// The byte of `text` where a prompt's cursor is, `back` characters
/// before its end (or at its start, if it has fewer).
fn cursor_byte(text: &str, back: usize) -> usize {
    match back {
        0 => text.len(),
        n => text.char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i),
    }
}

fn with_extension(text: &str, ext: &str) -> PathBuf {
    let p = PathBuf::from(text);
    if p.extension().is_some() { p } else { p.with_extension(ext) }
}

/// `path` as a status names it: from the working folder `home`, as it was
/// typed there, or else whole.
fn shown_from(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if !rest.as_os_str().is_empty() => rest.display().to_string(),
        _ => path.display().to_string(),
    }
}

/// Starts the audio engine for `project`. Returns the stream and UI link, or
/// the reason audio is unavailable.
pub fn start_audio(
    project: &Project,
    samples: &[Option<Arc<SampleMap>>],
    clips: Vec<Option<Box<ClipList>>>,
    streams: StreamPort,
    config: &StreamConfig,
    live: Option<&Arc<Mailbox<Message>>>,
    midi_out: Option<&OutSlot>,
) -> Result<(Stream, EngineLink, u32), String> {
    let midi_out = midi_out.cloned();
    // Notes played while no engine was listening are stale now.
    let live = live.cloned();
    if let Some(l) = &live {
        l.clear();
    }
    // Built here rather than in the engine, which the backend may make on
    // the thread it renders on.
    sample_mod::init();
    wavetable::prepare();
    let shared = Arc::new(Shared::new());
    let (tx, rx) = spsc::channel::<Command>(COMMAND_QUEUE);
    let (retire_tx, retire_rx) = spsc::channel::<Retired>(RETIRE_QUEUE);
    let (take_tx, take_rx) = spsc::channel::<TakeEvent>(TAKE_QUEUE);
    let (clock_tx, clock_rx) = spsc::channel::<(Instant, u64)>(CLOCK_QUEUE);
    let edits = project.to_edits();
    let samples = samples.to_vec();
    let held = samples.iter().flatten().count() + clips.iter().flatten().count() + project.insert_count();
    let cb_shared = shared.clone();
    let stream = audio::open_with(config, move |sample_rate| {
        let mut engine = Engine::with_edits(sample_rate as f32, &edits, cb_shared.clone(), Some(rx));
        engine.attach_retirement(retire_tx);
        engine.attach_takes(take_tx);
        if let Some(l) = live {
            engine.attach_live(l);
        }
        if let Some(slot) = midi_out {
            let (tx, rx) = spsc::channel(MIDI_OUT_QUEUE);
            engine.attach_midi_out(tx);
            // The output thread takes it from here, letting go of what the
            // engine before sent.
            if let Ok(mut s) = slot.lock() {
                *s = Some(rx);
            }
        }
        for (track, sample) in samples.into_iter().enumerate() {
            engine.set_samples(track, sample);
        }
        for (track, list) in clips.into_iter().enumerate() {
            engine.set_clips(track, list);
        }
        engine.attach_streams(streams);
        EngineCallback {
            engine,
            shared: cb_shared,
            sample_rate: sample_rate as f32,
            load: 0.0,
            clock: clock_tx,
            began: CallbackClock::default(),
        }
    })?;
    let sr = stream.info().sample_rate;
    let link = EngineLink::new(tx, shared).with_retirement(retire_rx, held).with_takes(take_rx).with_clock(clock_rx);
    Ok((stream, link, sr))
}

/// Output callbacks' times waiting for the UI: many seconds of the
/// shortest buffers between two UI frames.
const CLOCK_QUEUE: usize = 1 << 12;

/// How often a lost output is retried, at first and at most.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(8);
/// How often a working output checks for a better device: the system
/// default changing, or the chosen device coming back.
const DEVICE_CHECK: Duration = Duration::from_secs(2);

/// Keeps the output stream alive for the session: opens the device the user
/// asks for, reopens after the device is lost, follows the system default
/// (where the backend reports it), and falls back to the default while the
/// chosen device is missing.
struct Output {
    stream: Option<Stream>,
    /// What the user asked for.
    config: StreamConfig,
    /// The stream plays on the default because the chosen device is missing.
    fallback: bool,
    /// The default device's id when the stream opened on it.
    default_id: Option<String>,
    next_check: Instant,
    retry: Duration,
    /// Live notes from the MIDI input, handed to every engine in turn.
    live: Option<Arc<Mailbox<Message>>>,
    /// Where every engine puts its MIDI output for the output thread.
    midi_out: Option<OutSlot>,
}

impl Output {
    fn new(config: StreamConfig, live: Option<Arc<Mailbox<Message>>>, midi_out: Option<OutSlot>) -> Self {
        Self {
            stream: None,
            config,
            fallback: false,
            default_id: None,
            next_check: Instant::now(),
            retry: RETRY_FIRST,
            live,
            midi_out,
        }
    }

    /// (Re)opens the output and hands the new engine to `app`. Returns the
    /// device name, or why it failed (the app is offline then).
    fn open(&mut self, app: &mut App) -> Result<String, String> {
        // Release the device before reopening it.
        self.stream = None;
        // The new engine starts from the project, so a take still being
        // recorded goes into it first.
        app.finish_note_recording();
        let mut config = self.config.clone();
        self.fallback = false;
        if let Some(id) = &self.config.device {
            if audio::output_devices().is_ok_and(|ds| !ds.iter().any(|d| &d.id == id)) {
                config.device = None;
                self.fallback = true;
            }
        }
        app.audio_config = self.config.clone();
        let samples = app.track_samples();
        let clips = app.track_clips();
        let (stream, link, sr) = match start_audio(
            &app.project,
            &samples,
            clips,
            app.streamer.port(),
            &config,
            self.live.as_ref(),
            self.midi_out.as_ref(),
        ) {
            Ok(v) => v,
            Err(e) => {
                // The old engine's instances are home: their states are
                // kept before they go, as for a device lost.
                app.audio_failed(e.clone());
                app.audio_label = "audio offline".into();
                return Err(e);
            }
        };
        let info = stream.info();
        let ll = if info.low_latency { " LL" } else { "" };
        let label = format!("{} {} Hz{ll}", info.backend, sr);
        let name = if info.device.is_empty() { "the default device".to_string() } else { info.device.clone() };
        app.reconnect(link, sr, label);
        self.default_id = if config.device.is_none() { audio::default_output_id() } else { None };
        self.stream = Some(stream);
        self.retry = RETRY_FIRST;
        Ok(name)
    }

    /// Opens what the user picked, reporting the result.
    fn switch(&mut self, app: &mut App, config: StreamConfig) {
        self.config = config;
        let wanted_ll = self.config.low_latency;
        match self.open(app) {
            Ok(name) => {
                let ll = match (wanted_ll, app.audio_label.ends_with(" LL")) {
                    (true, true) => ", low latency",
                    (true, false) => " (low latency unavailable here)",
                    _ => "",
                };
                let gone = if self.fallback { "chosen device missing; " } else { "" };
                app.set_status(format!("Audio: {gone}playing on {name}{ll}"));
            }
            Err(e) => app.set_status(format!("Cannot open that output: {e}. Retrying.")),
        }
        self.next_check = Instant::now() + if self.stream.is_some() { DEVICE_CHECK } else { self.retry };
    }

    /// Runs once per UI frame.
    fn poll(&mut self, app: &mut App) {
        if let Some(config) = app.take_audio_request() {
            self.switch(app, config);
            return;
        }
        if let Some(err) = self.stream.as_ref().and_then(Stream::error) {
            self.stream = None;
            app.audio_failed(err);
            self.next_check = Instant::now() + self.retry;
            return;
        }
        let now = Instant::now();
        if now < self.next_check {
            return;
        }
        if self.stream.is_none() {
            match self.open(app) {
                Ok(name) => app.set_status(format!("Audio back on {name}")),
                Err(_) => self.retry = (self.retry * 2).min(RETRY_MAX),
            }
        } else if self.fallback {
            let id = self.config.device.clone().unwrap_or_default();
            if audio::output_devices().is_ok_and(|ds| ds.iter().any(|d| d.id == id)) {
                match self.open(app) {
                    Ok(name) => app.set_status(format!("Audio back on {name}")),
                    Err(e) => app.set_status(format!("Audio stopped: {e}. Reconnecting.")),
                }
            }
        } else if self.config.device.is_none() {
            let now_default = audio::default_output_id();
            if now_default.is_some() && now_default != self.default_id {
                match self.open(app) {
                    Ok(name) => app.set_status(format!("Default output changed: playing on {name}")),
                    Err(e) => app.set_status(format!("Audio stopped: {e}. Reconnecting.")),
                }
            }
        }
        self.next_check = Instant::now() + if self.stream.is_some() { DEVICE_CHECK } else { self.retry };
    }
}

/// Why a port cannot be both the MIDI input and the output.
const ECHOES: &str = "and sends back what it is sent: notes played on a MIDI-out track would go round for ever";

/// Where the controllers that move parameters were last put, since the UI
/// last looked. Only the last place counts, so a flood of moves neither
/// fills a mailbox nor costs an edit each.
struct Knobs {
    /// By channel, then controller.
    at: [AtomicU8; 16 * 128],
    /// Those moved, a bit each.
    moved: [AtomicU64; 32],
}

impl Default for Knobs {
    fn default() -> Self {
        Self { at: [const { AtomicU8::new(0) }; 16 * 128], moved: [const { AtomicU64::new(0) }; 32] }
    }
}

impl Knobs {
    fn turn(&self, channel: u8, controller: u8, value: u8) {
        let i = usize::from(channel & 0x0F) << 7 | usize::from(controller & 0x7F);
        self.at[i].store(value, Ordering::Relaxed);
        self.moved[i / 64].fetch_or(1 << (i % 64), Ordering::Release);
    }

    /// Calls `f` with the channel, controller and place of each one moved.
    fn take(&self, mut f: impl FnMut(u8, u8, u8)) {
        for (w, word) in self.moved.iter().enumerate() {
            let mut bits = word.swap(0, Ordering::Acquire);
            while bits != 0 {
                let i = w * 64 + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                f((i >> 7) as u8, (i & 0x7F) as u8, self.at[i].load(Ordering::Relaxed));
            }
        }
    }
}

/// The MIDI input for the session. Its handler, on the backend's thread,
/// pushes each note to the engine (to sound at once) and to the UI (for
/// step entry); both mailboxes outlive inputs and engines.
struct MidiSession {
    input: Option<midi::Input>,
    live: Arc<Mailbox<Message>>,
    ui: Arc<Mailbox<Message>>,
    knobs: Arc<Knobs>,
    /// Set by the handler when a mailbox had no room for a message, or the
    /// input lost some.
    lost: Arc<AtomicBool>,
    /// The channels whose All Sound Off found the engine's mailbox full,
    /// one bit each: sent again once it has room.
    hush: Arc<AtomicU16>,
    /// Every held note is to be let go (`Message::Lost` not yet sent).
    release: bool,
}

impl MidiSession {
    fn new() -> Self {
        Self {
            input: None,
            live: Arc::new(Mailbox::new(LIVE_QUEUE)),
            ui: Arc::new(Mailbox::new(LIVE_QUEUE)),
            knobs: Arc::default(),
            lost: Arc::new(AtomicBool::new(false)),
            hush: Arc::new(AtomicU16::new(0)),
            release: false,
        }
    }

    /// Opens the input with `id` (`None`: closes MIDI). Returns a status.
    fn open(&mut self, app: &mut App, id: Option<String>) -> String {
        if let (Some(id), Some((output, name))) = (&id, &app.midi_output) {
            if midi::echoes(id, output) {
                return format!("MIDI input not changed: {name} is the MIDI output, {ECHOES}");
            }
        }
        // Close first: a port can be open only once. The keys held on it
        // will never send their releases.
        self.release |= self.input.take().is_some();
        app.midi_input = None;
        // Another device's knobs stand elsewhere.
        self.knobs.take(|_, _, _| {});
        app.turned.clear();
        app.learning = None;
        let Some(id) = id else { return "MIDI input off".into() };
        match midi::open(&id, self.handler()) {
            Ok(input) => {
                let name = input.name().to_string();
                app.midi_input = Some((id, name.clone()));
                self.input = Some(input);
                format!("MIDI input: {name}")
            }
            Err(e) => format!("MIDI input unavailable: {e}"),
        }
    }

    /// What runs on the MIDI thread for each message.
    fn handler(&self) -> impl FnMut(Message) + Send + 'static {
        let (live, ui, lost, hush) = (self.live.clone(), self.ui.clone(), self.lost.clone(), self.hush.clone());
        let knobs = self.knobs.clone();
        move |m: Message| {
            // A full mailbox drops a message rather than block this thread.
            // A lost key or pedal message is said, since a lost release
            // would leave a note held; the next bend or wheel position
            // makes up for a lost one. Only notes and the controllers that
            // move parameters concern the UI, and those only it.
            let vital = match m {
                Message::Control { channel, controller, value } if midi::moves_parameters(controller) => {
                    knobs.turn(channel, controller, value);
                    false
                }
                Message::NoteOn { .. } | Message::NoteOff { .. } => ui.push(m).is_err() | live.push(m).is_err(),
                Message::Control { controller: midi::SUSTAIN, .. } => live.push(m).is_err(),
                // A lost All Sound Off is sent again, not only made up for
                // by letting every key go, which leaves one-shots and
                // releases sounding.
                Message::Control { channel, controller: midi::ALL_SOUND_OFF, .. } => {
                    let lost = live.push(m).is_err();
                    if lost {
                        hush.fetch_or(1 << (channel & 0x0F), Ordering::Relaxed);
                    }
                    ui.push(m).is_err() | lost
                }
                Message::Control { controller: midi::ALL_NOTES_OFF..=127, .. } => {
                    ui.push(m).is_err() | live.push(m).is_err()
                }
                Message::Control { .. } | Message::Bend { .. } => {
                    let _ = live.push(m);
                    false
                }
                Message::Lost => true,
            };
            if vital {
                lost.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Runs once per UI frame.
    fn poll(&mut self, app: &mut App) {
        if let Some(id) = app.take_midi_request() {
            let status = self.open(app, id);
            app.set_status(status);
        }
        // A source that never pauses must not hold the UI here: a frame
        // takes at most what the mailbox holds.
        for _ in 0..LIVE_QUEUE {
            let Some(m) = self.ui.pop() else { break };
            app.midi_message(m);
        }
        self.knobs.take(|channel, controller, value| app.midi_control(channel, controller, value));
        if self.lost.swap(false, Ordering::Relaxed) {
            self.release = true;
        }
        if self.release {
            app.midi_reset();
            // Tried again next frame if the mailbox is full or busy.
            self.release = self.live.push(Message::Lost).is_err();
        }
        let hush = self.hush.swap(0, Ordering::Relaxed);
        for channel in (0..16u8).filter(|&c| hush & 1 << c != 0) {
            let m = Message::Control { channel, controller: midi::ALL_SOUND_OFF, value: 0 };
            if self.live.push(m).is_err() {
                self.hush.fetch_or(1 << channel, Ordering::Relaxed);
            }
        }
    }
}

/// The MIDI output for the session: the thread that sends what each
/// engine queues in `slot` to the open output, on time.
struct MidiOutSession {
    thread: Option<OutputThread>,
    id: Option<String>,
    slot: OutSlot,
    /// The delay the thread sends with.
    delay: u16,
}

impl MidiOutSession {
    fn new() -> Self {
        Self { thread: None, id: None, slot: Arc::new(Mutex::new(None)), delay: 0 }
    }

    /// Opens the output with `id` (`None`: closes it). Returns a status.
    fn open(&mut self, app: &mut App, id: Option<String>) -> String {
        if let (Some(id), Some((input, name))) = (&id, &app.midi_input) {
            if midi::echoes(input, id) {
                return format!("MIDI output not changed: {name} is the MIDI input, {ECHOES}");
            }
        }
        // Closing it lets go of every note it sent.
        self.thread = None;
        app.midi_output = None;
        self.id = id.clone();
        self.delay = app.midi_out.delay_ms();
        let Some(id) = id else { return "MIDI output off".into() };
        let delay = Duration::from_millis(u64::from(self.delay));
        match midi::open_output(&id).and_then(|out| schedule::start(out, self.slot.clone(), delay)) {
            Ok(thread) => {
                let name = thread.name().to_string();
                app.midi_output = Some((id, name.clone()));
                self.thread = Some(thread);
                format!("MIDI output: {name}")
            }
            Err(e) => format!("MIDI output unavailable: {e}"),
        }
    }

    /// Runs once per UI frame.
    fn poll(&mut self, app: &mut App) {
        if let Some(id) = app.take_midi_out_request() {
            let status = self.open(app, id);
            app.set_status(status);
        } else if self.thread.is_some() && app.midi_out.delay_ms() != self.delay {
            let status = self.open(app, self.id.clone());
            app.set_status(format!("{status}, {} ms later", self.delay));
        }
    }
}

/// Runs the interactive session until the user quits.
/// # Safety
/// On the thread CLAP calls main (the program's main thread on Windows and
/// macOS), trusting the CLAP plugins installed, whose code it runs in this
/// process ([`crate::clap::host::PluginHost::create`]).
pub unsafe fn run(
    path: Option<PathBuf>,
    config: StreamConfig,
    midi_start: MidiStart,
    midi_out_start: Option<String>,
    input: Option<String>,
    settings: Settings,
    settings_path: Option<PathBuf>,
) -> Result<(), String> {
    let (play, help) = (settings.keys.label(Action::Play), settings.keys.label(Action::Help));
    // The lock comes first, before an autosave is taken for a crashed
    // session's: a running session's autosave is not one to recover.
    // A MIDI file is read into a new project, which is saved apart from it.
    let midi = path.as_deref().is_some_and(crate::smf::is_midi_path);
    // Absolute before anything is opened, locked or autosaved by it: the
    // working folder may change under the session.
    let home = std::env::current_dir().unwrap_or_default();
    let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
    let shown = |p: &Path| shown_from(&home, p);
    let project_path = path.as_deref().filter(|_| !midi);
    let (base, lock, lock_notice) = session_lock(project_path, autosave::state_dir().as_deref())?;
    // Why the project file could not be read, when it could not.
    let mut damaged = None;
    let (project, path, mut message) = match path {
        Some(p) if midi => {
            let imported = crate::smf::load(&p)?;
            let msg = format!("Imported {}: {}; save it to keep it as a project.", shown(&p), imported.summary());
            (imported.project, None, msg)
        }
        // Something at the name, even a link to nothing, is not a new
        // project: its autosave must not be discarded as one's would be.
        Some(p) if std::fs::symlink_metadata(&p).is_ok() => match Project::load(&p) {
            Ok(proj) => {
                let msg = format!("Opened {}", shown(&p));
                (proj, Some(p), msg)
            }
            // Its autosave may still be good; asked about below.
            Err(e) => {
                damaged = Some(e);
                (Project::new(), Some(p), String::new())
            }
        },
        Some(p) => {
            let msg = format!("New project; it will be saved to {}", shown(&p));
            (Project::starter(), Some(p), msg)
        }
        None => (Project::demo(), None, format!("Demo beat loaded. {play} plays, {help} shows all keys.")),
    };

    // The terminal comes first: a recovery question is asked in it before
    // the project the session works on, and so the engine, is chosen.
    crate::tui::term::install_panic_hook();
    let mut term = Terminal::enter(settings.mouse).map_err(|e| format!("cannot start terminal UI: {e}"))?;
    let (w, h) = term.size();
    let mut screen = Screen::new(w, h);
    let mut out = String::with_capacity(1 << 16);

    // What happened to an autosave; shown ahead of the other start-up news,
    // which audio or MIDI trouble may replace.
    let mut notice = lock_notice;
    // An autosave that could not be read nor moved aside stays where the
    // next autosave would write: this session does not autosave then.
    let mut stuck = false;
    let found = base.as_deref().and_then(|b| autosave::find(Some(b)));
    // Damaged, the project is not opened in the editor; only its autosave
    // can be.
    if let Some(e) = &damaged {
        if !found.as_ref().is_some_and(|f| f.project.is_ok()) {
            return Err(e.clone());
        }
    }
    // What the file on disk plays, whatever is recovered over it.
    let on_disk = files_of(&project);
    let (project, recovered) = match found {
        None => (project, false),
        Some(found) => match &found.project {
            Ok(saved) => {
                match ask_recovery(&mut term, &mut screen, &mut out, &found, &settings.theme, damaged.as_deref())? {
                    Some(Recovery::Recover) => {
                        notice = Some(format!(
                            "Recovered unsaved changes from {}; save to keep them.",
                            found.path.display()
                        ));
                        (saved.clone(), true)
                    }
                    // The autosave is all there is of the project: kept.
                    Some(Recovery::Discard) if damaged.is_some() => return Err(damaged.unwrap_or_default()),
                    Some(Recovery::Discard) => {
                        notice = Some(match std::fs::remove_file(&found.path) {
                            Ok(()) => "Discarded the autosave.".to_string(),
                            Err(e) => format!("Could not delete the autosave {}: {e}.", found.path.display()),
                        });
                        (project, false)
                    }
                    None => return Ok(()),
                }
            }
            Err(e) => {
                notice = Some(match autosave::set_aside(&found.path) {
                    Ok(to) => format!("An autosave could not be read ({e}); it was moved to {}.", to.display()),
                    Err(e2) => {
                        stuck = true;
                        format!(
                            "An autosave could not be read ({e}) or moved aside ({e2}); it is kept, and this session is not autosaved."
                        )
                    }
                });
                (project, false)
            }
        },
    };
    settings.trusted_servers.iter().for_each(|n| crate::servers::allow(n));
    let servers = project.servers_not_allowed();
    if !servers.is_empty() {
        screen.invalidate();
        match ask_servers(&mut term, &mut screen, &mut out, &servers, &settings.theme)? {
            Some(true) => servers.iter().take(SERVERS_ASKED).for_each(|n| crate::servers::allow(n)),
            Some(false) => {}
            None => return Ok(()),
        }
    }
    screen.invalidate();

    let (samples, mut errors) = project.load_samples();
    let streamer = Arc::new(Streamer::new());
    let (clips, clip_errors) = project.load_clips(&samples, &streamer);
    errors.extend(clip_errors);
    if let Some(first) = errors.first() {
        message = format!("{} sample or clip file(s) missing, e.g. {first}", errors.len());
    }
    let mut app = App::new(project, path, None, 48_000, "no audio".into())
        .with_bank(samples)
        .with_clips(clips, streamer)
        .with_settings(settings)
        .with_settings_file(settings_path);
    if recovered || midi {
        // Unsaved until the user saves; the autosave is rewritten from it.
        app.touch();
    }
    app.saved_files = on_disk;
    app.autosave = match &base {
        Some(b) if !stuck => Autosave::new(Some(b), 0),
        _ => Autosave::default(),
    };
    app.lock = lock;
    app.input_device = input;
    // SAFETY: by the caller's promise.
    unsafe { app.scan_plugins() };
    let mut midi = MidiSession::new();
    let mut midi_out = MidiOutSession::new();
    let mut output = Output::new(config, Some(midi.live.clone()), Some(midi_out.slot.clone()));
    let midi_id = match midi_start {
        MidiStart::Off => None,
        MidiStart::Port(id) => Some(id),
        MidiStart::First => midi::first_input().map(|p| p.id),
    };
    if midi_id.is_some() {
        let status = midi.open(&mut app, midi_id);
        message = format!("{message}  {status}");
    }
    if midi_out_start.is_some() {
        let status = midi_out.open(&mut app, midi_out_start);
        message = format!("{message}  {status}");
    }
    if let Err(e) = output.open(&mut app) {
        message = format!("No audio output ({e}). Retrying; editing and export still work.");
    } else if output.fallback {
        message = format!("The chosen output device is missing; playing on the default. {message}");
    }
    output.next_check = Instant::now() + if output.stream.is_some() { DEVICE_CHECK } else { output.retry };
    app.set_status(match notice {
        Some(n) => format!("{n}  {message}"),
        None => message,
    });

    let session = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
        // When the screen last changed, or input came.
        let mut last_change = Instant::now();
        // Whether a batch that ran out of time had seen a key or a resize:
        // input already waiting after it was given before the user saw
        // what that batch did.
        let mut carried_stale = false;
        // What the waits for input also wake for: the plugins' windows,
        // timers and descriptors.
        let mut wake = Wake { messages: cfg!(windows), ..Wake::default() };
        loop {
            // What plugins (and AppKit) autorelease is let go of each time
            // round.
            let _pool = crate::clap::window::Pool::push();
            // Idle, the screen is drawn less often: nothing on it moves.
            let idle = last_change.elapsed() > IDLE_AFTER;
            let mut timeout = match idle {
                false => FRAME,
                true if app.plugins_playing() => PLUGIN_IDLE_FRAME,
                true => IDLE_FRAME,
            };
            if let Some(due) = app.plugins.next_timer() {
                timeout = timeout.min(due.saturating_duration_since(Instant::now()));
            }
            if let Some(within) = app.plugins.wake_within() {
                timeout = timeout.min(within);
            }
            let round;
            (wake.fds, round) = app.plugins.fds();
            // From the first event: the wait for it is not work.
            let mut batch = None;
            // A click aims at the frame the user sees: after a key or a
            // resize in the same batch, what it points at may have moved.
            let mut stale = false;
            let mut waiting = None;
            if std::mem::take(&mut carried_stale) {
                waiting = term.poll_waking(Duration::ZERO, &mut wake).map_err(|e| e.to_string())?;
                stale = waiting.is_some();
            }
            while let Some(ev) = match waiting.take() {
                Some(ev) => Some(ev),
                None => term.poll_waking(timeout, &mut wake).map_err(|e| e.to_string())?,
            } {
                let start = *batch.get_or_insert_with(Instant::now);
                last_change = Instant::now();
                match ev {
                    Event::Key(k) => {
                        app.handle_key(k);
                        stale = true;
                    }
                    Event::Repeat(k) => {
                        app.repeat_key(k);
                        stale = true;
                    }
                    Event::Paste { text, cut } => {
                        app.paste(&text, cut);
                        stale = true;
                    }
                    Event::Mouse(m) if stale && !matches!(m.kind, MouseKind::Release) => {}
                    Event::Mouse(m) => {
                        // Clicks before it in this batch may have changed
                        // what is where; drawing again (without sending it)
                        // resolves the pointer against the current state.
                        app.draw(&mut screen);
                        app.handle_mouse(m);
                    }
                    Event::Resize => {
                        // Drawn now (not sent), so input after it in this
                        // batch meets the size guard as the new size has it.
                        let (w, h) = term.size();
                        screen.resize(w, h);
                        screen.invalidate();
                        app.draw(&mut screen);
                        stale = true;
                    }
                }
                timeout = Duration::ZERO;
                // A flood of input still lets the rest of the loop run.
                if start.elapsed() > FRAME {
                    carried_stale = stale;
                    break;
                }
            }
            if term::end_requested() {
                return Err("ended by a signal".into());
            }
            term.check_wake(&mut wake).map_err(|e| e.to_string())?;
            app.serve_main_thread(&std::mem::take(&mut wake.ready), round);
            output.poll(&mut app);
            midi.poll(&mut app);
            midi_out.poll(&mut app);
            app.tick();
            if app.quit {
                return Ok(());
            }
            if let Some(on) = app.take_mouse_request() {
                if let Err(e) = term.set_mouse(on) {
                    app.set_status(format!("The terminal did not take the mouse setting: {e}"));
                }
            }
            let (w, h) = term.size();
            screen.resize(w, h);
            app.draw(&mut screen);
            out.clear();
            screen.flush_into(&mut out);
            if !out.is_empty() {
                last_change = Instant::now();
                term.write(&out).map_err(|e| e.to_string())?;
            }
        }
    }));
    match session {
        Ok(Ok(())) => {
            app.end_recording();
            // A normal end: saved, or the user chose to discard the edits.
            app.autosave.discard();
        }
        // The session is ending without the user deciding about unsaved
        // edits: keep them for the next start.
        Ok(Err(e)) => {
            app.end_recording();
            let kept = app.autosave_now();
            return Err(format!("{e}{kept}"));
        }
        Err(panic) => {
            let _ = app.autosave_now();
            drop(term);
            std::panic::resume_unwind(panic);
        }
    }
    drop(term);
    drop(midi);
    drop(output);
    // After the engine: what it sent last is let go.
    drop(midi_out);
    Ok(())
}

/// Sets the round trip in the settings file at `path` to `us`
/// microseconds, keeping the rest of it as it is. An editor running
/// takes it up the next time it saves its settings.
pub fn save_round_trip(path: &Path, us: u32) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let _lock = lock_settings(path)?;
    let old = match crate::fsutil::read_text(path, settings_mod::MAX_FILE_BYTES) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut s =
        settings_mod::parse(&old).map_err(|e| format!("the settings file has a mistake ({e}); it was not changed"))?;
    s.recording.round_trip_us = us;
    let text = settings_mod::update_text(&old, &s)?;
    crate::fsutil::write_atomic(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Locks the settings file at `path` for one save, waiting a moment for
/// another session's to end. Without the lock nothing is saved: two
/// sessions saving unlocked could each lose the other's change.
fn lock_settings(path: &Path) -> Result<Lock, String> {
    for _ in 0..50 {
        match Lock::acquire(path) {
            Ok(l) => return Ok(l),
            Err(lock::Error::Held(_)) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("{}; the settings were not saved", e.describe(path))),
        }
    }
    Err("another session is saving the settings file; close the page again to retry".into())
}

/// Where a session autosaves, its lock, and news for the status line.
type SessionLock = (Option<PathBuf>, Option<Lock>, Option<String>);

/// Locks the project at `path`, or else an untitled session's slot in
/// `state` (TINVO's state directory). Returns where the session's autosave
/// goes, as if its project were saved there (`None`: nowhere), the lock,
/// and news for the status line. Fails when another session has the
/// project open.
fn session_lock(path: Option<&Path>, state: Option<&Path>) -> Result<SessionLock, String> {
    // Without its lock a session neither autosaves nor recovers: another
    // session may have the same project, and so the same autosave.
    let unlocked = |e: &lock::Error, p: &Path| {
        Some(format!("Warning: {}; another session could open it too, and it is not autosaved.", e.describe(p)))
    };
    if let Some(p) = path {
        if autosave::is_autosave(p) {
            return Err(format!("{} is an autosave: open its project to recover it", p.display()));
        }
        return match Lock::acquire(p) {
            Ok(l) => Ok((Some(p.to_path_buf()), Some(l), None)),
            Err(e @ lock::Error::Held(_)) => Err(e.describe(p)),
            Err(e) => Ok((None, None, unlocked(&e, p))),
        };
    }
    let Some(dir) = state else { return Ok((None, None, None)) };
    let first = autosave::untitled_in(dir, 1);
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Ok((None, None, unlocked(&lock::Error::Io(e), &first)));
    }
    // A free slot with an autosave was left by a session that crashed, so
    // it comes first; then the first free one.
    let slots = || (1..=autosave::UNTITLED_SLOTS).map(|s| autosave::untitled_in(dir, s));
    let left = slots().filter(|b| autosave::path_for(Some(b)).is_some_and(|a| a.is_file()));
    for base in left.chain(slots()) {
        match Lock::acquire(&base) {
            Ok(l) => return Ok((Some(base), Some(l), None)),
            Err(lock::Error::Held(_)) => {}
            Err(e) => return Ok((None, None, unlocked(&e, &base))),
        }
    }
    Err(format!("{} untitled sessions are running already; open a project file instead", autosave::UNTITLED_SLOTS))
}

/// The answer to the recovery question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    Recover,
    Discard,
}

/// What a key means on the recovery screen: `Some(None)` quits without
/// deciding (the autosave stays), `None` is not an answer.
fn recovery_key(key: Key) -> Option<Option<Recovery>> {
    match key {
        Key::Char('y' | 'Y') => Some(Some(Recovery::Recover)),
        Key::Char('n' | 'N') => Some(Some(Recovery::Discard)),
        Key::Char('q') | Key::Esc | Key::Ctrl('c' | 'q') => Some(None),
        _ => None,
    }
}

/// What `key` answers to the recovery question, on a screen `small` or
/// not: on one too short to show the answers, only quitting.
fn recovery_answer(key: Key, small: bool) -> Option<Option<Recovery>> {
    recovery_key(key).filter(|a| !small || a.is_none())
}

/// Rows the recovery question needs to show every answer.
const RECOVERY_ROWS: u16 = 9;

/// "3 min ago" and the like, for when the autosave was written.
fn age(d: Duration) -> String {
    match d.as_secs() {
        s if s < 60 => format!("{s} s ago"),
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

/// Asks, full screen, whether to recover an autosave. `None`: quit.
fn ask_recovery(
    term: &mut Terminal,
    screen: &mut Screen,
    out: &mut String,
    found: &autosave::Found,
    theme: &Theme,
    damaged: Option<&str>,
) -> Result<Option<Recovery>, String> {
    let when = found.modified.and_then(|m| m.elapsed().ok()).map_or(String::new(), |d| format!(" {}", age(d)));
    let text = theme.get(Role::Text);
    ask(term, screen, out, theme, |screen| {
        // Too short to show the answers, only quitting is taken: the
        // autosave stays for the next start.
        let small = screen.height() < RECOVERY_ROWS;
        screen.put(2, 1, "Unsaved changes found", theme.get(Role::Warning).bold());
        if small {
            screen.put(2, 2, TOO_SHORT, text);
        }
        screen.put(2, 3, "The last session ended without saving. Its edits were autosaved", text);
        screen.put(2, 4, &format!("{when} to {}", found.path.display()), text);
        let discard =
            if damaged.is_some() { "quit; the autosave stays" } else { "discard them and delete the autosave" };
        let answers = [
            ("y", "recover them; they stay unsaved until you save"),
            ("n", discard),
            ("q", "quit and decide next time"),
        ];
        put_answers(screen, 6, &answers, theme);
        if let Some(e) = damaged {
            screen.put(2, 10, &format!("The project itself could not be read: {e}"), theme.get(Role::Warning));
        }
        move |key| recovery_answer(key, small)
    })
}

/// What a question says on a screen too short for its answers.
const TOO_SHORT: &str = "Make the terminal taller to answer; q quits";

/// A question's answers from row `y` on: each its key and what it does.
fn put_answers(screen: &mut Screen, y: u16, answers: &[(&str, &str)], theme: &Theme) {
    for (y, (k, what)) in (y..).zip(answers) {
        let x = screen.put(4, y, k, theme.get(Role::AnswerKey));
        screen.put(4 + x + 2, y, what, theme.get(Role::Text));
    }
}

/// Asks a question, full screen, before the editor opens: `draw` draws it
/// and gives what each key answers on the screen as it is.
fn ask<T, F: Fn(Key) -> Option<T>>(
    term: &mut Terminal,
    screen: &mut Screen,
    out: &mut String,
    theme: &Theme,
    draw: impl Fn(&mut Screen) -> F,
) -> Result<T, String> {
    loop {
        if term::end_requested() {
            return Err("ended by a signal; an autosave stays for the next start".into());
        }
        let (w, h) = term.size();
        screen.resize(w, h);
        screen.set_canvas(theme.get(Role::Canvas));
        screen.clear();
        let answer = draw(screen);
        out.clear();
        screen.flush_into(out);
        term.write(out).map_err(|e| e.to_string())?;
        while let Some(ev) = term.poll(Duration::from_millis(100)).map_err(|e| e.to_string())? {
            // A signal comes before a key that waited with it.
            if term::end_requested() {
                break;
            }
            match ev {
                Event::Key(k) | Event::Repeat(k) => {
                    if let Some(a) = answer(k) {
                        return Ok(a);
                    }
                }
                Event::Resize => screen.invalidate(),
                // The question is answered with keys.
                Event::Mouse(_) | Event::Paste { .. } => {}
            }
        }
    }
}

/// The most servers one question names. An answer is only about those
/// shown: what is on any more stays out.
const SERVERS_ASKED: usize = 5;

/// What a prompt for a path starts with: `path`, which the project names,
/// unless its server is not allowed. Taken as it stands it would count as
/// one the user typed, and allow the server.
fn offered(path: String) -> String {
    if crate::servers::refusal(Path::new(&path)).is_some() { String::new() } else { path }
}

/// Asks, full screen, whether to connect to the servers a project names.
/// `None`: quit.
fn ask_servers(
    term: &mut Terminal,
    screen: &mut Screen,
    out: &mut String,
    servers: &[String],
    theme: &Theme,
) -> Result<Option<bool>, String> {
    ask(term, screen, out, theme, |screen| {
        let small = draw_servers(screen, servers, theme);
        move |key| servers_answer(key, small)
    })
}

/// Draws the question about `servers`; whether the screen is too short for
/// its answers.
fn draw_servers(screen: &mut Screen, servers: &[String], theme: &Theme) -> bool {
    let text = theme.get(Role::Text);
    let (w, h) = (screen.width(), screen.height());
    let shown = &servers[..servers.len().min(SERVERS_ASKED)];
    let answers = 7 + shown.len() as u16;
    let small = h < answers + 3;
    screen.put(2, 1, "This project plays files on another computer", theme.get(Role::Warning).bold());
    if small {
        screen.put(2, 2, TOO_SHORT, text);
        return true;
    }
    screen.put(2, 3, "Opening them makes Windows connect there, and may sign you in", text);
    screen.put(2, 4, "to it. Say yes only if you know it.", text);
    for (y, name) in (6..).zip(shown) {
        let name = crate::tui::printable_line(name);
        screen.put(4, y, &keep_end(&name, usize::from(w.saturating_sub(6))), text.bold());
    }
    if servers.len() > shown.len() {
        let more = format!("and {} more, which stay out", servers.len() - shown.len());
        screen.put(4, answers - 1, &more, text);
    }
    let what =
        [("y", "connect there until TINVO closes"), ("n", "open the project without these files"), ("q", "quit")];
    put_answers(screen, answers, &what, theme);
    let always = "To always allow one, see trusted_servers in the settings file";
    screen.put(2, answers + 3, always, theme.get(Role::Dim));
    false
}

/// What `key` answers to the question about servers, `None` if nothing: on
/// a screen `small`, only quitting.
fn servers_answer(key: Key, small: bool) -> Option<Option<bool>> {
    let answer = match key {
        Key::Char('y' | 'Y') => Some(true),
        Key::Char('n' | 'N') => Some(false),
        Key::Char('q') | Key::Esc | Key::Ctrl('c' | 'q') => None,
        _ => return None,
    };
    (!small || answer.is_none()).then_some(answer)
}

/// `text` in at most `width` columns, its start cut: whose server a name
/// gives is said at its end.
fn keep_end(text: &str, width: usize) -> String {
    if screen::text_width(text) <= width {
        return text.to_string();
    }
    let mut from = text.char_indices().map(|(i, _)| i);
    let end = from.find(|&i| screen::text_width(&text[i..]) < width).unwrap_or(text.len());
    format!("…{}", &text[end..])
}

/// The ruler's labels for `beats` (column, bar, beat), with a space between
/// any two. Every bar is labelled, as its bar number alone where `bar.1`
/// would run into the next bar; beats are labelled where they fit.
fn ruler_labels(beats: &[(u16, u32, u32)]) -> Vec<(u16, String)> {
    let bars: Vec<(u16, u32)> = beats.iter().filter(|b| b.2 == 1).map(|&(x, bar, _)| (x, bar)).collect();
    let mut out: Vec<(u16, String)> = bars
        .iter()
        .enumerate()
        .map(|(k, &(x, bar))| {
            let next = bars.get(k + 1).map_or(u16::MAX, |b| b.0);
            let full = format!("{bar}.1");
            (x, if x + (full.len() as u16) < next { full } else { bar.to_string() })
        })
        .collect();
    for &(x, bar, beat) in beats.iter().filter(|b| b.2 != 1) {
        let label = format!("{bar}.{beat}");
        let end = x + label.len() as u16;
        if out.iter().all(|(o, l)| end < *o || x > o + l.len() as u16) {
            out.push((x, label));
        }
    }
    out
}

/// The title of the piano roll or automation view: the view, the track's
/// name cut to fit and the key back to the grid, all left of the step
/// columns.
fn view_title(view: &str, name: &str, key: &str) -> String {
    let tail = format!(" {key}: grid");
    let room = usize::from(LEFT - 2).saturating_sub(screen::text_width(view) + 3 + screen::text_width(&tail));
    format!("{view} · {}{tail}", screen::pad(name, room))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;

    fn app() -> App {
        App::new(Project::demo(), None, None, 48_000, "test".into())
    }

    #[test]
    fn moving_an_effect_is_an_undo_step() {
        let mut a = App::new(Project::demo(), None, None, 48_000, "t".into());
        keys(&mut a, &[Key::Tab, Key::Char('f'), Key::Char('f'), Key::Char('f'), Key::Char('.')]);
        assert_eq!(a.page, Page::Inserts);
        let slots =
            |a: &App| a.project.tracks[0].chain[..2].iter().map(|s| s.as_ref().map(|d| d.kind)).collect::<Vec<_>>();
        assert_eq!(slots(&a), [Some(EffectKind::Eq), None]);
        let steps = a.undo.len();
        a.dirty = false;
        keys(&mut a, &[Key::Char('>')]);
        assert_eq!(slots(&a), [None, Some(EffectKind::Eq)]);
        assert!(a.dirty, "a moved effect is an unsaved change");
        assert_eq!(a.undo.len(), steps + 1);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(slots(&a), [Some(EffectKind::Eq), None]);
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(slots(&a), [None, Some(EffectKind::Eq)]);
    }

    #[test]
    fn the_song_view_shows_its_own_keys_and_keeps_the_focus() {
        let mut a = App::new(Project::demo(), None, None, 48_000, "t".into());
        keys(&mut a, &[Key::Tab, Key::Char('S')]);
        assert_eq!(a.focus, Focus::Grid);
        let mut s = Screen::new(120, 30);
        a.draw(&mut s);
        let last = s.row_text(29);
        assert!(last.contains("repeat") && last.contains("marker"), "{last}");
        assert!(!last.contains("pitch") && !last.contains("vel"), "{last}");
        keys(&mut a, &[Key::Tab]);
        assert_eq!(a.focus, Focus::Grid, "the panel cannot be selected in the song view");
        keys(&mut a, &[Key::Char('S'), Key::Tab]);
        assert_eq!(a.focus, Focus::Params);
    }

    fn keys(app: &mut App, ks: &[Key]) {
        for &k in ks {
            app.handle_key(k);
        }
    }

    #[test]
    fn a_typed_name_is_in_the_starting_folder_whatever_that_is_called() {
        #[cfg(unix)]
        let name = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"m\xfcsik").to_owned();
        #[cfg(windows)]
        let name = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x6d, 0xd800]);
        assert!(name.to_str().is_none(), "not Unicode");
        let mut app = app();
        app.home = std::env::temp_dir().join(name);
        assert_eq!(app.typed_path("song.wav"), app.home.join("song.wav"));
    }

    #[test]
    fn nothing_typed_acts_while_the_editor_is_hidden() {
        let mut a = app();
        a.track = 0;
        let steps = a.project.tracks[0].steps[0];
        a.draw(&mut Screen::new(MIN_W - 1, MIN_H));
        keys(&mut a, &[Key::Char('X'), Key::Enter]);
        a.paste("x", false);
        assert!(a.project.tracks[0].steps[0] == steps && !a.dirty, "a pattern cleared out of sight");
        // Nor a paste into a prompt, or a MIDI key in step entry.
        a.mode = Mode::Prompt(PromptKind::Rename, String::new());
        a.paste("x", false);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Rename, String::new()));
        a.mode = Mode::Normal;
        a.step_entry = true;
        let step = a.step;
        a.midi_message(Message::NoteOn { channel: 0, note: 60, velocity: 100 });
        a.midi_message(Message::NoteOff { channel: 0, note: 60 });
        assert!(a.project.tracks[0].steps[0] == steps && a.step == step, "a step written out of sight");
        a.step_entry = false;
        // Larger again, keys act.
        a.draw(&mut Screen::new(MIN_W, MIN_H));
        keys(&mut a, &[Key::Char('X')]);
        assert!(a.project.tracks[0].steps[0] != steps);
    }

    #[test]
    fn a_drag_out_of_sight_ends_without_acting() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Char('v')]);
        let i = (0..12).find(|&i| a.project.tracks[a.track].steps[0][i].is_none()).unwrap();
        let p = a.roll_note;
        let at = spot(&a, Target::Note(i, p));
        click(&mut a, Target::Note(i, p));
        let has = |a: &App| a.project.tracks[a.track].steps[0][i].is_some_and(|s| s.has_note(p));
        assert!(has(&a));
        // Pressed on the note, the terminal shrinks, the button is let go.
        frame(&a);
        mouse(&mut a, MouseKind::Press(Button::Left), at);
        a.draw(&mut Screen::new(MIN_W - 1, MIN_H));
        mouse(&mut a, MouseKind::Release, at);
        // Larger again, a release anywhere no longer removes it.
        frame(&a);
        mouse(&mut a, MouseKind::Release, (0, 29));
        assert!(has(&a), "the note pressed before the shrink stays");
    }

    #[test]
    fn a_screen_too_short_for_the_recovery_answers_takes_only_quitting() {
        assert_eq!(recovery_answer(Key::Char('n'), false), Some(Some(Recovery::Discard)));
        assert_eq!(recovery_answer(Key::Char('n'), true), None);
        assert_eq!(recovery_answer(Key::Char('y'), true), None);
        assert_eq!(recovery_answer(Key::Char('q'), true), Some(None));
    }

    #[test]
    fn the_question_about_servers_names_each_and_takes_clear_answers() {
        let theme = Theme::default();
        let names = |n: usize| (0..n).map(|i| format!("nas{i}.example")).collect::<Vec<_>>();
        let drawn = |servers: &[String], w: u16, h: u16| {
            let mut s = Screen::new(w, h);
            let small = draw_servers(&mut s, servers, &theme);
            (small, (0..h).map(|y| s.row_text(y).trim_end().to_string()).collect::<Vec<_>>())
        };
        // At the smallest size, with as many as are named at once, and more.
        let (small, rows) = drawn(&names(7), MIN_W, MIN_H);
        let text = rows.join("\n");
        assert!(!small && (0..SERVERS_ASKED).all(|i| text.contains(&format!("nas{i}.example"))), "{text}");
        assert!(!text.contains("nas5") && text.contains("and 2 more, which stay out"), "{text}");
        for answer in ["y  connect", "n  open the project without", "q  quit"] {
            assert!(text.contains(answer), "{answer}: {text}");
        }
        assert!(text.contains("see trusted_servers in the settings file"), "{text}");
        assert!(rows.iter().all(|r| screen::text_width(r) < usize::from(MIN_W)), "cut: {text}");
        // Whose server a long name gives is not cut off.
        let long = format!("nas.studio.{}.evil.example", "a".repeat(90));
        let (_, rows) = drawn(&[long], MIN_W, MIN_H);
        assert!(rows[6].trim_start().starts_with('…') && rows[6].ends_with(".evil.example"), "{}", rows[6]);
        // Nor can one pass for another by what does not show.
        let (_, rows) = drawn(&["nas\u{2066}".to_string()], MIN_W, MIN_H);
        assert_ne!(rows[6].trim(), "nas");

        assert_eq!(servers_answer(Key::Char('y'), false), Some(Some(true)));
        assert_eq!(servers_answer(Key::Char('N'), false), Some(Some(false)));
        assert_eq!(servers_answer(Key::Esc, false), Some(None));
        assert_eq!(servers_answer(Key::Enter, false), None);
        // Too short to read, it takes only quitting.
        assert!(drawn(&names(1), MIN_W, 8).0);
        assert_eq!(servers_answer(Key::Char('y'), true), None);
        assert_eq!(servers_answer(Key::Char('q'), true), Some(None));
    }

    #[test]
    #[cfg(windows)]
    fn a_path_typed_allows_its_server_and_one_a_project_names_does_not() {
        let named = r"\\typed-server\music\kick.wav";
        let mut a = app();
        a.project.tracks[0].kind = InstrumentKind::Sampler;
        a.project.tracks[0].sample = Some(named.to_string());
        assert_eq!(a.project.servers_not_allowed(), ["typed-server"]);
        // Nor does Enter on the path a prompt would offer.
        keys(&mut a, &[Key::Esc, Key::Char('o')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::LoadSample, String::new()));
        a.typed_path(r"\\typed-server\other\snare.wav");
        assert!(a.project.servers_not_allowed().is_empty());
        keys(&mut a, &[Key::Esc, Key::Char('o')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::LoadSample, named.to_string()));
    }

    #[test]
    fn the_header_keeps_recording_and_the_name_with_the_longest_labels() {
        let mut a = app();
        a.step_entry = true;
        a.dirty = true;
        for _ in 0..64 {
            a.global_action(Action::PatternLonger);
            a.global_action(Action::BeatsUp);
        }
        for _ in 0..4 {
            a.global_action(Action::StepsFiner);
        }
        a.project.tempo = 120.0;
        a.project.tempo_points[0] = Some(300.0);
        a.play_pos = Some(PlayPosition { entry: Some(0), pattern: 0, step: 0, pulse: 0 });
        for w in [MIN_W, 80] {
            let mut s = Screen::new(w, MIN_H);
            a.draw(&mut s);
            let top = s.row_text(0);
            assert!(top.contains("REC") && top.contains('*'), "{w}: {top}");
            if w >= 80 {
                assert!(top.contains("untitled*"), "{w}: {top}");
            }
        }
    }

    #[test]
    fn the_step_summary_gives_way_to_what_the_title_says_is_missing() {
        let mut a = App::new(Project::default(), None, None, 48_000, "t".into());
        a.edit(Edit::AddTrack(InstrumentKind::Synth));
        a.track = 0;
        let specs = InstrumentKind::Synth.params();
        let at = |id: &str| specs.iter().position(|s| s.id == id).unwrap();
        let choice = |id: &str, text: &str| {
            let i = at(id);
            (0..=specs[i].max as usize).find(|&v| specs[i].format(v as f32) == text).unwrap() as f32
        };
        a.edit(Edit::SetParam { track: 0, index: at("wavetable") as u8, value: choice("wavetable", "file") });
        a.edit(Edit::SetParam { track: 0, index: at("osc1_wave") as u8, value: choice("osc1_wave", "table") });
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        let hint = format!("press {}", a.k(Action::LoadSample));
        assert!(
            (0..MIN_H).any(|y| s.row_text(y).contains(&hint)),
            "{:#?}",
            (0..MIN_H).map(|y| s.row_text(y)).collect::<Vec<_>>()
        );
    }

    #[test]
    fn each_page_names_the_page_f_opens_next() {
        let mut a = app();
        let walk = |a: &mut App| {
            (0..7)
                .map(|_| {
                    keys(a, &[Key::Char('f')]);
                    (a.page, a.status_text().unwrap_or_default().to_string())
                })
                .collect::<Vec<_>>()
        };
        for (grouped, drum) in [(false, true), (true, true), (true, false), (false, false)] {
            a.track = a.project.tracks.iter().position(|t| t.kind.is_drum() == drum).unwrap();
            if grouped {
                keys(&mut a, &[Key::Char('d')]);
            } else {
                a.edit(Edit::SetTrackGroup { track: a.track as u8, group: None });
            }
            assert_eq!(a.track_group().is_some(), grouped);
            a.page = Page::Inserts;
            let seen = walk(&mut a);
            for pair in seen.windows(2) {
                let status = &pair[0].1;
                let next = match pair[1].0 {
                    Page::Instrument => "f: instrument)",
                    Page::Strip => "f: channel strip)",
                    Page::Arp => "f: arpeggiator)",
                    Page::Group => "f: group)",
                    Page::Mix => "f: buses and master)",
                    Page::Inserts => "f: insert effects)",
                    Page::Plugin => unreachable!(),
                };
                let next = format!("({}", next);
                assert!(status.contains(&next), "grouped {grouped}: {status} should name {next}");
            }
            assert_eq!(seen.iter().any(|(p, _)| *p == Page::Group), grouped);
            assert_eq!(seen.iter().any(|(p, _)| *p == Page::Arp), arp::plays(a.project.tracks[a.track].kind));
            // On screen too, at the narrowest, the inserts page's included.
            a.page = Page::Mix;
            keys(&mut a, &[Key::Char('f')]);
            let mut s = Screen::new(MIN_W, MIN_H);
            a.draw(&mut s);
            let news = s.row_text(MIN_H - 2) + &s.row_text(MIN_H - 1);
            assert!(news.contains("(f: instrument)"), "{news}");
        }
    }

    #[test]
    fn the_arpeggiator_has_a_page_of_its_own_where_notes_are_held() {
        let mut a = app();
        let synth = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.page) = (synth, Page::Instrument);
        keys(&mut a, &[Key::Char('f'), Key::Char('f')]);
        assert_eq!((a.page, a.page_params().len()), (Page::Arp, 2 + arp::ap::COUNT));
        // The mode is its first setting.
        a.param = a.page_params()[2];
        keys(&mut a, &[Key::Tab, Key::Right, Key::Right, Key::Right, Key::Down, Key::Left, Key::Left]);
        let screen = |a: &App| {
            let s = frame(a);
            (0..s.height()).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n")
        };
        let text = screen(&a);
        for want in
            ["· arpeggiator", "Arp mode          up-down", "Arp rate              1/8", "Arp gate           50.0 %"]
        {
            assert!(text.contains(want), "{want} in\n{text}");
        }
        let first = strip::first_arp_param(InstrumentKind::Synth).unwrap();
        assert_eq!(a.project.tracks[synth].params[first..first + 2], [3.0, 1.0]);
        keys(&mut a, &[Key::Char('u'), Key::Char('u')]);
        assert_eq!(a.project.tracks[synth].params[first..], [0.0, 3.0, 0.0, 0.5], "undone a parameter at a time");
        // A lane goes on it as on any other.
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.project.tracks[synth].lanes.iter().any(|l| l.target == Some(LaneTarget::Track((3 + first) as u8))));
        // A drum has none: there the page is its strip's.
        a.track = a.project.tracks.iter().position(|t| t.kind.is_drum()).unwrap();
        a.page = Page::Arp;
        assert!(screen(&a).contains("channel strip") && !screen(&a).contains("Arp mode"));
    }

    #[test]
    fn help_scrolls_back_at_once_after_the_screen_grows() {
        let mut a = app();
        a.mode = Mode::Help(0);
        let mut small = Screen::new(80, 24);
        a.draw(&mut small);
        keys(&mut a, &[Key::PageDown; 200]);
        let low = match a.mode {
            Mode::Help(t) => t,
            _ => unreachable!(),
        };
        // Taller and wider: fewer lines, a nearer last page.
        let mut big = Screen::new(200, 60);
        a.draw(&mut big);
        let last = a.help_lines().len() - a.help_rows.get();
        assert!(last < low, "the last page moved up: {last} < {low}");
        keys(&mut a, &[Key::Up]);
        assert_eq!(a.mode, Mode::Help(last - 1), "one press moves the page shown");
        // So does one turn of the wheel.
        a.mode = Mode::Help(low);
        mouse(&mut a, MouseKind::ScrollUp, (10, 10));
        assert_eq!(a.mode, Mode::Help(last - 3));
    }

    #[test]
    fn help_names_the_keys_that_close_a_list_as_they_are_now() {
        let mut a = app();
        a.keys.bind(Action::Quit, vec![Key::Char('q')]);
        let lines = a.help_lines();
        // An entry with its wrapped continuation lines, which have no keys.
        let line = |keys: &str| {
            let at = lines.iter().position(|l| l.keys.trim() == keys).expect("listed");
            let more = lines[at + 1..].iter().take_while(|l| l.keys.trim().is_empty() && !l.heading);
            std::iter::once(&lines[at]).chain(more).map(|l| l.text.trim()).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(line("Esc Ctrl+C"), "cancel a prompt");
        assert!(line("Esc").contains("quit's keys (q)"), "{}", line("Esc"));
        // Ctrl+C, no longer quit's, closes no list; it still cancels a prompt.
        a.mode = Mode::MidiInputs(MidiPicker { output: false, ports: Vec::new(), cursor: 0 });
        keys(&mut a, &[Key::Ctrl('c')]);
        assert!(matches!(a.mode, Mode::MidiInputs(_)));
        keys(&mut a, &[Key::Char('q')]);
        assert!(matches!(a.mode, Mode::Normal));
    }

    #[test]
    fn the_piano_roll_and_automation_take_turns() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Char('A'), Key::Char('v')]);
        assert!(a.roll_active() && !a.auto_view, "v from automation shows the roll");
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.auto_view && !a.roll, "A from the roll shows automation");
        keys(&mut a, &[Key::Char('A')]);
        assert!(!a.auto_view && !a.roll, "and A again the grid, as its title says");
        // From the panel, where A gives a parameter a lane, the title says
        // to leave the panel first.
        keys(&mut a, &[Key::Char('A')]);
        assert!(screen_text(&a).contains(" A: grid"));
        a.focus = Focus::Params;
        assert!(screen_text(&a).contains(" Tab A: grid"), "{}", screen_text(&a));
    }

    #[test]
    fn toggling_steps() {
        let mut a = app();
        a.track = 0; // kick, step 0 is set in the demo
        assert!(a.project.tracks[0].steps[0][0].is_some());
        keys(&mut a, &[Key::Enter]);
        assert!(a.project.tracks[0].steps[0][0].is_none());
        assert!(a.dirty);
        keys(&mut a, &[Key::Right, Key::Char('x')]);
        assert!(a.project.tracks[0].steps[0][1].is_some());
        keys(&mut a, &[Key::Delete]);
        assert!(a.project.tracks[0].steps[0][1].is_none());
    }

    #[test]
    fn cursor_wraps_and_clamps() {
        let mut a = app();
        keys(&mut a, &[Key::Left]);
        assert_eq!(a.step, 15);
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.step, 0);
        for _ in 0..50 {
            a.handle_key(Key::Down);
        }
        assert_eq!(a.track, a.project.tracks.len() - 1);
        // Shrinking the pattern pulls the cursor back inside it.
        a.step = 15;
        keys(&mut a, &[Key::Char('l')]);
        assert_eq!(a.project.pattern_lens[0], 15);
        assert_eq!(a.step, 14);
    }

    #[test]
    fn step_length_keys_wheel_and_beat_labels() {
        let mut a = app();
        let div = |a: &App| a.project.divisions[a.pattern];
        keys(&mut a, &[Key::Char('b')]);
        assert_eq!(div(&a), Division::SixteenthTriplet);
        keys(&mut a, &[Key::Char('b'), Key::Char('b')]);
        assert_eq!(div(&a), Division::ThirtySecond, "stops at the shortest");
        keys(&mut a, &[Key::Char('B'); 5]);
        assert_eq!(div(&a), Division::Eighth, "stops at the longest");
        let s = frame(&a);
        assert!(s.row_text(0).contains("16 steps of 1/8"), "{}", s.row_text(0));
        // Two eighths to the beat, so beats on every other step and a bar
        // every eight.
        let ruler = s.row_text(1);
        let at = |i: u16| ruler.chars().skip(usize::from(LEFT + i * CELL)).take(3).collect::<String>();
        assert_eq!([at(0), at(2), at(6), at(8)], ["1.1", "1.2", "1.4", "2.1"]);
        assert_eq!(at(1).trim(), "");
        let wheel = spot(&a, Target::Division);
        mouse(&mut a, MouseKind::ScrollUp, wheel);
        assert_eq!(div(&a), Division::EighthTriplet);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(div(&a), Division::Sixteenth, "quick nudges are one undo step");
    }

    #[test]
    fn time_signature_keys_wheel_and_bar_lines() {
        let mut a = app();
        let meter = |a: &App| a.project.meters[a.pattern].name();
        keys(&mut a, &[Key::Char('K'), Key::Char('K'), Key::Char('J')]);
        assert_eq!(meter(&a), "6/8");
        let s = frame(&a);
        assert!(s.row_text(0).contains("16 steps of 1/16 in 6/8"), "{}", s.row_text(0));
        // 16ths in 6/8: a beat every two steps, a bar every twelve.
        let ruler = s.row_text(1);
        let at = |i: u16| ruler.chars().skip(usize::from(LEFT + i * CELL)).take(3).collect::<String>();
        assert_eq!([at(0), at(2), at(10), at(12)], ["1.1", "1.2", "1.6", "2.1"]);
        assert_eq!(at(1).trim(), "");
        keys(&mut a, &[Key::Char('J'), Key::Char('J'), Key::Char('J')]);
        assert_eq!(meter(&a), "6/4", "the unit wraps round");
        keys(&mut a, &[Key::Char('k'); 9]);
        assert_eq!(meter(&a), "1/4", "at least one beat");
        let wheel = spot(&a, Target::Meter);
        mouse(&mut a, MouseKind::ScrollUp, wheel);
        assert_eq!(meter(&a), "2/4");
        // Quick nudges are one undo step; the length of the pattern stays.
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(meter(&a), "4/4");
        assert_eq!(a.project.pattern_lens[a.pattern], 16);
    }

    #[test]
    fn ruler_labels_never_run_into_each_other() {
        // 16/16 in 16ths: a beat on every step, with two-digit beats from
        // the tenth; 1/16 in 16ths: a bar on every step.
        let beats: Vec<(u16, u32, u32)> =
            (0..20).map(|i| (i * CELL, 1 + u32::from(i) / 16, 1 + u32::from(i) % 16)).collect();
        let labels = ruler_labels(&beats);
        let mut row = String::new();
        let mut sorted = labels.clone();
        sorted.sort();
        for (x, l) in &sorted {
            assert!(row.is_empty() || row.len() < usize::from(*x), "{sorted:?}");
            row.push_str(&" ".repeat(usize::from(*x) - row.len()));
            row.push_str(l);
        }
        assert_eq!(
            row.split_whitespace().collect::<Vec<_>>(),
            ["1.1", "1.3", "1.5", "1.7", "1.9", "1.11", "1.13", "1.15", "2.1", "2.3"]
        );
        let bars: Vec<(u16, u32, u32)> = (0..12).map(|i| (i * CELL, 1 + u32::from(i), 1)).collect();
        let labels = ruler_labels(&bars);
        assert_eq!(labels.len(), 12, "every bar is labelled");
        assert_eq!(labels[10], (30, "11".to_string()));
        assert_eq!(labels[11], (33, "12.1".to_string()), "the last bar has room");
        // Room to spare keeps the full labels.
        assert_eq!(
            ruler_labels(&[(0, 1, 1), (6, 1, 2), (12, 2, 1)]),
            [(0, "1.1".to_string()), (12, "2.1".to_string()), (6, "1.2".to_string())]
        );
    }

    #[test]
    fn copying_a_pattern_keeps_its_step_length() {
        let mut a = app();
        keys(&mut a, &[Key::Char('b'), Key::Char('y'), Key::Char('n'), Key::Char('Y')]);
        assert_eq!(a.pattern, 1);
        assert_eq!(a.project.divisions[1], Division::SixteenthTriplet);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.divisions[1], Division::Sixteenth);
        // The time signature goes with it.
        keys(&mut a, &[Key::Char('N'), Key::Char('K'), Key::Char('y'), Key::Char('n'), Key::Char('Y')]);
        assert_eq!(a.project.meters[1].name(), "5/4");
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.meters[1], Meter::default());
        // Clearing keeps them.
        keys(&mut a, &[Key::Char('B'), Key::Char('X')]);
        assert_eq!(a.project.divisions[1], Division::EighthTriplet);
    }

    #[test]
    fn step_editing_updates_step_and_brush() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.track = bass;
        a.step = 0;
        let before = a.project.tracks[bass].steps[0][0].unwrap();
        keys(&mut a, &[Key::Char('.'), Key::Char('>'), Key::Char(']'), Key::Char('}')]);
        let after = a.project.tracks[bass].steps[0][0].unwrap();
        assert_eq!(after.note, before.note + 13);
        assert_eq!(after.velocity, (before.velocity + 8).min(127));
        assert_eq!(after.length, before.length + 1);
        // A new step uses the edited values.
        a.step = 1;
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.project.tracks[bass].steps[0][1], Some(after));
        // Editing an empty step only changes the brush.
        a.step = 2;
        keys(&mut a, &[Key::Char(',')]);
        assert!(a.project.tracks[bass].steps[0][2].is_none());
        assert_eq!(a.brushes[bass].note, after.note - 1);
    }

    #[test]
    fn parameter_editing() {
        let mut a = app();
        a.track = 0;
        keys(&mut a, &[Key::Tab]);
        assert_eq!(a.focus, Focus::Params);
        let gain = a.project.tracks[0].gain_db;
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.project.tracks[0].gain_db, gain + 0.5);
        keys(&mut a, &[Key::Down, Key::PageDown]);
        assert!((a.project.tracks[0].pan + 0.5).abs() < 1e-6);
        // Kick decay is instrument parameter 1, i.e. panel row 3.
        keys(&mut a, &[Key::Down, Key::Down, Key::Right]);
        assert!((a.project.tracks[0].params[1] - 0.45 * 1.1).abs() < 1e-5);
        keys(&mut a, &[Key::Char('0')]);
        assert_eq!(a.project.tracks[0].params[1], 0.45);
        // Cannot move past the last parameter of the page.
        for _ in 0..20 {
            a.handle_key(Key::Down);
        }
        let n = a.project.tracks[0].kind.params().len();
        assert_eq!(a.param, 2 + n - 1);
    }

    #[test]
    fn the_channel_strip_page() {
        let (tx, mut rx) = spsc::channel(256);
        let mut a =
            App::new(Project::demo(), None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "t".into());
        let kind = a.project.tracks[0].kind;
        let n = kind.params().len();
        keys(&mut a, &[Key::Tab, Key::Down, Key::Down, Key::Char('f')]);
        assert_eq!(a.page, Page::Strip);
        // The page starts at the strip's first parameter, after volume and pan.
        assert_eq!(a.param, 2 + n);
        assert_eq!(a.param_spec(a.param).id, "hp_freq");
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        let text: String = (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        assert!(text.contains("channel strip") && text.contains("Mid gain") && !text.contains("Decay"), "{text}");
        while rx.pop().is_some() {}
        // Mid gain is strip parameter 4.
        keys(&mut a, &[Key::Down, Key::Down, Key::Down, Key::Down, Key::Right]);
        let index = n + strip::sp::MID_GAIN;
        assert_eq!(a.project.tracks[0].params[index], 0.5);
        let mut got = None;
        while let Some(cmd) = rx.pop() {
            if let Command::Edit(e) = cmd {
                got = Some(e);
            }
        }
        assert_eq!(got, Some(Edit::SetParam { track: 0, index: index as u8, value: 0.5 }));
        // Strip parameters can be automated like any other.
        keys(&mut a, &[Key::Char('A')]);
        assert_eq!(
            a.project.tracks[0].lanes.iter().filter(|l| l.target == Some(LaneTarget::Track(2 + index as u8))).count(),
            1
        );
        // On through the buses and the inserts back to the instrument page;
        // the cursor follows.
        keys(&mut a, &[Key::Tab, Key::Char('f'), Key::Char('f'), Key::Char('f')]);
        assert!(a.page == Page::Instrument && a.param == 2);
        keys(&mut a, &[Key::Char('u'), Key::Char('u')]);
        assert_eq!(a.project.tracks[0].params[index], 0.0);
    }

    #[test]
    fn the_group_page_edits_and_automates_the_track_s_group() {
        let (tx, mut rx) = spsc::channel(256);
        let shared = Arc::new(Shared::new());
        let mut a = App::new(Project::demo(), None, Some(EngineLink::new(tx, shared.clone())), 48_000, "t".into());
        a.track = 0;
        keys(&mut a, &[Key::Char('d'), Key::Tab, Key::Down, Key::Down, Key::Char('f'), Key::Char('f')]);
        assert_eq!(a.page, Page::Group);
        assert_eq!(a.param_spec(a.param).id, "hp_freq", "the page starts at the strip");
        let text = screen_text(&a);
        assert!(text.contains("Group 1 · group of 1 track · comp") && text.contains("Mid gain"), "{text}");
        assert!(text.contains("Send reverb") && !text.contains("Send key"), "no key send: {text}");
        // A muted group says so: in its title, the status and its tracks' tag.
        keys(&mut a, &[Key::Char('Q')]);
        let text = screen_text(&a);
        assert!(text.contains("Group 1 · MUTED · group of") && text.contains("G1× "), "{text}");
        assert_eq!(a.status_text(), Some("Group 1 muted"));
        keys(&mut a, &[Key::Char('Q')]);
        assert!(!screen_text(&a).contains("MUTED") && a.status_text() == Some("Group 1 unmuted"));
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Down, Key::Down, Key::Down, Key::Down, Key::Right]);
        assert_eq!(a.project.groups[0].params[strip::sp::MID_GAIN], 0.5);
        let mut got = Vec::new();
        while let Some(cmd) = rx.pop() {
            if let Command::Edit(e) = cmd {
                got.push(e);
            }
        }
        let index = strip::sp::MID_GAIN as u8;
        assert_eq!(got, [Edit::SetGroupParam { group: 0, index, value: 0.5 }]);
        // Volume and pan come first, as on a track's pages.
        keys(&mut a, &[Key::Up; 6]);
        assert_eq!(a.param_spec(a.param).id, "volume");
        keys(&mut a, &[Key::Left]);
        assert!(a.project.groups[0].gain_db < 0.0);
        assert_eq!(a.project.tracks[0].gain_db, Project::demo().tracks[0].gain_db);
        // A lane on a group parameter sits on the selected track.
        keys(&mut a, &[Key::Down, Key::Down, Key::Down, Key::Down, Key::Down, Key::Down, Key::Char('A')]);
        let target = Some(LaneTarget::Group { group: 0, index: 2 + index });
        assert_eq!(a.project.tracks[0].lanes.iter().filter(|l| l.target == target).count(), 1);
        // The group's compression shows in the title.
        shared.group_reduction[0].fetch_max_non_negative(6.0);
        shared.group_peaks[0].fetch_max_non_negative(0.5);
        a.tick();
        let text = screen_text(&a);
        let title = text.lines().find(|l| l.contains("· comp GR -6")).unwrap_or_else(|| panic!("{text}"));
        assert!(title.contains("▇▇▇"), "the group's level: {title}");
    }

    #[test]
    fn meters_show_reduction_and_loudness() {
        let shared = Arc::new(Shared::new());
        let project = Project::demo();
        let mut e = Engine::with_edits(48_000.0, &project.to_edits(), shared.clone(), None);
        e.handle(Command::Play);
        let mut out = vec![0.0f32; 2 * 512];
        for _ in 0..(4 * 48_000 / 512) {
            e.process(&mut out);
        }
        let (tx, _rx) = spsc::channel(256);
        let mut a = App::new(project, None, Some(EngineLink::new(tx, shared)), 48_000, "t".into());
        a.tick();
        let text = |a: &App| {
            let mut s = Screen::new(140, 40);
            a.draw(&mut s);
            (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n")
        };
        // The demo runs 3 dB hot into the limiter.
        keys(&mut a, &[Key::Char('f'), Key::Char('f')]);
        let t = text(&a);
        assert!(t.contains("limiter GR -") && !t.contains("I   -   LUFS"), "{t}");
        assert!(t.contains(" LUFS  t  CPU"), "{t}");
        // The bass compresses.
        a.track = 5;
        keys(&mut a, &[Key::Char('f'), Key::Char('f')]);
        assert_eq!(a.page, Page::Instrument);
        keys(&mut a, &[Key::Char('f')]);
        let t = text(&a);
        assert!(t.contains("channel strip · comp GR -"), "{t}");
    }

    /// An app driving an engine on this thread, with live notes and takes.
    fn live_app(project: Project) -> (Box<Engine>, Arc<Mailbox<Message>>, App) {
        let shared = Arc::new(Shared::new());
        let (tx, rx) = spsc::channel(COMMAND_QUEUE);
        let (take_tx, take_rx) = spsc::channel(TAKE_QUEUE);
        let mut e = Engine::with_edits(48_000.0, &project.to_edits(), shared.clone(), Some(rx));
        let live = Arc::new(Mailbox::new(LIVE_QUEUE));
        e.attach_live(live.clone());
        e.attach_takes(take_tx);
        let mut a = App::new(project, None, Some(EngineLink::new(tx, shared).with_takes(take_rx)), 48_000, "t".into());
        a.tick();
        (e, live, a)
    }

    fn run_engine(e: &mut Engine, frames: usize) {
        let mut out = vec![0.0f32; 2 * frames];
        e.process(&mut out);
    }

    /// One synth track, four 16ths of 6000 frames.
    fn four_steps() -> Project {
        let mut p = Project::default();
        p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        p.apply(Edit::SetPatternLength { pattern: 0, len: 4 }).unwrap();
        p
    }

    #[test]
    fn notes_recorded_on_the_steps_match_step_entry_and_undo_as_one() {
        let (mut e, live, mut a) = live_app(four_steps());
        a.recording.quantize = true;
        keys(&mut a, &[Key::Char('C')]);
        assert!(a.status_text().unwrap().starts_with("Recording notes into"), "{:?}", a.status_text());
        let note = |n, v| live.push(Message::note(0, n, v)).unwrap();
        run_engine(&mut e, 6000);
        // A note on step 1 and, a little late, a chord on step 2.
        note(60, 100);
        run_engine(&mut e, 3000);
        note(60, 0);
        run_engine(&mut e, 4000);
        note(64, 90);
        note(67, 90);
        a.tick();
        assert!(frame(&a).row_text(0).contains("● REC NOTES"), "{}", frame(&a).row_text(0));
        run_engine(&mut e, 2000);
        note(64, 0);
        note(67, 0);
        run_engine(&mut e, 1000);
        a.tick();
        keys(&mut a, &[Key::Char('C')]);
        // The take is written once the engine has stopped recording.
        assert_eq!(a.project.tracks[0].steps[0][1], None);
        run_engine(&mut e, 64);
        a.tick();
        assert_eq!(a.status_text(), Some("Recorded 2 steps"));
        assert!(a.playing, "playback goes on");
        // Step entry of the same notes writes the same steps.
        let mut b = App::new(four_steps(), None, None, 48_000, "t".into());
        (b.step_entry, b.step) = (true, 1);
        for m in [
            Message::NoteOn { channel: 0, note: 60, velocity: 100 },
            Message::NoteOff { channel: 0, note: 60 },
            Message::NoteOn { channel: 0, note: 64, velocity: 90 },
            Message::NoteOn { channel: 0, note: 67, velocity: 90 },
            Message::NoteOff { channel: 0, note: 64 },
            Message::NoteOff { channel: 0, note: 67 },
        ] {
            b.midi_message(m);
        }
        assert!(a.project.tracks[0].steps[0][1].is_some());
        assert_eq!(a.project.tracks[0].steps[0], b.project.tracks[0].steps[0]);
        keys(&mut a, &[Key::Char('u')]);
        assert!(a.project.tracks[0].steps[0].iter().all(Option::is_none));
        // Notes played after recording stopped write nothing.
        note(62, 100);
        run_engine(&mut e, 64);
        a.tick();
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(a.project.tracks[0].steps[0], b.project.tracks[0].steps[0]);
    }

    #[test]
    fn a_count_in_then_a_replacing_pass_with_its_timing() {
        let mut p = four_steps();
        p.apply(Edit::SetStep { track: 0, pattern: 0, step: 3, value: Some(Step::new(48, 100, 1)) }).unwrap();
        let (mut e, live, mut a) = live_app(p);
        a.recording = Recording { replace: true, quantize: false, count_in: 1, round_trip_us: 0 };
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 100);
        a.tick();
        assert!(frame(&a).row_text(0).contains("COUNT 1/4"), "{}", frame(&a).row_text(0));
        // A third of a step before the count-in ends: the first step, early.
        run_engine(&mut e, 94_000 - 100);
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 1000);
        live.push(Message::note(0, 60, 0)).unwrap();
        // One whole pass, then Stop.
        run_engine(&mut e, 25_000);
        a.tick();
        assert!(a.count_in.is_none());
        keys(&mut a, &[Key::Char(' ')]);
        run_engine(&mut e, 64);
        a.tick();
        let steps = &a.project.tracks[0].steps[0];
        assert_eq!(steps[0], Some(Step { offset: -8, ..Step::new(60, 100, 1) }));
        assert_eq!(steps[3], None, "the pass played nothing there");
        assert!(!a.playing);
    }

    #[test]
    fn notes_still_queued_when_a_track_goes_follow_their_track() {
        let mut p = four_steps();
        p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        let (mut e, live, mut a) = live_app(p);
        a.track = 1;
        a.tick();
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 6000);
        // Played on track 1, still queued when track 0 is deleted.
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 100);
        assert!(a.edit(Edit::RemoveTrack(0)));
        a.tick();
        run_engine(&mut e, 6000 - 100);
        // Once the engine has the removal too, the live track is track 0.
        live.push(Message::note(0, 62, 100)).unwrap();
        run_engine(&mut e, 100);
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 64);
        a.tick();
        let steps = &a.project.tracks[0].steps[0];
        assert_eq!((steps[1].map(|s| s.note), steps[2].map(|s| s.note)), (Some(60), Some(62)));
    }

    #[test]
    fn quitting_writes_the_notes_recorded_and_asks_about_them() {
        let (mut e, live, mut a) = live_app(four_steps());
        assert!(!a.dirty);
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 6000);
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 100);
        a.tick();
        keys(&mut a, &[Key::Char('q')]);
        assert_eq!(a.project.tracks[0].steps[0][1].map(|s| s.note), Some(60));
        assert_eq!(a.mode, Mode::Confirm(Confirm::Quit));
    }

    #[test]
    fn recording_again_while_a_take_is_written_waits_for_it() {
        let (mut e, live, mut a) = live_app(four_steps());
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 6000);
        // Held from step 1 through the stop, two steps on.
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 12_000);
        a.tick();
        keys(&mut a, &[Key::Char('C'), Key::Char('C')]);
        assert!(a.note_rec.as_ref().is_some_and(|r| r.closing && r.restart));
        run_engine(&mut e, 64);
        a.tick();
        assert_eq!(a.project.tracks[0].steps[0][1], Some(Step::new(60, 100, 2)));
        assert!(a.note_rec.as_ref().is_some_and(|r| !r.closing), "recording again");
        // The second take is its own undo step and holds only what follows.
        run_engine(&mut e, 64);
        live.push(Message::note(0, 60, 0)).unwrap();
        live.push(Message::note(0, 64, 100)).unwrap();
        run_engine(&mut e, 100);
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 64);
        a.tick();
        assert_eq!(a.project.tracks[0].steps[0][3].map(|s| s.note), Some(64));
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tracks[0].steps[0][3], None);
        assert_eq!(a.project.tracks[0].steps[0][1], Some(Step::new(60, 100, 2)));
    }

    #[test]
    fn a_take_follows_its_track_and_survives_losing_the_engine() {
        let mut p = four_steps();
        p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        let (mut e, live, mut a) = live_app(p);
        a.track = 1;
        a.tick();
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 6000);
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 100);
        a.tick();
        // A track inserted above it moves it down.
        assert!(a.edit(Edit::InsertTrack { index: 0, kind: InstrumentKind::Kick }));
        a.audio_failed("gone".into());
        assert_eq!(a.project.tracks[2].steps[0][1].map(|s| s.note), Some(60));
        assert!(a.status_text().unwrap().starts_with("Audio stopped"), "{:?}", a.status_text());
    }

    #[test]
    fn a_take_that_lost_a_track_change_is_not_written() {
        let mut p = four_steps();
        p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        let (mut e, live, mut a) = live_app(p);
        a.track = 1;
        a.tick();
        keys(&mut a, &[Key::Char('C')]);
        run_engine(&mut e, 6000);
        live.push(Message::note(0, 60, 100)).unwrap();
        run_engine(&mut e, 100);
        a.link.as_ref().unwrap().shared.layouts_lost.fetch_add(1, Ordering::Relaxed);
        a.finish_note_recording();
        assert_eq!(a.project.tracks[1].steps[0][1], None);
        assert!(a.status_text().unwrap().contains("not written"), "{:?}", a.status_text());
    }

    #[test]
    fn plugins_later_than_the_engine_makes_up_for_are_named_once() {
        let (tx, _rx) = spsc::channel(256);
        let shared = Arc::new(Shared::new());
        let mut a = App::new(Project::demo(), None, Some(EngineLink::new(tx, shared.clone())), 48_000, "t".into());
        a.tick();
        assert!(a.plugin_problems().is_empty());
        shared.latency_over.store(true, Ordering::Relaxed);
        a.tick();
        a.tick();
        let late =
            "The plugins on one path come later together than the 500 ms TINVO makes up for: that path is heard early";
        assert_eq!(a.plugin_problems(), [late]);
        assert_eq!(a.status_text(), Some(late));
        // In time again, then late again: named again.
        shared.latency_over.store(false, Ordering::Relaxed);
        a.tick();
        shared.latency_over.store(true, Ordering::Relaxed);
        a.tick();
        assert_eq!(a.plugin_problems().len(), 2);
    }

    #[test]
    fn a_lane_gets_no_whole_value_it_would_round() {
        assert!(lane_holds(true, 16_777_216.0));
        assert!(!lane_holds(true, 16_777_217.0));
        assert!(lane_holds(false, 0.51), "a continuous value rounds within what is heard");
    }

    #[test]
    fn a_plugin_parameter_moves_by_hundredths_of_its_range() {
        let p = |flags, min, max| ParamInfo {
            id: 1,
            flags,
            name: "P".into(),
            module: String::new(),
            min,
            max,
            default: 0.5,
        };
        let plain = p(0, -1.0, 1.0);
        assert!((plugin_nudge(&plain, 0.0, 1, false) - 0.02).abs() < 1e-12);
        assert!((plugin_nudge(&plain, 0.0, -1, true) + 0.2).abs() < 1e-12);
        assert!((plugin_nudge(&plain, 0.013, 1, false) - 0.04).abs() < 1e-12, "onto its steps");
        assert_eq!(plugin_nudge(&plain, 0.99, 1, true), 1.0);
        let stepped = p(crate::clap::ffi::CLAP_PARAM_IS_STEPPED, 0.0, 4.0);
        assert_eq!(plugin_nudge(&stepped, 1.0, 1, false), 2.0);
        assert_eq!(plugin_nudge(&stepped, 1.0, 1, true), 4.0);
        assert_eq!(plugin_nudge(&stepped, 1.0, -1, false), 0.0);
        let point = p(0, 0.3, 0.3);
        assert_eq!(plugin_nudge(&point, 0.3, 1, false), 0.3);
        assert_eq!(plugin_at(PluginPlace::Track(3)), PluginAt::Instrument);
        assert_eq!(plugin_at(PluginPlace::Slot(ChainId::Track(3), 2)), PluginAt::Slot(2));
        assert_eq!(plugin_at(PluginPlace::Slot(ChainId::Group(1), 2)), PluginAt::GroupSlot { group: 1, slot: 2 });
        assert_eq!(plugin_at(PluginPlace::Slot(ChainId::Master, 4)), PluginAt::MasterSlot(4));
    }

    #[test]
    fn the_buses_and_master_page() {
        let (tx, mut rx) = spsc::channel(256);
        let mut a =
            App::new(Project::demo(), None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "t".into());
        keys(&mut a, &[Key::Tab, Key::Down, Key::Down, Key::Char('f'), Key::Char('f')]);
        assert_eq!(a.page, Page::Mix);
        assert_eq!(a.param_spec(a.param).id, "delay_time");
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        let text: String = (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Buses & master") && text.contains("1/8D") && text.contains("Reverb decay"), "{text}");
        assert!(!text.contains("Volume"), "{text}");
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.project.mix[mix::mp::DELAY_TIME], 7.0);
        let mut got = None;
        while let Some(cmd) = rx.pop() {
            if let Command::Edit(e) = cmd {
                got = Some(e);
            }
        }
        assert_eq!(got, Some(Edit::SetMixParam { index: mix::mp::DELAY_TIME as u8, value: 7.0 }));
        // A shared setting is automated on a lane of the current track, and
        // only one lane in the project can hold it.
        let delay_time = Some(LaneTarget::Mix(mix::mp::DELAY_TIME as u8));
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.auto_view);
        assert_eq!(a.project.tracks[0].lanes.iter().filter(|l| l.target == delay_time).count(), 1);
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        let text: String = (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Delay time at step 1: knob value 1/4T"), "{text}");
        keys(&mut a, &[Key::Enter]);
        assert!(a.project.tracks[0].lanes.iter().any(|l| l.target == delay_time && l.points[0][0] == Some(7.0)));
        keys(&mut a, &[Key::Char('A'), Key::Char(']'), Key::Down, Key::Char('A'), Key::Tab, Key::Char('A')]);
        assert_eq!(a.track, 1);
        assert!(a.project.tracks[1].lanes.iter().all(|l| l.target != delay_time));
        assert!(a.status_text().is_some_and(|t| t.contains("automated on a lane of track 1")), "{:?}", a.status_text());
        keys(&mut a, &[Key::Up, Key::Char('u'), Key::Char('u'), Key::Char('u')]);
        assert_eq!(a.project.mix[mix::mp::DELAY_TIME], 6.0);
        assert!(a.project.tracks[0].lanes.iter().all(|l| l.target != delay_time));
        // The page works on a project without tracks too.
        let mut b = App::new(Project::new(), None, None, 48_000, "t".into());
        keys(&mut b, &[Key::Char('f'), Key::Char('f'), Key::Tab, Key::Right]);
        assert_eq!(b.page, Page::Mix);
        assert_eq!(b.project.mix[mix::mp::DELAY_TIME], 7.0);
        let mut s = Screen::new(120, 40);
        b.draw(&mut s);
        let text: String = (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Buses & master") && text.contains("1/4T"), "{text}");
    }

    fn screen_text(a: &App) -> String {
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn groups_are_made_cycled_named_muted_and_deleted_from_a_track() {
        let mut a = app();
        let names = |a: &App| a.project.groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
        a.track = 1;
        // With no group yet, sending the track to the next one makes one.
        keys(&mut a, &[Key::Char('i')]);
        assert_eq!((names(&a), a.project.tracks[1].group), (vec!["Group 1".to_string()], Some(0)));
        keys(&mut a, &[Key::Char('u')]);
        assert!(a.project.groups.is_empty() && a.project.tracks[1].group.is_none(), "one undo step");
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(a.project.tracks[1].group, Some(0));
        a.track = 2;
        keys(&mut a, &[Key::Char('d')]);
        assert_eq!(names(&a), ["Group 1", "Group 2"]);
        assert_eq!(a.project.tracks[2].group, Some(1));
        // On from the last group to the master, then to the first.
        keys(&mut a, &[Key::Char('i')]);
        assert_eq!(a.project.tracks[2].group, None);
        assert!(a.status_text().unwrap().contains("goes to the master"), "{:?}", a.status_text());
        keys(&mut a, &[Key::Char('i')]);
        assert_eq!(a.project.tracks[2].group, Some(0));
        // A name is the track's group's, and undone like a track's.
        keys(&mut a, &[Key::Char('E')]);
        keys(&mut a, &[Key::Backspace; 7]);
        type_text(&mut a, "Drums");
        keys(&mut a, &[Key::Enter]);
        assert_eq!(names(&a), ["Drums", "Group 2"]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(names(&a), ["Group 1", "Group 2"]);
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(names(&a), ["Drums", "Group 2"]);
        let row = |a: &App, t: usize| {
            let text = screen_text(a);
            text.lines().nth(2 + t).unwrap().to_string()
        };
        assert!(row(&a, 1).contains(" G1 "), "{}", row(&a, 1));
        assert!(!row(&a, 0).contains(" G1 "), "{}", row(&a, 0));
        // The group page follows the strip for a track in a group.
        a.page = Page::Instrument;
        keys(&mut a, &[Key::Char('f'), Key::Char('f')]);
        assert_eq!(a.page, Page::Group);
        assert!(screen_text(&a).contains(" Drums · group of 2 tracks · comp "), "{}", screen_text(&a));
        keys(&mut a, &[Key::Char('Q')]);
        assert!(a.project.groups[0].mute);
        // On a track in no group the page shows the track and moves on.
        a.track = 5;
        assert!(!screen_text(&a).contains("group of"));
        keys(&mut a, &[Key::Char('Q'), Key::Char('E'), Key::Char('F')]);
        assert_eq!(names(&a).len(), 2, "nothing to mute, rename or delete");
        assert!(a.status_text().unwrap().contains("not a group"), "{:?}", a.status_text());
        keys(&mut a, &[Key::Char('f')]);
        assert_eq!(a.page, Page::Mix);
        // Deleting a group sends its tracks to the master and drops the
        // lanes on it, all in one undo step that brings everything back.
        assert!(a.edit(Edit::SetLane {
            track: 0,
            lane: 0,
            target: Some(LaneTarget::Group { group: 0, index: 0 }),
            ramp: false
        }));
        assert!(a.edit(Edit::SetPoint { track: 0, lane: 0, pattern: 0, step: 3, value: Some(-12.0) }));
        let before = a.project.clone();
        a.track = 1;
        keys(&mut a, &[Key::Char('F')]);
        assert_eq!(names(&a), ["Group 2"]);
        assert!(a.project.tracks.iter().all(|t| t.group.is_none()));
        assert_eq!(a.project.tracks[0].lanes[0].target, None);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project, before);
        // A project holds at most 8 groups.
        for _ in 2..MAX_GROUPS {
            keys(&mut a, &[Key::Char('d')]);
        }
        assert_eq!(a.project.groups.len(), MAX_GROUPS);
        keys(&mut a, &[Key::Char('d')]);
        assert_eq!(a.project.groups.len(), MAX_GROUPS);
        assert!(a.status_text().unwrap().contains("at most 8 groups"), "{:?}", a.status_text());
    }

    #[test]
    fn add_rename_delete_tracks() {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Enter, Key::Char('m')]); // no tracks: ignored safely
        keys(&mut a, &[Key::Char('a'), Key::Char('1')]);
        assert_eq!(a.project.tracks.len(), 1);
        assert_eq!(a.project.tracks[0].kind, InstrumentKind::Synth);
        keys(&mut a, &[Key::Char('a'), Key::Char('9')]);
        assert_eq!((a.project.tracks.len(), a.track), (2, 1));
        assert_eq!(a.project.tracks[1].kind, InstrumentKind::Fm);
        assert_eq!(a.status_text(), Some("Added FM track"));
        assert!(ADD_TRACK_PROMPT.chars().count() <= 80 && ADD_TRACK_PROMPT.ends_with("9 FM 0 Audio"));
        assert!(ADD_TRACK_SHORT.chars().count() <= usize::from(MIN_W) && ADD_TRACK_SHORT.ends_with("9FM 0Audio"));
        // At the narrowest, every choice is on screen.
        a.mode = Mode::AddTrack;
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        assert!(s.row_text(MIN_H - 1).contains("8Plugin 9FM 0Audio"), "{}", s.row_text(MIN_H - 1));
        a.mode = Mode::Normal;
        keys(&mut a, &[Key::Char('D'), Key::Char('y')]);
        keys(&mut a, &[Key::Char('a'), Key::Char('0')]);
        assert_eq!((a.project.tracks.len(), a.track), (2, 1));
        assert_eq!(a.project.tracks[1].kind, InstrumentKind::Audio);
        let status = a.status_text().unwrap();
        assert!(status.starts_with("Added Audio track: ' opens the clip view"), "{status}");
        keys(&mut a, &[Key::Char('D'), Key::Char('y')]);
        keys(&mut a, &[Key::Char('a'), Key::Char('x')]); // invalid choice
        assert_eq!((a.project.tracks.len(), a.track), (1, 0));
        keys(&mut a, &[Key::Char('r'), Key::Backspace, Key::Backspace, Key::Backspace, Key::Backspace, Key::Backspace]);
        keys(&mut a, &[Key::Char('L'), Key::Char('e'), Key::Char('a'), Key::Char('d'), Key::Enter]);
        assert_eq!(a.project.tracks[0].name, "Lead");
        keys(&mut a, &[Key::Char('D'), Key::Char('n')]);
        assert_eq!(a.project.tracks.len(), 1);
        keys(&mut a, &[Key::Char('D'), Key::Char('y')]);
        assert!(a.project.tracks.is_empty());
        assert!(a.brushes.is_empty());
    }

    #[test]
    fn undo_and_redo_restore_every_kind_of_change() {
        let original = Project::demo();
        let mut a = app();
        a.track = 0;
        let script = [
            Key::Enter,
            Key::Right,
            Key::Enter,
            Key::Char('/'),
            Key::Char('-'),
            Key::Char('m'),
            Key::Char('s'),
            Key::Char('T'),
            Key::Char('G'),
            Key::Char('l'),
            Key::Char('a'),
            Key::Char('2'),
            Key::Tab,
            Key::Right,
            Key::Char('0'),
            Key::Up,
            Key::Char('D'),
            Key::Char('y'),
        ];
        let mut states = vec![a.project.clone()];
        for k in script {
            a.handle_key(k);
            if states.last() != Some(&a.project) {
                // Break coalescing so every change is its own undo step.
                if let Some(c) = a.undo.back_mut() {
                    c.at -= COALESCE_WINDOW;
                }
                states.push(a.project.clone());
            }
        }
        assert_eq!(a.undo.len(), states.len() - 1);
        for want in states.iter().rev().skip(1) {
            keys(&mut a, &[Key::Char('u')]);
            assert_eq!(&a.project, want);
        }
        assert_eq!(a.project, original);
        assert_eq!(a.brushes.len(), a.project.tracks.len());
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.status_text(), Some("Nothing to undo"));
        for want in states.iter().skip(1) {
            keys(&mut a, &[Key::Ctrl('y')]);
            assert_eq!(&a.project, want);
        }
        assert_eq!(a.brushes.len(), a.project.tracks.len());
    }

    #[test]
    fn deleted_track_comes_back_with_name_and_steps() {
        let mut a = app();
        a.track = 1;
        keys(&mut a, &[Key::Char('r'), Key::Char('!'), Key::Enter]);
        let renamed = a.project.clone();
        assert!(renamed.tracks[1].name.ends_with('!'));
        keys(&mut a, &[Key::Char('D'), Key::Char('y')]);
        assert_ne!(a.project, renamed);
        keys(&mut a, &[Key::Ctrl('z')]);
        assert_eq!(a.project, renamed);
        keys(&mut a, &[Key::Ctrl('z')]);
        assert_eq!(a.project, Project::demo());
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(a.project, renamed);
    }

    #[test]
    fn nudges_coalesce_and_new_edits_clear_redo() {
        let mut a = app();
        a.track = 0;
        let tempo = a.project.tempo;
        keys(&mut a, &[Key::Char('T'), Key::Char('T'), Key::Char('T')]);
        assert_eq!(a.project.tempo, tempo + 3.0);
        assert_eq!(a.undo.len(), 1);
        // A different value starts a new step.
        keys(&mut a, &[Key::Char('G')]);
        assert_eq!(a.undo.len(), 2);
        keys(&mut a, &[Key::Char('u'), Key::Char('u')]);
        assert_eq!(a.project.tempo, tempo);
        assert_eq!(a.redo.len(), 2);
        // An undone change is sealed: the next nudge does not merge into it.
        keys(&mut a, &[Key::Char('t')]);
        assert!(a.redo.is_empty());
        assert_eq!(a.undo.len(), 1);
        // Toggles never coalesce.
        keys(&mut a, &[Key::Char('m'), Key::Char('m')]);
        assert_eq!(a.undo.len(), 3);
        // A change that changes nothing is not recorded.
        a.project.tempo = crate::engine::MAX_TEMPO;
        keys(&mut a, &[Key::Char('T')]);
        assert_eq!(a.undo.len(), 3);
    }

    #[test]
    fn history_is_bounded() {
        let mut a = app();
        a.track = 0;
        for i in 0..HISTORY_LIMIT + 10 {
            let mute = i % 2 == 0;
            a.edit(Edit::SetMute { track: 0, mute });
        }
        assert_eq!(a.undo.len(), HISTORY_LIMIT);
    }

    #[test]
    fn chance_and_ratchet_keys() {
        let mut a = app();
        a.track = 0;
        a.step = 0;
        let ratchets: Vec<u8> = (0..9)
            .map(|_| {
                a.handle_key(Key::Char('/'));
                a.project.tracks[0].steps[0][0].unwrap().ratchet
            })
            .collect();
        assert_eq!(ratchets, [2, 3, 4, 5, 6, 7, 8, 1, 2]);
        for _ in 0..12 {
            a.handle_key(Key::Char('-'));
        }
        assert_eq!(a.project.tracks[0].steps[0][0].unwrap().chance, 1);
        for _ in 0..12 {
            a.handle_key(Key::Char('='));
        }
        assert_eq!(a.project.tracks[0].steps[0][0].unwrap().chance, 100);
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!(s.row_text(2).contains("█2"), "{}", s.row_text(2));
    }

    #[test]
    fn piano_roll_builds_chords() {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('2'), Key::Char('v')]);
        assert!(!a.roll_active(), "drum tracks have no piano roll");
        assert!(a.status_text().unwrap().contains("melodic"));
        keys(&mut a, &[Key::Char('a'), Key::Char('1'), Key::Char('v')]);
        assert!(a.roll_active());
        a.roll_note = 48;
        // C3, then E3 and G3 on the same step.
        keys(
            &mut a,
            &[Key::Enter, Key::Up, Key::Up, Key::Up, Key::Up, Key::Enter, Key::Up, Key::Up, Key::Up, Key::Enter],
        );
        let st = a.project.tracks[1].steps[0][0].unwrap();
        assert_eq!(st.notes().collect::<Vec<_>>(), [48, 52, 55]);
        // A fourth note fits, a fifth does not.
        keys(&mut a, &[Key::PageUp, Key::Enter, Key::Down, Key::Enter]);
        assert_eq!(a.project.tracks[1].steps[0][0].unwrap().note_count(), 4);
        assert!(a.status_text().unwrap().contains("at most"));
        // Removing notes one by one finally clears the step.
        assert_eq!(a.project.tracks[1].steps[0][0].unwrap().top(), 67);
        for n in [67, 55, 52, 48] {
            a.roll_note = n;
            keys(&mut a, &[Key::Enter]);
        }
        assert_eq!(a.project.tracks[1].steps[0][0], None);
        // Each toggle was its own undo step.
        for _ in 0..4 {
            a.handle_key(Key::Char('u'));
        }
        assert_eq!(a.project.tracks[1].steps[0][0].unwrap().note_count(), 4);
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!(s.row_text(1).contains("Piano roll"));
        // The view is centred on the cursor pitch (C3), where a note sits.
        let c3 = (2..20).find(|&y| s.row_text(y).contains("  C3")).expect("C3 row");
        assert!(s.row_text(c3).contains("■■"), "{}", s.row_text(c3));
        keys(&mut a, &[Key::Char('v')]);
        assert!(!a.roll_active());
    }

    #[test]
    fn chord_offset_and_transpose_keys() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.track = bass;
        a.step = 0;
        let root = a.project.tracks[bass].steps[0][0].unwrap().note;
        keys(&mut a, &[Key::Char('c')]);
        assert_eq!(a.project.tracks[bass].steps[0][0].unwrap().chord, [4, 7, 0]);
        keys(&mut a, &[Key::Char('c'), Key::Char('.')]);
        let st = a.project.tracks[bass].steps[0][0].unwrap();
        assert_eq!((st.note, st.chord), (root + 1, [3, 7, 0]));
        keys(&mut a, &[Key::Char(')'), Key::Char(')'), Key::Char('(')]);
        assert_eq!(a.project.tracks[bass].steps[0][0].unwrap().offset, 1);
        for _ in 0..20 {
            a.handle_key(Key::Char('('));
        }
        assert_eq!(a.project.tracks[bass].steps[0][0].unwrap().offset, -MAX_OFFSET);
        assert!(a.status_text().is_none_or(|t| !t.starts_with("Cannot")));
        // Drums have no chords.
        a.track = 0;
        keys(&mut a, &[Key::Char('c')]);
        assert_eq!(a.project.tracks[0].steps[0][0].unwrap().chord, [0; MAX_CHORD - 1]);
        assert_eq!(
            step_summary(&Step { chord: [3, 7, 0], offset: -2, ..Step::new(57, 90, 1) }, false),
            "A3min v90 len1 -2t"
        );
    }

    #[test]
    fn the_inserts_page_builds_and_rearranges_a_chain() {
        use EffectKind::*;
        let (tx, mut rx) = spsc::channel(256);
        let mut a =
            App::new(Project::demo(), None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "t".into());
        let mut sent = move || std::iter::from_fn(|| rx.pop()).collect::<Vec<Command>>();
        keys(&mut a, &[Key::Tab, Key::Char('f'), Key::Char('f'), Key::Char('f')]);
        assert_eq!(a.page, Page::Inserts);
        assert_eq!(a.page_params().len(), MAX_SLOTS, "eight empty slots");
        sent();
        // An empty slot has nothing to set.
        keys(&mut a, &[Key::Right]);
        assert!(a.status_text().unwrap().contains("Slot 1 is empty"), "{:?}", a.status_text());
        assert!(sent().is_empty());
        // The effect keys go through the kinds; each reaches the engine built.
        keys(&mut a, &[Key::Char('.'), Key::Char('.')]);
        assert_eq!(a.project.tracks[0].chain[0].as_ref().map(|d| d.kind), Some(Compressor));
        let built: Vec<_> = sent()
            .into_iter()
            .filter_map(|c| match c {
                Command::SetSlot { chain: ChainId::Track(0), slot: 0, insert } => Some(insert.map(|i| i.kind())),
                _ => None,
            })
            .collect();
        assert_eq!(built, [Some(Eq), Some(Compressor)]);
        // Its settings follow its bypass on the page.
        assert_eq!(a.page_params().len(), MAX_SLOTS - 1 + Compressor.params().len());
        keys(&mut a, &[Key::Down, Key::Down, Key::Right]);
        let ratio = a.project.tracks[0].chain[0].as_ref().unwrap().params[2];
        assert!(ratio > Compressor.params()[2].default);
        let edits: Vec<_> =
            sent().into_iter().filter_map(|c| if let Command::Edit(e) = c { Some(e) } else { None }).collect();
        assert_eq!(edits, [Edit::SetSlotParam { chain: ChainId::Track(0), slot: 0, index: 2, value: ratio }]);
        // Moved a slot later, the cursor goes with it.
        keys(&mut a, &[Key::Char('>')]);
        assert!(a.project.tracks[0].chain[0].is_none() && a.project.tracks[0].chain[1].is_some());
        assert_eq!(slot_of_param(a.param, 0), Some((ChainId::Track(0), 1, 2)));
        // An empty slot has nothing to move, so its neighbour stays put.
        sent();
        keys(&mut a, &[Key::Up, Key::Up, Key::Up]);
        assert_eq!(slot_of_param(a.param, 0), Some((ChainId::Track(0), 0, 0)));
        keys(&mut a, &[Key::Char('>')]);
        assert!(a.status_text().unwrap().contains("nothing to move"), "{:?}", a.status_text());
        assert!(a.project.tracks[0].chain[0].is_none() && a.project.tracks[0].chain[1].is_some());
        assert!(sent().is_empty());
        keys(&mut a, &[Key::Down, Key::Down, Key::Down]);
        keys(&mut a, &[Key::Up, Key::Up, Key::Right]);
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        let text: String = (0..40).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        for part in [
            "inserts, after the strip · 1 effect",
            "1 -",
            "empty",
            "2 Compressor",
            "bypassed",
            Compressor.params()[2].label,
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        // Emptied, and undone: back with its settings.
        keys(&mut a, &[Key::Char('-')]);
        assert!(a.project.tracks[0].chain[1].is_none());
        sent();
        keys(&mut a, &[Key::Char('u')]);
        let back = a.project.tracks[0].chain[1].as_ref().unwrap();
        assert_eq!((back.kind, back.params[0], back.params[2]), (Compressor, 1.0, ratio));
        let undone = sent();
        assert!(
            matches!(&undone[0], Command::SetSlot { slot: 1, insert: Some(i), .. } if i.kind() == Compressor),
            "{undone:?}"
        );
        // The track's chain, then (with no group) the master's.
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(a.insert_chain(), ChainId::Master);
        // Back from none, the last kind.
        keys(&mut a, &[Key::Char(','), Key::Char(';')]);
        assert_eq!(a.project.master_chain[0].as_ref().map(|d| d.kind), EffectKind::ALL.last().copied());
        assert_eq!(a.insert_chain(), ChainId::Track(0));
        // In a group, its chain comes between.
        a.edit(Edit::InsertGroup(0));
        a.edit(Edit::SetTrackGroup { track: 0, group: Some(0) });
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(a.insert_chain(), ChainId::Group(0));
        keys(&mut a, &[Key::Char('.')]);
        assert!(a.project.groups[0].chain[0].is_some());
        // A slot's setting can be automated; its lane locks the effect in.
        keys(&mut a, &[Key::Char(';'), Key::Char(';'), Key::Down, Key::Down, Key::Down, Key::Char('A')]);
        let lane = LaneTarget::Slot { slot: 1, kind: Compressor, index: 2 };
        assert!(a.project.tracks[0].lanes.iter().any(|l| l.target == Some(lane)));
        a.focus = Focus::Params;
        keys(&mut a, &[Key::Char('-')]);
        assert!(a.status_text().unwrap().contains("Cannot"), "{:?}", a.status_text());
        assert!(a.project.tracks[0].chain[1].is_some());
        // Elsewhere, the effect keys only say where effects are.
        keys(&mut a, &[Key::Char('f'), Key::Char('.')]);
        assert_eq!(a.page, Page::Instrument);
        assert!(a.status_text().unwrap().contains("inserts page"), "{:?}", a.status_text());
    }

    #[test]
    fn effect_changes_never_overflow_the_retirement_queue() {
        let (tx, rx) = spsc::channel::<Command>(COMMAND_QUEUE);
        let (retire_tx, retire_rx) = spsc::channel::<Retired>(RETIRE_QUEUE);
        let shared = Arc::new(Shared::new());
        let mut p = Project::new();
        for _ in 0..4 {
            p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        }
        for slot in 0..MAX_SLOTS as u8 {
            p.apply(Edit::SetSlot { chain: ChainId::Master, slot, kind: Some(EffectKind::Delay) }).unwrap();
        }
        let mut e = Engine::with_edits(48_000.0, &p.to_edits(), shared.clone(), Some(rx));
        e.attach_retirement(retire_tx);
        let mut link = EngineLink::new(tx, shared).with_retirement(retire_rx, p.insert_count());
        let mut out = vec![0.0f32; 128];
        for round in 0..10 {
            for k in 0..300u32 {
                let chain = ChainId::Track((k % 4) as u8);
                let kind = EffectKind::ALL[k as usize % EffectKind::ALL.len()];
                link.send(engine_command(Edit::SetSlot { chain, slot: (k / 4 % 8) as u8, kind: Some(kind) }, 48_000));
            }
            assert!(link.in_flight <= RETIRE_QUEUE, "round {round}: {}", link.in_flight);
            e.process(&mut out);
            link.flush();
        }
        while !link.backlog.is_empty() {
            link.flush();
            e.process(&mut out);
        }
        // Ten fades' worth of callbacks let the replaced ones go.
        for _ in 0..100 {
            e.process(&mut out);
            link.flush();
        }
        assert_eq!(link.in_flight, 4 * MAX_SLOTS + MAX_SLOTS, "what the chains hold");
        for _ in 0..4 {
            link.send(Command::Edit(Edit::RemoveTrack(0)));
        }
        for slot in 0..MAX_SLOTS as u8 {
            link.send(engine_command(Edit::SetSlot { chain: ChainId::Master, slot, kind: None }, 48_000));
        }
        for _ in 0..100 {
            e.process(&mut out);
            link.flush();
        }
        assert_eq!(link.in_flight, 0);
    }

    #[test]
    fn sample_changes_never_overflow_the_retirement_queue() {
        let tone: Vec<f32> = (0..480).map(|i| (i as f32 * 0.05).sin()).collect();
        let s = Arc::new(SampleMap::single(Arc::new(Sample::from_mono(&tone, 48_000).unwrap())));
        let (tx, rx) = spsc::channel::<Command>(COMMAND_QUEUE);
        let (retire_tx, retire_rx) = spsc::channel::<Retired>(RETIRE_QUEUE);
        let shared = Arc::new(Shared::new());
        let tracks = [Edit::AddTrack(InstrumentKind::Sampler); MAX_TRACKS];
        let mut e = Engine::with_edits(48_000.0, &tracks, shared.clone(), Some(rx));
        e.attach_retirement(retire_tx);
        // Every track starts with a sample, as after opening a project.
        for t in 0..MAX_TRACKS {
            e.set_samples(t, Some(s.clone()));
        }
        let mut link = EngineLink::new(tx, shared).with_retirement(retire_rx, MAX_TRACKS);
        // The samples held so far count as in flight.
        assert_eq!(link.in_flight, Arc::strong_count(&s) - 1);
        let mut out = vec![0.0f32; 128];
        // Far more sample changes than the queue holds, between two callbacks.
        for round in 0..10 {
            for _ in 0..300 {
                link.send(Command::SetSamples { track: 0, map: Some(s.clone()) });
            }
            assert!(link.in_flight <= RETIRE_QUEUE, "round {round}: {}", link.in_flight);
            e.process(&mut out);
        }
        while !link.backlog.is_empty() {
            link.flush();
            e.process(&mut out);
        }
        e.process(&mut out);
        link.flush();
        // Ours plus the ones the tracks hold: nothing was leaked, and the
        // count matches what is really outside the UI.
        assert_eq!(Arc::strong_count(&s), 1 + MAX_TRACKS);
        assert_eq!(link.in_flight, MAX_TRACKS);
        // Removing every track returns all of them once they have faded out:
        // callbacks take the removals eight at a time, and eight more of 64
        // frames play the last ones' 10 ms fade.
        for _ in 0..MAX_TRACKS {
            link.send(Command::Edit(Edit::RemoveTrack(0)));
        }
        for _ in 0..MAX_TRACKS.div_ceil(8) + 8 {
            e.process(&mut out);
            link.flush();
        }
        assert_eq!((Arc::strong_count(&s), link.in_flight), (1, 0));
    }

    #[test]
    fn loading_a_changed_file_again_changes_it_for_every_track_using_it() {
        let dir = std::env::temp_dir().join(format!("tinvo-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let tone: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.06).sin() * 0.8).collect();
        wav::write_file(&path, &tone, 1, 48_000, SampleFormat::Float32).unwrap();
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(Project::new(), None, Some(link), 48_000, "test".into());
        let mut load = |a: &mut App, track: usize| {
            a.track = track;
            a.mode = Mode::Prompt(PromptKind::LoadSample, path.display().to_string());
            keys(a, &[Key::Enter]);
            let mut v = Vec::new();
            while let Some(cmd) = rx.pop() {
                if let Command::SetSamples { track, map: Some(m) } = cmd {
                    v.push((track, m.zones()[0].sample.audio()[10]));
                }
            }
            v
        };
        keys(&mut a, &[Key::Char('a'), Key::Char('7'), Key::Char('a'), Key::Char('7')]);
        assert_eq!(load(&mut a, 0).len(), 1);
        let quieter: Vec<f32> = tone.iter().map(|x| x * 0.5).collect();
        wav::write_file(&path, &quieter, 1, 48_000, SampleFormat::Float32).unwrap();
        // Track 1 loads the file as it is now; track 0, which uses the same
        // file, plays it too, as the export does.
        let sent = load(&mut a, 1);
        assert_eq!(sent.iter().map(|&(t, _)| t).collect::<Vec<_>>(), [1, 0]);
        assert!(sent.iter().all(|&(_, x)| x == quieter[10]), "{sent:?}");
        let samples = a.track_samples();
        let sample = |t: usize| &samples[t].as_ref().unwrap().zones()[0].sample;
        assert!(Arc::ptr_eq(sample(0), sample(1)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_history_keeps_its_samples_within_a_budget_and_reads_the_rest_again() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<String> = ["a", "b", "c"]
            .iter()
            .map(|n| {
                let p = dir.join(format!("{n}.wav"));
                wav::write_file(&p, &[0.5; 100], 1, 48_000, SampleFormat::Float32).unwrap();
                p.display().to_string()
            })
            .collect();
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let t = p.tracks.len() - 1;
        let (tx, mut rx) = spsc::channel(256);
        let mut a = App::new(p, None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "test".into());
        a.track = t;
        for path in &paths {
            a.mode = Mode::Prompt(PromptKind::LoadSample, path.clone());
            keys(&mut a, &[Key::Enter]);
        }
        assert_eq!(a.bank.len(), 3, "the history keeps what fits");
        // Room for one sample no track plays: the nearest step's.
        a.prune_bank_within(150);
        assert!(!a.bank.contains_key(&paths[0]) && a.bank.contains_key(&paths[1]) && a.bank.contains_key(&paths[2]));
        a.undo();
        a.undo();
        assert_eq!(a.project.tracks[t].sample.as_deref(), Some(paths[0].as_str()));
        assert!(a.bank.contains_key(&paths[0]), "read again from disk");
        let mut last = None;
        while let Some(cmd) = rx.pop() {
            if let Command::SetSamples { track, map } = cmd {
                last = Some((usize::from(track), map.is_some()));
            }
        }
        assert_eq!(last, Some((t, true)), "and sent");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_history_keeps_plugin_states_within_a_budget() {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        a.state_budget = 350;
        let place = PluginPlace::Track(0);
        let step = |a: &App, n: u8| {
            let mut meta = a.meta();
            meta.states = vec![(place, Arc::from(vec![n; 100]))];
            Change {
                undo: Vec::new(),
                redo: Vec::new(),
                meta_before: meta.clone(),
                meta_after: meta,
                what: "test",
                key: None,
                at: Instant::now(),
                param: None,
            }
        };
        for n in 0..10 {
            let c = step(&a, n);
            a.push_change(c);
        }
        assert_eq!(a.undo.len(), 3, "the newest three, 100 bytes each");
        assert_eq!(a.undo.back().unwrap().meta_after.states[0].1[0], 9);
        // Moving through the history keeps to it too: the oldest undo step
        // goes first, then the farthest redo step.
        a.undo();
        a.undo();
        assert_eq!((a.undo.len(), a.redo.len()), (1, 2));
        a.state_budget = 150;
        a.undo();
        assert_eq!((a.undo.len(), a.redo.len()), (0, 1), "one step's 100 bytes");
        assert_eq!(a.redo[0].meta_after.states[0].1[0], 7, "the nearest redo step stays");
    }

    #[test]
    fn the_history_counts_the_wavetables_it_keeps() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-history-tables-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<String> = ["a", "b"]
            .iter()
            .map(|n| {
                let p = dir.join(format!("{n}.wav"));
                let cycle: Vec<f32> = (0..100).map(|i| (i as f32 * 0.0628).sin()).collect();
                wav::write_file(&p, &cycle, 1, 48_000, SampleFormat::Float32).unwrap();
                p.display().to_string()
            })
            .collect();
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Synth)).unwrap();
        let t = p.tracks.len() - 1;
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.track = t;
        for path in &paths {
            a.mode = Mode::Prompt(PromptKind::LoadSample, path.clone());
            keys(&mut a, &[Key::Enter]);
        }
        let first = Arc::clone(&a.bank[&paths[0]]);
        assert!(first.cost() > first.frames(), "its table was built and counts");
        // Room for the first file's frames, not for its table as well.
        a.prune_bank_within(first.frames() + 1);
        assert!(!a.bank.contains_key(&paths[0]) && a.bank.contains_key(&paths[1]));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sample_slices_into_zones_in_one_undo_step() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-slice-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Four hits a quarter of a second apart.
        let mut audio = vec![0.0f32; 48_000];
        for k in 0..4 {
            let start = 2_000 + k * 12_000;
            for (i, x) in audio[start..start + 4_000].iter_mut().enumerate() {
                *x = (i as f32 * 0.3).sin() * (-(i as f32) / 600.0).exp();
            }
        }
        let path = dir.join("break.wav");
        wav::write_file(&path, &audio, 1, 48_000, SampleFormat::Float32).unwrap();
        let key = path.display().to_string();
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let t = p.tracks.len() - 1;
        let (tx, mut rx) = spsc::channel(256);
        let mut a = App::new(p, None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "test".into());
        a.track = t;
        a.mode = Mode::Prompt(PromptKind::LoadSample, key.clone());
        keys(&mut a, &[Key::Enter]);
        let specs = InstrumentKind::Sampler.params();
        let (start, end) =
            (specs.iter().position(|s| s.id == "start").unwrap(), specs.iter().position(|s| s.id == "end").unwrap());
        // The track plays from a fifth in: the first hit is cut off.
        assert!(a.edit(Edit::SetParam { track: t as u8, index: start as u8, value: 0.2 }));
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char('%')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Slice, "t 50".into()));
        // Not while a lane moves the start point: it would trim every slice.
        let lane_of = |index: usize| LaneTarget::Track(2 + index as u8);
        a.project.tracks[t].lanes[0] = crate::project::LaneData::new(Some(lane_of(start)), false);
        a.project.tracks[t].lanes[0].points[0][0] = Some(0.5);
        keys(&mut a, &[Key::Enter]);
        assert_eq!(
            a.status_text(),
            Some("Cannot slice: the Start lane would trim every slice; clear its points first")
        );
        assert_eq!(a.project.tracks[t].zones.len(), 0);
        a.project.tracks[t].lanes[0] = crate::project::LaneData::new(None, false);
        a.mode = Mode::Prompt(PromptKind::Slice, "t 50".into());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Sliced break.wav at 3 transients: keys C2 to D#2"));
        let tr = &a.project.tracks[t];
        let got: Vec<_> = tr.zones.iter().map(|z| (z.place.keys.0, z.place.root, z.place.start, z.place.end)).collect();
        let want = [(36, 9_600, 14_000), (37, 14_000, 26_000), (38, 26_000, 38_000), (39, 38_000, 48_000)];
        assert_eq!(got.len(), 4, "{got:?}");
        for ((k, root, s, e), (wk, ws, we)) in got.iter().zip(want) {
            assert_eq!((*k, *root), (wk, Some(wk)));
            assert!(s.abs_diff(ws) <= 48 && e.unwrap().abs_diff(we) <= 48, "{got:?}");
        }
        assert!(tr.zones.iter().all(|z| z.path == key));
        assert_eq!((tr.sample.as_deref(), tr.params[start], tr.params[end]), (None, 0.0, 1.0));
        let mut sent = Vec::new();
        while let Some(cmd) = rx.pop() {
            if let Command::SetSamples { track, map } = cmd {
                sent.push((usize::from(track), map.map(|m| m.zones().len())));
            }
        }
        assert_eq!(sent, [(t, Some(4))]);
        // One step takes it back, start point and all.
        a.undo();
        let tr = &a.project.tracks[t];
        assert_eq!((tr.sample.as_deref(), tr.zones.len(), tr.params[start]), (Some(key.as_str()), 0, 0.2));
        a.redo();
        assert_eq!(a.project.tracks[t].zones.len(), 4);
        // Slices of one file are cut again from the whole of it.
        a.mode = Mode::Prompt(PromptKind::Slice, "8".into());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Sliced break.wav into 8 equal parts on keys C2 to G2"));
        let starts: Vec<u32> = a.project.tracks[t].zones.iter().map(|z| z.place.start).collect();
        assert_eq!(starts, (0..8).map(|k| k * 6_000).collect::<Vec<_>>());
        assert_eq!(a.slice_text, "8");
        // The same cut again is no step of its own.
        let steps = a.undo.len();
        while rx.pop().is_some() {}
        a.mode = Mode::Prompt(PromptKind::Slice, "8".into());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("break.wav is already cut so: 8 slices"));
        assert_eq!(a.undo.len(), steps);
        assert!(std::iter::from_fn(|| rx.pop()).all(|c| !matches!(c, Command::SetSamples { .. })), "nothing sent");
        // What it cannot do changes nothing.
        let zones = a.project.tracks[t].zones.clone();
        a.mode = Mode::Prompt(PromptKind::Slice, "x".into());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot slice: a number of equal parts"), "{:?}", a.status_text());
        a.mode = Mode::Prompt(PromptKind::Slice, "64".into());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.project.tracks[t].zones.len(), 64);
        a.undo();
        assert_eq!(a.project.tracks[t].zones, zones);
        // Back past both slicings, the start point and the load.
        for _ in 0..4 {
            a.undo();
        }
        assert_eq!((a.project.tracks[t].sample.as_deref(), a.project.tracks[t].zones.len()), (None, 0));
        a.mode = Mode::Prompt(PromptKind::Slice, "t".into());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot slice: no sample"), "{:?}", a.status_text());
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Synth)));
        a.track = a.track_count() - 1;
        keys(&mut a, &[Key::Char('%')]);
        assert_eq!(a.mode, Mode::Normal);
        assert!(a.status_text().unwrap().starts_with("Slicing cuts a sampler track's sample"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_sfz_instrument_imports_as_zones_in_one_undo_step() {
        use crate::instrument::zone::Mode as ZoneMode;
        let dir = std::env::temp_dir().join(format!("tinvo-app-sfz-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("samples")).unwrap();
        let (lo, hi, old) =
            (dir.join("samples").join("lo.wav"), dir.join("samples").join("hi.wav"), dir.join("old.wav"));
        std::fs::write(&lo, wav::tests::with_smpl(480, 50, None)).unwrap();
        wav::write_file(&hi, &[0.5; 960], 1, 48_000, SampleFormat::Float32).unwrap();
        wav::write_file(&old, &[0.5; 100], 1, 48_000, SampleFormat::Float32).unwrap();
        let far = dir.join("samples").join("far.wav");
        wav::write_file(&far, &[0.5; 100], 1, 48_000, SampleFormat::Float32).unwrap();
        let sfz = dir.join("piano.sfz");
        std::fs::write(
            &sfz,
            "<control> default_path=samples\\\n<global> ampeg_attack=0.01 ampeg_release=0.5\n\
             <region> sample=gone.wav key=100 ampeg_release=2\n\
             <region> sample=lo.wav lokey=0 hikey=59 pitch_keycenter=sample loop_mode=loop_sustain\n\
             <region> sample=hi.wav lokey=60 hikey=127 cutoff=100\n<region> sample=hi.wav key=60 trigger=release\n\
             <region> sample=far.wav key=61 offset=5000\n",
        )
        .unwrap();
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let t = p.tracks.len() - 1;
        p.tracks[t].sample = Some(old.display().to_string());
        // Another track plays a file the instrument shares, not loaded yet.
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let other = p.tracks.len() - 1;
        p.tracks[other].sample = Some(hi.display().to_string());
        let (mut bank, errors) = p.load_samples();
        assert!(errors.is_empty(), "{errors:?}");
        bank.remove(&hi.display().to_string());
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(p, None, Some(link), 48_000, "test".into()).with_bank(bank);
        a.track = t;
        let specs = InstrumentKind::Sampler.params();
        let id = |name: &str| specs.iter().position(|s| s.id == name).unwrap();
        let (release, start, end) = (id("release"), id("start"), id("end"));
        // Trimmed so that nothing would play: the instrument's regions say
        // where they play instead.
        assert!(a.edit(Edit::SetParam { track: t as u8, index: start as u8, value: 0.6 }));
        assert!(a.edit(Edit::SetParam { track: t as u8, index: end as u8, value: 0.5 }));
        // Not while a lane moves the start point.
        a.project.tracks[t].lanes[0] = crate::project::LaneData::new(Some(LaneTarget::Track(2 + start as u8)), false);
        a.project.tracks[t].lanes[0].points[0][0] = Some(0.5);
        a.mode = Mode::Prompt(PromptKind::LoadSample, sfz.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(
            a.status_text(),
            Some("Cannot import piano.sfz: the Start lane would trim every zone; clear its points first")
        );
        a.project.tracks[t].lanes[0] = crate::project::LaneData::new(None, false);
        let before = (a.project.tracks[t].clone(), a.project.tracks[t].params[release]);
        while rx.pop().is_some() {}
        a.mode = Mode::Prompt(PromptKind::LoadSample, sfz.display().to_string());
        keys(&mut a, &[Key::Enter]);
        let said = a.status_text().unwrap().to_string();
        for want in [
            "Imported piano.sfz: 3 zones from 2 files",
            "1 file not loaded: ",
            "gone.wav",
            "1 region skipped: starts past its file's end",
            "not used: cutoff",
            "tinvo sfz ",
        ] {
            assert!(said.contains(want), "{want} in {said}");
        }
        assert_eq!(said.matches("gone.wav").count(), 1, "named once: {said}");
        assert!(!a.bank.contains_key(&far.display().to_string()), "a file none of whose regions play is not kept");
        let tr = &a.project.tracks[t];
        assert_eq!(tr.sample, None, "the instrument takes the sample's place");
        let z: Vec<_> = tr.zones.iter().map(|z| (z.path.clone(), z.place.keys, z.place.root, z.place.mode)).collect();
        let (lo_key, hi_key) = (lo.display().to_string(), hi.display().to_string());
        assert_eq!(
            z[0],
            (lo_key, (0, 59), Some(50), ZoneMode::Sustain(Some((0, 480)))),
            "the root key from the file, the whole file looped"
        );
        assert_eq!(z[1], (hi_key, (60, 127), Some(60), ZoneMode::NoLoop), "a file with no loop of its own plays once");
        assert_eq!(tr.params[release], 0.5, "the envelope of the first zone that plays");
        assert_eq!((tr.params[start], tr.params[end]), (0.0, 1.0), "untrimmed");
        let mut sent = Vec::new();
        while let Some(cmd) = rx.pop() {
            if let Command::SetSamples { track, map } = cmd {
                sent.push((usize::from(track), map.map(|m| m.zones().len())));
            }
        }
        assert_eq!(sent, [(t, Some(3)), (other, Some(1))], "the other track plays the file now loaded too");
        // One step takes it all back, and brings it again.
        a.undo();
        assert_eq!((a.project.tracks[t].clone(), a.project.tracks[t].params[release]), before);
        a.redo();
        assert_eq!((a.project.tracks[t].zones.len(), a.project.tracks[t].sample.clone()), (3, None));
        // A file loaded now plays with the zones, and says so.
        a.mode = Mode::Prompt(PromptKind::LoadSample, old.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(
            a.status_text(),
            Some("Loaded old.wav: 0.00 s at 48000 Hz · played over the whole keyboard, with the track's 3 zones")
        );
        // A file the history let go of and that is gone since: the undo
        // says it, rather than leave the track silent unsaid.
        let old_key = old.display().to_string();
        a.bank.remove(&old_key);
        std::fs::remove_file(&old).unwrap();
        a.undo();
        assert_eq!(a.project.tracks[t].sample, None);
        a.undo();
        assert_eq!(a.project.tracks[t].sample.as_deref(), Some(old_key.as_str()));
        let said = a.status_text().unwrap();
        assert!(said.starts_with(&format!("Undid import SFZ, but {old_key} did not load: ")), "{said}");
        a.redo();
        assert_eq!(a.status_text(), Some("Redid import SFZ"));
        a.redo();
        assert!(a.status_text().unwrap().starts_with(&format!("Redid load sample, but {old_key} did not load")));
        a.undo();
        // An instrument with nothing to play changes nothing.
        std::fs::write(dir.join("empty.sfz"), "<region> sample=gone.wav").unwrap();
        let zones = a.project.tracks[t].zones.clone();
        a.mode = Mode::Prompt(PromptKind::LoadSample, dir.join("empty.sfz").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(
            a.status_text().unwrap().starts_with("Cannot import empty.sfz: no region's file loads"),
            "{:?}",
            a.status_text()
        );
        a.mode = Mode::Prompt(PromptKind::LoadSample, dir.join("nope.SFZ").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot import nope.SFZ: "), "{:?}", a.status_text());
        assert_eq!(a.project.tracks[t].zones, zones);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sampler_track_s_zones_play_show_and_come_back() {
        use crate::instrument::zone::{Placement, Trigger};
        let dir = std::env::temp_dir().join(format!("tinvo-app-zones-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a_path, b_path) = (dir.join("a.wav"), dir.join("b.wav"));
        wav::write_file(&a_path, &[0.25; 480], 1, 48_000, SampleFormat::Float32).unwrap();
        wav::write_file(&b_path, &[0.5; 960], 1, 48_000, SampleFormat::Float32).unwrap();
        let (a_key, b_key) = (a_path.display().to_string(), b_path.display().to_string());
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let t = p.tracks.len() - 1;
        p.tracks[t].sample = Some(a_key.clone());
        let release = Placement { trigger: Trigger::Release, ..Placement::WHOLE };
        p.tracks[t].zones = vec![
            ZoneData { place: Placement::WHOLE, path: b_key.clone() },
            ZoneData { place: release, path: b_key.clone() },
        ]
        .into();
        let (bank, errors) = p.load_samples();
        assert!(errors.is_empty(), "{errors:?}");
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(p, None, Some(link), 48_000, "test".into()).with_bank(bank);
        a.track = t;
        assert_eq!(a.track_samples()[t].as_ref().unwrap().zones().len(), 3, "the sample and both zones");
        let mut s = Screen::new(160, 40);
        let title = |a: &App, s: &mut Screen| {
            a.draw(s);
            (0..40).map(|y| s.row_text(y)).find(|r| r.contains("· Sampler ·")).unwrap()
        };
        assert!(title(&a, &mut s).contains(" · a.wav + 2 zones "), "{}", title(&a, &mut s));
        // Each file counts once against the project's budget, and stays
        // loaded while a track plays it.
        let meta = a.meta();
        assert!(a.samples_fit(&meta, 480 + 960) && !a.samples_fit(&meta, 480 + 959));
        a.prune_bank();
        assert_eq!(a.bank.len(), 2);
        // A zone whose file is missing is told, and the export refused.
        let b = a.bank.remove(&b_key).unwrap();
        assert!(title(&a, &mut s).contains(" · a.wav + 2 zones (1 file missing) "), "{}", title(&a, &mut s));
        a.export_to(&dir.join("out.wav"));
        let said = a.status_text().unwrap();
        assert!(said.contains(&format!("the zone file {b_key} is missing; put it back")), "{said}");
        // Loaded at last into another track, it reaches this one too.
        drop(b);
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Sampler)));
        a.track = a.track_count() - 1;
        while rx.pop().is_some() {}
        a.mode = Mode::Prompt(PromptKind::LoadSample, b_key.clone());
        keys(&mut a, &[Key::Enter]);
        let mut sent = Vec::new();
        while let Some(cmd) = rx.pop() {
            if let Command::SetSamples { track, map } = cmd {
                sent.push((usize::from(track), map.map(|m| m.zones().len())));
            }
        }
        assert_eq!(sent, [(t + 1, Some(1)), (t, Some(3))]);
        keys(&mut a, &[Key::Char('u')]);
        assert!(a.edit(Edit::RemoveTrack((t + 1) as u8)));
        a.track = t;
        // A deleted track comes back with its zones, and plays them.
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char('D'), Key::Char('y')]);
        assert_eq!((a.project.tracks.len(), a.bank.len()), (t, 2), "the history can bring them back");
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tracks[t].zones.len(), 2);
        let mut sent = Vec::new();
        while let Some(cmd) = rx.pop() {
            if let Command::SetSamples { track, map } = cmd {
                sent.push((usize::from(track), map.map(|m| m.zones().len())));
            }
        }
        assert_eq!(sent, [(t, Some(3))]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn samples_nothing_can_bring_back_are_freed() {
        let dir = std::env::temp_dir().join(format!("tinvo-bank-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone: Vec<f32> = (0..480).map(|i| (i as f32 * 0.06).sin() * 0.5).collect();
        let (a_path, b_path) = (dir.join("a.wav"), dir.join("b.wav"));
        wav::write_file(&a_path, &tone, 1, 48_000, SampleFormat::Float32).unwrap();
        wav::write_file(&b_path, &tone, 1, 44_100, SampleFormat::Float32).unwrap();
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('7')]);
        for path in [&a_path, &b_path] {
            a.mode = Mode::Prompt(PromptKind::LoadSample, path.display().to_string());
            keys(&mut a, &[Key::Enter]);
        }
        // A is gone from the track but undo can still bring it back.
        assert_eq!(a.bank.len(), 2);
        keys(&mut a, &[Key::Char('u')]);
        assert!(a.project.tracks[0].sample.as_deref().unwrap().ends_with("a.wav"));
        keys(&mut a, &[Key::Char('U')]);
        // Once the history no longer reaches the load of A, it is freed.
        for _ in 0..HISTORY_LIMIT {
            keys(&mut a, &[Key::Enter]);
        }
        assert_eq!(a.bank.len(), 1);
        assert!(a.bank.keys().all(|k| k.ends_with("b.wav")));
        assert!(a.track_samples()[0].is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sampler_tracks_load_undo_and_export_samples() {
        let dir = std::env::temp_dir().join(format!("tinvo-sampler-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("tone.wav");
        let tone: Vec<f32> = (0..24_000).map(|i| (i as f32 * 0.06).sin() * 0.8).collect();
        wav::write_file(&wav_path, &tone, 1, 48_000, SampleFormat::Float32).unwrap();

        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(Project::new(), None, Some(link), 48_000, "test".into());
        let sent = |rx: &mut spsc::Consumer<Command>| {
            let mut v = Vec::new();
            while let Some(cmd) = rx.pop() {
                if let Command::SetSamples { track, map } = cmd {
                    v.push((track, map.is_some()));
                }
            }
            v
        };
        keys(&mut a, &[Key::Char('a'), Key::Char('2'), Key::Char('o')]);
        assert!(a.status_text().unwrap().contains("sampler tracks"));
        keys(&mut a, &[Key::Char('a'), Key::Char('7'), Key::Char('o')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::LoadSample, String::new()));
        a.mode = Mode::Prompt(PromptKind::LoadSample, dir.join("nope.wav").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot load sample"));
        assert!(a.undo.iter().all(|c| c.what != "load sample"));
        while rx.pop().is_some() {}

        a.mode = Mode::Prompt(PromptKind::LoadSample, wav_path.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Loaded tone.wav: 0.50 s"), "{:?}", a.status_text());
        let stored = a.project.tracks[1].sample.clone().unwrap();
        assert!(Path::new(&stored).is_absolute());
        assert_eq!(sent(&mut rx), [(1, true)]);
        assert!(a.track_samples()[1].is_some());
        // A history step is measured by the samples as loaded now, a file
        // shared by two tracks once.
        let mut twice = a.meta();
        twice.tracks[0].sample = Some(stored.clone());
        assert!(a.samples_fit(&twice, 24_000));
        assert!(!a.samples_fit(&twice, 23_999));

        // Undo and redo move the sample, and the engine follows.
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!((a.project.tracks[1].sample.as_deref(), sent(&mut rx)), (None, vec![(1, false)]));
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(sent(&mut rx), [(1, true)]);
        // A deleted sampler track comes back with its sample.
        a.track = 1;
        keys(&mut a, &[Key::Char('D'), Key::Char('y'), Key::Char('u')]);
        assert_eq!(a.project.tracks[1].sample.as_deref(), Some(stored.as_str()));
        assert_eq!(sent(&mut rx), [(1, true)]);

        // The export plays the sample.
        a.step = 0;
        a.track = 1;
        keys(&mut a, &[Key::Enter]);
        a.export_loops = 1;
        let out = dir.join("out.wav");
        a.export_to(&out);
        let d = wav::decode(&std::fs::read(&out).unwrap()).unwrap();
        assert!(d.samples.iter().any(|x| x.abs() > 0.1), "the sample is audible in the export");
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!((0..30).any(|y| s.row_text(y).contains("tone.wav")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_synth_set_to_a_wavetable_file_it_lacks_says_how_to_load_one() {
        let mut a = App::new(Project::default(), None, None, 48_000, "t".into());
        a.edit(Edit::AddTrack(InstrumentKind::Synth));
        a.track = 0;
        let specs = InstrumentKind::Synth.params();
        let at = |id: &str| specs.iter().position(|s| s.id == id).unwrap();
        let choice = |id: &str, text: &str| {
            let i = at(id);
            (0..=specs[i].max as usize).find(|&v| specs[i].format(v as f32) == text).unwrap() as f32
        };
        let hint = format!("no wavetable file, press {}", a.k(Action::LoadSample));
        a.edit(Edit::SetParam { track: 0, index: at("wavetable") as u8, value: choice("wavetable", "file") });
        assert!(!screen_text(&a).contains(&hint), "no oscillator plays a table");
        a.edit(Edit::SetParam { track: 0, index: at("osc2_wave") as u8, value: choice("osc2_wave", "table") });
        assert!(screen_text(&a).contains(&hint), "{}", screen_text(&a));
        // Also when only automation takes it to the file.
        a.edit(Edit::SetParam { track: 0, index: at("wavetable") as u8, value: 0.0 });
        assert!(!screen_text(&a).contains(&hint));
        let mut lane = crate::project::LaneData::new(Some(LaneTarget::Track(2 + at("wavetable") as u8)), false);
        lane.points[0][3] = Some(choice("wavetable", "file"));
        a.project.tracks[0].lanes[0] = lane;
        assert!(screen_text(&a).contains(&hint), "{}", screen_text(&a));
    }

    #[test]
    fn synth_tracks_load_a_wavetable_as_one_undo_step() {
        let dir = std::env::temp_dir().join(format!("tinvo-table-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Three frames of 2048 samples, and some left over.
        let path = dir.join("table.wav");
        let audio: Vec<f32> = (0..3 * wavetable::CYCLE + 100)
            .map(|i| (std::f32::consts::TAU * (i % wavetable::CYCLE) as f32 / wavetable::CYCLE as f32).sin() * 0.7)
            .collect();
        wav::write_file(&path, &audio, 1, 48_000, SampleFormat::Float32).unwrap();
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(Project::new(), None, Some(link), 48_000, "test".into());
        let tables = |rx: &mut spsc::Consumer<Command>| {
            let mut v = Vec::new();
            while let Some(cmd) = rx.pop() {
                if let Command::SetSamples { track, map } = cmd {
                    v.push((track, map.and_then(|m| m.table().map(Wavetable::frames))));
                }
            }
            v
        };
        let specs = InstrumentKind::Synth.params();
        let at = |id: &str| specs.iter().position(|s| s.id == id).unwrap();
        let values =
            |a: &App| (a.project.tracks[0].params[at("osc1_wave")], a.project.tracks[0].params[at("wavetable")]);
        keys(&mut a, &[Key::Char('a'), Key::Char('1'), Key::Char('o')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::LoadSample, String::new()));
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!((0..30).any(|y| s.row_text(y).contains("Load WAV wavetable:")));
        // Too short for a cycle: nothing changes.
        let short = dir.join("short.wav");
        wav::write_file(&short, &[0.5], 1, 48_000, SampleFormat::Float32).unwrap();
        a.mode = Mode::Prompt(PromptKind::LoadSample, short.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Cannot load wavetable: short.wav is too short to hold a cycle"));
        assert!(a.project.tracks[0].sample.is_none() && a.undo.iter().all(|c| c.what != "load wavetable"));
        // An SFZ is no wavetable.
        a.mode = Mode::Prompt(PromptKind::LoadSample, dir.join("kit.sfz").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot load wavetable"), "{:?}", a.status_text());
        while rx.pop().is_some() {}

        a.mode = Mode::Prompt(PromptKind::LoadSample, path.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Loaded table.wav as a wavetable: 3 frames of 2048 samples · osc 1 plays it"));
        assert_eq!(values(&a), (4.0, 4.0), "osc 1 plays the file's table");
        // The table goes first, so the parameters that play it never reach
        // the engine without it.
        let mut order = Vec::new();
        while let Some(cmd) = rx.pop() {
            match cmd {
                Command::SetSamples { track: 0, map } => {
                    order.push(format!("table {:?}", map.and_then(|m| m.table().map(Wavetable::frames))))
                }
                Command::Edit(Edit::SetParam { track: 0, .. }) => order.push("param".to_string()),
                _ => {}
            }
        }
        assert_eq!(order, ["table Some(3)", "param", "param"]);
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!((0..30).any(|y| s.row_text(y).contains("Synth · wavetable table.wav")));
        // One step undoes the file and the parameters together.
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!((a.project.tracks[0].sample.as_deref(), values(&a)), (None, (0.0, 0.0)));
        assert_eq!(tables(&mut rx), [(0, None)]);
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(values(&a), (4.0, 4.0));
        assert_eq!(tables(&mut rx), [(0, Some(3))]);
        // With an oscillator on a table already, it stays as it is.
        a.edit(Edit::SetParam { track: 0, index: at("osc1_wave") as u8, value: 1.0 });
        a.edit(Edit::SetParam { track: 0, index: at("osc2_wave") as u8, value: 4.0 });
        a.edit(Edit::SetParam { track: 0, index: at("wavetable") as u8, value: 2.0 });
        a.mode = Mode::Prompt(PromptKind::LoadSample, path.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Loaded table.wav as a wavetable: 3 frames of 2048 samples"));
        assert_eq!(values(&a), (1.0, 4.0));
        // A lane on the table goes on deciding what plays: the load says so.
        let lane = Edit::SetLane {
            track: 0,
            lane: 0,
            target: Some(LaneTarget::Track(2 + at("wavetable") as u8)),
            ramp: false,
        };
        a.edit(lane);
        a.edit(Edit::SetPoint { track: 0, lane: 0, pattern: 0, step: 0, value: Some(4.0) });
        a.mode = Mode::Prompt(PromptKind::LoadSample, path.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(
            a.status_text(),
            Some("Loaded table.wav as a wavetable: 3 frames of 2048 samples · its Wavetable lane decides what plays")
        );
        // The export plays it: oscillator 2 alone, on the file's table.
        a.edit(Edit::SetParam { track: 0, index: at("osc_mix") as u8, value: 1.0 });
        a.step = 0;
        keys(&mut a, &[Key::Enter]);
        a.export_loops = 1;
        let out = dir.join("out.wav");
        a.export_to(&out);
        let d = wav::decode(&std::fs::read(&out).unwrap()).unwrap();
        assert!(d.samples.iter().any(|x| x.abs() > 0.1), "the table is audible in the export");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn patterns_are_edited_independently() {
        let mut a = app();
        a.track = 0;
        keys(&mut a, &[Key::Char('n')]);
        assert_eq!(a.pattern, 1);
        assert_eq!(a.status_text(), Some("Pattern B (16 steps)"));
        keys(&mut a, &[Key::Right, Key::Enter, Key::Char('l')]);
        assert!(a.project.tracks[0].steps[1][1].is_some());
        assert!(a.project.tracks[0].steps[0][1].is_none());
        assert_eq!((a.project.pattern_lens[0], a.project.pattern_lens[1]), (16, 15));
        keys(&mut a, &[Key::Char('N'), Key::Char('N')]);
        assert_eq!(a.pattern, MAX_PATTERNS - 1);
        let mut s = Screen::new(120, 30);
        a.draw(&mut s);
        assert!(s.row_text(0).contains("pattern P · 16 steps"), "{}", s.row_text(0));
        // Undo returns to the pattern where the change happened.
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!((a.pattern, a.project.pattern_lens[1]), (1, 16));
    }

    #[test]
    fn copy_paste_and_clear_are_single_undo_steps() {
        let mut a = app();
        let before = a.project.clone();
        keys(&mut a, &[Key::Char('Y')]);
        assert!(a.status_text().unwrap().starts_with("Nothing copied"));
        keys(&mut a, &[Key::Char('l'), Key::Char('y'), Key::Char('n'), Key::Char('n'), Key::Char('Y')]);
        let undo_len = a.undo.len();
        for t in &a.project.tracks {
            assert_eq!(t.steps[2], t.steps[0]);
        }
        assert_eq!(a.project.pattern_lens[2], 15);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.undo.len(), undo_len - 1);
        assert!(a.project.tracks.iter().all(|t| t.steps[2].iter().all(Option::is_none)));
        assert_eq!(a.project.pattern_lens[2], 16);
        // Clearing pattern A, then undoing, restores it.
        keys(&mut a, &[Key::Char('N'), Key::Char('N'), Key::Char('X')]);
        assert!(a.project.tracks.iter().all(|t| t.steps[0].iter().all(Option::is_none)));
        keys(&mut a, &[Key::Char('u'), Key::Char('u')]);
        assert_eq!(a.project, before);
        keys(&mut a, &[Key::Char('X'), Key::Char('X')]);
        assert_eq!(a.undo.len(), 1, "clearing an empty pattern is not an undo step");
    }

    #[test]
    fn song_view_builds_the_song() {
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(Project::new(), None, Some(link), 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('2'), Key::Char('n'), Key::Char('S')]);
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!((0..30).any(|y| s.row_text(y).contains("Enter adds pattern B")));
        keys(&mut a, &[Key::Enter, Key::Enter, Key::Char('.'), Key::Char('.'), Key::Enter]);
        assert_eq!(a.project.song, [1, 3, 3]);
        assert_eq!(a.song_cursor, 2);
        keys(&mut a, &[Key::Char(']'), Key::Left, Key::Char('[')]);
        assert_eq!(a.project.loop_region, Some((1, 2)));
        keys(&mut a, &[Key::Home, Key::Delete]);
        assert_eq!((a.project.song.as_slice(), a.project.loop_region), ([3, 3].as_slice(), Some((1, 2))));
        assert_eq!(a.project.active_loop(), None, "the region now reaches past the end");
        a.draw(&mut s);
        assert!((0..30).any(|y| s.row_text(y).contains("loop region past the end")));
        keys(&mut a, &[Key::Char('-')]);
        assert_eq!(a.project.loop_region, None);
        // Track keys do nothing to the hidden tracks; x repeats an entry.
        let steps = a.project.tracks[0].steps.clone();
        keys(&mut a, &[Key::Char('s'), Key::Char('x')]);
        assert!(!a.project.tracks[0].solo);
        assert_eq!(a.project.tracks[0].steps, steps);
        assert_eq!(a.project.song, [3, 3, 3]);
        // Undo walks back through the nine song edits (the two Up presses
        // merged), leaving the track.
        for _ in 0..9 {
            keys(&mut a, &[Key::Char('u')]);
        }
        assert!(a.project.song.is_empty() && a.project.loop_region.is_none());
        assert_eq!(a.project.tracks.len(), 1);

        // Space plays the song from the cursor in the song view and the
        // pattern being edited in the grid.
        keys(&mut a, &[Key::Enter, Key::Enter, Key::Right]);
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char(' '), Key::Char(' '), Key::Char('S'), Key::Char(' ')]);
        let sent: Vec<Command> = std::iter::from_fn(|| rx.pop()).collect();
        assert_eq!(sent, [Command::PlaySong { entry: 1 }, Command::Stop, Command::Cue(1), Command::Play], "{sent:?}");
    }

    #[test]
    fn automation_lanes_from_the_parameter_panel() {
        let mut a = app();
        a.track = 5; // bass synth, without the demo's cutoff lane
        a.project.tracks[5].lanes[0] = crate::project::LaneData::new(None, false);
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.auto_view);
        assert!(a.status_text().unwrap().starts_with("No lanes yet"));
        keys(&mut a, &[Key::Char('A'), Key::Tab]);
        // Panel row 7 is the synth cutoff.
        a.param = 7;
        keys(&mut a, &[Key::Char('A')]);
        assert_eq!((a.auto_view, a.focus, a.lane), (true, Focus::Grid, 0));
        assert_eq!(a.project.tracks[5].lanes[0].target, Some(LaneTarget::Track(7)));
        // A new point starts at the knob value; ] nudges it.
        a.step = 2;
        keys(&mut a, &[Key::Enter, Key::Char(']')]);
        let knob = a.project.tracks[5].params[5];
        let v = a.project.tracks[5].lanes[0].points[0][2].unwrap();
        assert_eq!(v, InstrumentKind::Synth.params()[5].nudge(knob, 1, false));
        keys(&mut a, &[Key::Char('/'), Key::Home, Key::Char('[')]);
        assert!(a.project.tracks[5].lanes[0].ramp);
        assert!(a.status_text().unwrap().starts_with("No point here"));
        a.step = 6;
        keys(&mut a, &[Key::Enter, Key::Char('}'), Key::Char('}')]);
        let mut s = Screen::new(120, 30);
        a.draw(&mut s);
        let text: String = (0..30).map(|y| s.row_text(y)).collect::<Vec<_>>().join("\n");
        assert!(text.contains("Automation · Bass"), "{text}");
        assert!(text.contains("1 Cutoff") && text.contains("ramp"), "{text}");
        assert!(text.contains("Cutoff at step 7"), "{text}");
        // A free lane says how to use it; the parameter already has a lane.
        keys(&mut a, &[Key::Down, Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Lane 2 is free"));
        keys(&mut a, &[Key::Tab, Key::Char('A')]);
        assert_eq!((a.lane, a.project.tracks[5].lanes[1].target), (0, None));
        // Removing the lane drops its points; undo brings everything back.
        let with_points = a.project.clone();
        keys(&mut a, &[Key::Char('-')]);
        assert_eq!(a.project.tracks[5].lanes[0], crate::project::LaneData::new(None, false));
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project, with_points);
        // Copy and paste carry the points.
        keys(&mut a, &[Key::Char('y'), Key::Char('n'), Key::Char('Y')]);
        assert_eq!(a.project.tracks[5].lanes[0].points[1], a.project.tracks[5].lanes[0].points[0]);
        keys(&mut a, &[Key::Char('X')]);
        assert!(a.project.tracks[5].lanes[0].points[1].iter().all(Option::is_none));
    }

    #[test]
    fn a_track_has_at_most_four_lanes() {
        let mut a = app();
        a.track = 5;
        a.project.tracks[5].lanes[0] = crate::project::LaneData::new(None, false);
        a.focus = Focus::Params;
        for param in 0..MAX_LANES {
            a.param = param;
            keys(&mut a, &[Key::Char('A')]);
            a.focus = Focus::Params;
        }
        a.param = MAX_LANES;
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.status_text().unwrap().contains("at most 4 lanes"), "{:?}", a.status_text());
        assert_eq!(a.project.tracks[5].lanes.iter().filter(|l| l.target.is_some()).count(), MAX_LANES);
    }

    #[test]
    fn export_source_cycles() {
        let mut a = app();
        assert_eq!(a.export_source_label(), "song");
        a.mode = Mode::Prompt(PromptKind::Export, "x.wav".into());
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.export_source_label(), "pattern A");
        // No loop region yet: there is no region to choose, so the song
        // comes round again.
        keys(&mut a, &[Key::Right]);
        assert_eq!((a.export_source, a.export_source_label().as_str()), (Source::Song, "song"));
        keys(&mut a, &[Key::Left]);
        assert_eq!(a.export_source_label(), "pattern A");
        a.project.loop_region = Some((3, 3));
        keys(&mut a, &[Key::Right]);
        assert_eq!((a.export_source, a.export_source_label().as_str()), (Source::Region, "loop region"));
        keys(&mut a, &[Key::Right, Key::Left, Key::Left]);
        assert_eq!(a.export_source_label(), "pattern A");
        // With no song either, only the pattern is left.
        a.project.song.clear();
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.export_source_label(), "pattern A");
        a.pattern = 1;
        assert_eq!(a.export_source_label(), "pattern B");
        let mut s = Screen::new(120, 30);
        a.draw(&mut s);
        assert!(s.row_text(29).contains("pattern B"), "{}", s.row_text(29));
    }

    fn type_text(a: &mut App, text: &str) {
        for c in text.chars() {
            a.handle_key(Key::Char(c));
        }
    }

    fn markers(a: &App) -> Vec<(u16, &str)> {
        a.project.markers.iter().map(|m| (m.entry, m.name.as_str())).collect()
    }

    #[test]
    fn markers_name_jump_to_and_loop_sections() {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('S')]);
        keys(&mut a, &[Key::Char('m')]);
        assert_eq!(a.mode, Mode::Normal, "an empty song has nothing to mark");
        for _ in 0..6 {
            keys(&mut a, &[Key::Enter]);
        }
        keys(&mut a, &[Key::Home, Key::Right, Key::Right, Key::Char('m')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Marker, String::new()));
        type_text(&mut a, "verse");
        keys(&mut a, &[Key::Enter, Key::Home, Key::Char('m')]);
        type_text(&mut a, "intro");
        keys(&mut a, &[Key::Enter]);
        assert_eq!(markers(&a), [(0, "intro"), (2, "verse")]);
        assert_eq!(a.status_text(), Some("Marked entry 1 'intro'"));
        // A name another entry has is refused.
        keys(&mut a, &[Key::End, Key::Char('m')]);
        type_text(&mut a, "verse");
        keys(&mut a, &[Key::Enter]);
        assert_eq!(markers(&a), [(0, "intro"), (2, "verse")]);
        assert!(a.status_text().unwrap().contains("already marked 'verse'"), "{:?}", a.status_text());

        // Page Up and Page Down jump between markers, then to the ends.
        let mut at = Vec::new();
        for k in [Key::PageUp, Key::PageUp, Key::PageUp, Key::PageDown, Key::PageDown, Key::PageDown] {
            keys(&mut a, &[k]);
            at.push(a.song_cursor);
        }
        assert_eq!(at, [2, 0, 0, 2, 5, 5]);
        // = loops the section around the cursor.
        keys(&mut a, &[Key::Left, Key::Char('=')]);
        assert_eq!(a.project.loop_region, Some((2, 5)));
        keys(&mut a, &[Key::Home, Key::Char('=')]);
        assert_eq!(a.project.loop_region, Some((0, 1)));

        // The prompt starts from the name; emptied, it removes the marker.
        keys(&mut a, &[Key::PageDown, Key::Char('m')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Marker, "verse".into()));
        keys(&mut a, &[Key::Backspace; 5]);
        keys(&mut a, &[Key::Enter]);
        assert_eq!(markers(&a), [(0, "intro")]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(markers(&a), [(0, "intro"), (2, "verse")], "undo brings the marker back");
        assert_eq!(a.status_text(), Some("Undid marker"));

        // A removed entry takes its marker; undo brings both back.
        keys(&mut a, &[Key::Delete]);
        assert_eq!((a.project.song.len(), markers(&a)), (5, vec![(0, "intro")]));
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!((a.project.song.len(), markers(&a)), (6, vec![(0, "intro"), (2, "verse")]));
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(markers(&a), [(0, "intro")], "redo removes it again");
        keys(&mut a, &[Key::Char('u')]);
        // An entry added before a marker moves it on.
        keys(&mut a, &[Key::Home, Key::Enter]);
        assert_eq!(markers(&a), [(0, "intro"), (3, "verse")]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(markers(&a), [(0, "intro"), (2, "verse")]);

        // Undo walks back to an unmarked song.
        while a.project.markers.len() + usize::from(a.project.loop_region.is_some()) > 0 {
            let before = (a.project.markers.clone(), a.project.loop_region);
            keys(&mut a, &[Key::Char('u')]);
            assert_ne!((a.project.markers.clone(), a.project.loop_region), before, "each undo step changes something");
        }
        assert_eq!(a.project.song.len(), 6);
    }

    /// A kick and a snare in a song of three entries of pattern A, in the
    /// song view.
    fn parted_app() -> App {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('2'), Key::Char('a'), Key::Char('3'), Key::Char('S')]);
        keys(&mut a, &[Key::Enter, Key::Enter, Key::Enter, Key::Home]);
        assert_eq!(a.project.song, [0, 0, 0]);
        a
    }

    fn parts(a: &App, t: usize) -> Vec<Part> {
        a.project.tracks[t].parts[..a.project.song.len()].to_vec()
    }

    #[test]
    fn parts_cycle_through_the_entry_s_pattern_patterns_and_a_rest() {
        assert_eq!(cycle_part(Part::Follow, true), Part::Pattern(0));
        assert_eq!(cycle_part(Part::Pattern(15), true), Part::Rest);
        assert_eq!(cycle_part(Part::Rest, true), Part::Follow);
        assert_eq!(cycle_part(Part::Follow, false), Part::Rest);
        assert_eq!(cycle_part(Part::Pattern(0), false), Part::Follow);
    }

    #[test]
    fn the_song_view_sets_what_each_track_plays() {
        let mut a = parted_app();
        // Down goes from the song's row to the tracks; . and , step through
        // the parts, and quick repeats are one undo step.
        keys(&mut a, &[Key::Down, Key::Right, Key::Char('.'), Key::Char('.'), Key::Char('.')]);
        assert_eq!((a.song_row, a.track), (1, 0));
        assert_eq!(parts(&a, 0), [Part::Follow, Part::Pattern(2), Part::Follow]);
        keys(&mut a, &[Key::Down, Key::Down, Key::Down, Key::Char(',')]);
        assert_eq!(a.song_row, 2, "the last track is the last row");
        assert_eq!(parts(&a, 1), [Part::Follow, Part::Rest, Part::Follow]);
        assert_eq!(a.project.song, [0, 0, 0], "the entry keeps its pattern");
        // On the song's row they change the entry's pattern.
        keys(&mut a, &[Key::Up, Key::Up, Key::Char('.')]);
        assert_eq!((a.song_row, a.project.song.as_slice()), (0, [0, 1, 0].as_slice()));
        // Repeating an entry copies its parts.
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.song_cursor, 2);
        assert_eq!(a.project.song, [0, 1, 1, 0]);
        assert_eq!(parts(&a, 0), [Part::Follow, Part::Pattern(2), Part::Pattern(2), Part::Follow]);
        assert_eq!(parts(&a, 1), [Part::Follow, Part::Rest, Part::Rest, Part::Follow]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.song.len(), 3, "one undo step");
        // Delete on a track row makes it follow; on the song's row it
        // removes the entry, and undo brings its parts back.
        keys(&mut a, &[Key::Left, Key::Down, Key::Delete]);
        assert_eq!(parts(&a, 0), [Part::Follow; 3]);
        assert_eq!(a.project.song.len(), 3);
        keys(&mut a, &[Key::Char('u'), Key::Up, Key::Delete]);
        assert_eq!((a.project.song.as_slice(), parts(&a, 1)), ([0, 0].as_slice(), vec![Part::Follow; 2]));
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(parts(&a, 0), [Part::Follow, Part::Pattern(2), Part::Follow]);
        assert_eq!(parts(&a, 1), [Part::Follow, Part::Rest, Part::Follow]);
        // When the selected row's track is deleted, the keys act on the
        // last track's row, which is the one drawn selected.
        a.song_row = 2;
        a.track = 1;
        keys(&mut a, &[Key::Char('S'), Key::Char('D'), Key::Char('y'), Key::Char('S'), Key::Home, Key::Char('.')]);
        assert_eq!(a.track_count(), 1);
        assert!(frame(&a).row_text(5).starts_with("▸ 1 Kick"), "{}", frame(&a).row_text(5));
        assert_eq!((a.project.song.as_slice(), a.project.part(0, 0)), ([0, 1, 0].as_slice(), Part::Pattern(0)));
        keys(&mut a, &[Key::Delete]);
        assert_eq!((a.project.song.len(), a.project.part(0, 0)), (3, Part::Follow), "Delete resets the part");
        keys(&mut a, &[Key::Up]);
        assert_eq!(a.song_row, 0);
    }

    #[test]
    fn the_song_view_sets_tempo_points_and_the_ramp() {
        let mut a = parted_app();
        let rows = |a: &App| -> Vec<String> {
            let s = frame(a);
            (0..30).map(|y| s.row_text(y)).collect()
        };
        // } and { start from the tempo there; quick repeats are one undo step.
        keys(&mut a, &[Key::Right, Key::Char('}'), Key::Char('}')]);
        assert_eq!(a.project.tempo_points[..3], [None, Some(122.0), None]);
        let text = rows(&a);
        assert!(text[4].starts_with("    Tempo       ·  122  ·   "), "{}", text[4]);
        assert!(text.iter().any(|l| l.contains(" · 122 BPM")), "the title names the entry's tempo");
        keys(&mut a, &[Key::Char('/'), Key::Right, Key::Char('{')]);
        assert!(a.project.tempo_ramp);
        assert_eq!(a.project.tempo_points[..3], [None, Some(122.0), Some(121.0)]);
        assert!(rows(&a)[4].starts_with("    Tempo ramp  ·  122 121 "), "{}", rows(&a)[4]);
        keys(&mut a, &[Key::Char('0')]);
        assert_eq!(a.project.tempo_points[2], None);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tempo_points[2], Some(121.0));
        keys(&mut a, &[Key::Char('u'), Key::Char('u')]);
        assert!(!a.project.tempo_ramp);
        keys(&mut a, &[Key::Char('u')]);
        assert!(!a.project.has_tempo_points());
        // The wheel on the tempo row nudges the entry's point, and selects
        // that row as a click does, whatever row was selected.
        a.song_row = 1;
        let at = spot(&a, Target::TempoPoint(0));
        mouse(&mut a, MouseKind::ScrollUp, at);
        assert_eq!((a.song_cursor, a.song_row, a.project.tempo_points[0]), (0, 0, Some(121.0)));
    }

    #[test]
    fn repeating_an_entry_of_a_full_song_changes_nothing() {
        let mut a = parted_app();
        for _ in 3..crate::engine::MAX_SONG {
            keys(&mut a, &[Key::Enter]);
        }
        assert_eq!(a.project.song.len(), crate::engine::MAX_SONG);
        a.project.tracks[0].parts[0] = Part::Rest;
        let before = a.project.clone();
        let undo = a.undo.len();
        keys(&mut a, &[Key::Home, Key::Enter]);
        assert_eq!(a.project, before, "the next entry keeps its parts");
        assert_eq!(a.undo.len(), undo);
        assert!(a.status_text().unwrap().starts_with("Cannot do that"), "{:?}", a.status_text());
    }

    #[test]
    fn the_song_view_draws_and_clicks_parts() {
        let mut a = parted_app();
        a.project.tracks[0].parts[1] = Part::Pattern(3);
        a.project.tracks[1].parts[2] = Part::Rest;
        let s = frame(&a);
        assert!(s.row_text(3).starts_with("▸   Song"), "{}", s.row_text(3));
        assert!(s.row_text(4).starts_with("    Tempo       ·   ·   · "), "{}", s.row_text(4));
        assert!(s.row_text(5).contains(" 1 Kick        ·   D   · "), "{}", s.row_text(5));
        assert!(s.row_text(6).contains(" 2 Snare       ·   ·   - "), "{}", s.row_text(6));
        click(&mut a, Target::Part(2, 1));
        assert_eq!((a.song_cursor, a.song_row, a.track), (2, 2, 1));
        let at = spot(&a, Target::Part(1, 0));
        mouse(&mut a, MouseKind::ScrollUp, at);
        assert_eq!((a.song_row, a.project.part(0, 1)), (1, Part::Pattern(4)));
        click(&mut a, Target::Entry(0));
        assert_eq!((a.song_cursor, a.song_row), (0, 0));
    }

    /// A synth track in the piano roll, through the song A C B -: it
    /// follows the entries' A, A, B, then plays C of its own in the second
    /// and rests in the fourth.
    fn song_line_app() -> App {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('1'), Key::Char('S')]);
        keys(&mut a, &[Key::Enter, Key::Enter, Key::Enter, Key::Enter, Key::Char('S'), Key::Char('v')]);
        a.project.song[2] = 1;
        a.project.tracks[0].parts[1] = Part::Pattern(2);
        a.project.tracks[0].parts[3] = Part::Rest;
        assert!(a.roll_active());
        a
    }

    /// The row the song line is drawn on.
    fn song_line_row(s: &Screen) -> u16 {
        (0..s.height()).find(|&y| s.row_text(y).trim_start().starts_with("Song: ")).expect("a song line")
    }

    #[test]
    fn a_track_changed_between_keys_keeps_the_parameter_cursor_in_range() {
        // A finished recording selects its sampler track from `tick`, with
        // the cursor still on a parameter only the synth has.
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('1'), Key::Char('a'), Key::Char('7'), Key::Up, Key::Char('f')]);
        let synth_last = *a.page_params().last().unwrap();
        a.param = synth_last;
        a.track = 1;
        assert!(!a.page_params().contains(&synth_last), "the sampler has fewer parameters");
        a.tick();
        assert!(a.page_params().contains(&a.param));
        keys(&mut a, &[Key::Right, Key::Down]);
        frame(&a);
    }

    #[test]
    fn a_small_screen_keeps_the_song_s_rows_apart_and_in_view() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.song_view = true;
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        assert!(s.row_text(4).trim_start().starts_with("Tempo"), "{}", s.row_text(4));
        assert!(!s.row_text(4).contains("pattern"), "the keys line stays off the Tempo row: {}", s.row_text(4));
        // The last track's row, chosen with the keys, is on the screen.
        a.song_row = a.track_count();
        a.draw(&mut s);
        let name = a.project.tracks[a.track_count() - 1].name.clone();
        assert!((5..MIN_H).any(|y| s.row_text(y).starts_with('▸') && s.row_text(y).contains(&name)));
        // With three rows, the keys line would land on the Tempo row.
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw_song(&mut s, MIN_W, 3);
        assert!(!s.row_text(4).contains("pattern"), "{}", s.row_text(4));
        let tempo = s.row_text(4);
        // Drawn on a screen of its own, the Tempo row is the same.
        let mut alone = Screen::new(MIN_W, MIN_H);
        a.draw_song(&mut alone, MIN_W, 4);
        assert_eq!(tempo, alone.row_text(4), "nothing of the keys line shows on it");
    }

    #[test]
    fn the_selected_automation_lane_is_in_view() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.auto_view = true;
        a.lane = MAX_LANES - 1;
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        let mark = format!("▸{MAX_LANES} ");
        assert!(
            (2..MIN_H).any(|y| s.row_text(y).starts_with(&mark)),
            "{:#?}",
            (0..MIN_H).map(|y| s.row_text(y)).collect::<Vec<_>>()
        );
        // Also with room for fewer lanes than there are.
        for rows in 1..MAX_LANES as u16 {
            let mut s = Screen::new(MIN_W, MIN_H);
            a.draw_auto(&mut s, MIN_W, rows);
            let lines: Vec<String> = (0..MIN_H).map(|y| s.row_text(y)).collect();
            assert!(lines.iter().any(|l| l.starts_with(&mark)), "{rows} rows: {lines:#?}");
        }
    }

    #[test]
    fn the_header_s_news_leaves_the_controls_alone() {
        let mut a = app();
        a.audio_label = "audio offline".into();
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        let top = s.row_text(0);
        assert!(top.contains(" 4/4 "), "{top}");
        let meter = a.hits.borrow().iter().find(|h| h.target == Target::Meter).map(|h| h.x).unwrap();
        assert_eq!(a.target_at(meter, 0), Some(Target::Meter));
        // With room, it is all there, the file's name too.
        let mut s = Screen::new(160, 30);
        a.draw(&mut s);
        let wide = s.row_text(0);
        assert!(wide.contains("audio offline  CPU") && wide.contains("untitled"), "{wide}");
        // Short of room, the news gives way to the name.
        let narrow = frame(&a).row_text(0);
        assert!(narrow.contains("untitled") && !narrow.contains("audio offline"), "{narrow}");
    }

    #[test]
    fn the_header_always_shows_recording_unsaved_edits_and_swing() {
        let mut a = app();
        a.path = None;
        a.dirty = true;
        a.step_entry = true;
        for w in [MIN_W, 80, 100, 140] {
            let mut s = Screen::new(w, MIN_H);
            a.draw(&mut s);
            let top = s.row_text(0);
            assert!(top.contains("REC") && top.contains('*'), "{w}: {top}");
            // The long labels are used only while the file's name keeps
            // its room.
            if w >= 80 {
                assert!(top.contains("untitled*"), "{w}: {top}");
            }
            // Every control is there, swing at its least too.
            for t in [Target::Tempo, Target::Swing, Target::Pattern, Target::Length, Target::Division, Target::Meter] {
                assert!(a.hits.borrow().iter().any(|h| h.target == t && h.width > 0), "{w}: {t:?} in {top}");
            }
        }
        // Wide, the labels are whole.
        let wide = frame(&a).row_text(0);
        assert!(wide.contains("swing 50%") && wide.contains(" in 4/4"), "{wide}");
    }

    #[test]
    fn the_hints_keep_whole_words_and_the_help_key() {
        let a = app();
        let help = format!("{} help", a.k(Action::Help));
        for w in [MIN_W, 80, 140] {
            let line = a.hint_line(usize::from(w));
            assert!(line.ends_with(&help) && screen::text_width(&line) <= usize::from(w), "{w}: {line}");
            let hints = a.hints();
            assert!(line.split("  ").all(|h| h == help || hints.contains(&h.to_string())), "{w}: {line}");
        }
    }

    #[test]
    fn a_wide_track_name_keeps_the_grid_s_columns() {
        let mut a = app();
        a.project.tracks[0].name = "キック太鼓ドラム音".into();
        let s = frame(&a);
        let y = (0..30).find(|&y| s.row_text(y).contains("キック")).unwrap();
        assert_eq!((s.char_at(26, y), s.char_at(28, y)), ('m', 's'), "{}", s.row_text(y));
        // The type sits where it does after a plain name.
        let plain = frame(&app());
        let row = plain.row_text(y);
        let x = row[..row.rfind("Kick").unwrap()].chars().count() as u16;
        let kind: String = (x..x + 4).map(|x| s.char_at(x, y)).collect();
        assert_eq!(kind, "Kick", "{row} / {}", s.row_text(y));
    }

    #[test]
    fn a_long_panel_on_a_small_screen_pages_to_the_selected_parameter() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Tab]);
        assert_eq!(a.focus, Focus::Params);
        let draw = |a: &App| {
            let mut s = Screen::new(MIN_W, MIN_H);
            a.draw(&mut s);
            let shown: Vec<usize> = a
                .hits
                .borrow()
                .iter()
                .filter_map(|h| if let Target::Param(i) = h.target { Some(i) } else { None })
                .collect();
            (s, shown)
        };
        let (s, shown) = draw(&a);
        assert!(shown.contains(&a.param) && shown.len() < a.page_params().len(), "{shown:?}");
        // The panel takes at most half the screen below the header.
        assert!((2..8).all(|y| s.row_text(y).contains('│')), "the grid keeps its rows");
        assert!(s.row_text(8).starts_with("──"), "{}", s.row_text(8));
        assert!(s.row_text(8).contains("· 1/"), "{}", s.row_text(8));
        let last = *a.page_params().last().unwrap();
        while a.param != last {
            keys(&mut a, &[Key::Down]);
        }
        let (s, shown) = draw(&a);
        assert!(shown.contains(&last), "{shown:?}");
        assert!((0..MIN_H).all(|y| !s.row_text(y).is_empty()));
        // A large screen shows them all, with no part number.
        let mut big = Screen::new(120, 40);
        a.draw(&mut big);
        let all = a.hits.borrow().iter().filter(|h| matches!(h.target, Target::Param(_))).count();
        assert_eq!(all, a.page_params().len());
        assert!((0..40).all(|y| !big.row_text(y).contains("· 1/")));
    }

    #[test]
    fn a_prompt_keeps_what_is_typed_in_view() {
        let mut a = app();
        keys(&mut a, &[Key::Char('e')]);
        let typed = "a-rather-long-file-name-for-the-export";
        if let Mode::Prompt(k, _) = a.mode.clone() {
            a.mode = Mode::Prompt(k, typed.into());
        }
        let mut s = Screen::new(MIN_W, MIN_H);
        a.draw(&mut s);
        let line = s.row_text(MIN_H - 1);
        assert!(line.starts_with("Export [24-bit, song ×4] file: "), "{line}");
        assert!(line.ends_with("export█"), "the end of the name and the cursor: {line}");
        // The keys' help is still seen, on the line above.
        assert!(s.row_text(MIN_H - 2).starts_with("(←→ what, Tab format"), "{}", s.row_text(MIN_H - 2));
        // So is what an empty MIDI channel means.
        a.mode = Mode::Prompt(PromptKind::Channel, String::new());
        let mut s = Screen::new(80, 24);
        a.draw(&mut s);
        let both = format!("{}\n{}", s.row_text(22), s.row_text(23));
        assert!(both.contains("(empty: while selected)") && both.contains("MIDI channel 1-16"), "{both}");
        a.mode = Mode::Prompt(PromptKind::Export, typed.into());
        // A wide screen has room for the keys' help.
        let wide = frame(&a).row_text(29);
        assert!(wide.contains("(←→ what, Tab format, ↑↓ repeats; .mid for MIDI) file: "), "{wide}");
        assert!(wide.trim_end().ends_with("export█"), "{wide}");
    }

    #[test]
    fn view_titles_keep_the_key_back_to_the_grid() {
        let full = view_title("Automation", "A long track name here", "A");
        assert_eq!(full, "Automation · A long track  A: grid");
        assert_eq!(full.chars().count(), usize::from(LEFT - 2));
        assert_eq!(view_title("Piano roll", "Bass", "v"), "Piano roll · Bass          v: grid");
        // Wide characters take two columns each.
        let wide = view_title("Automation", "鼓鼓鼓鼓鼓鼓鼓", "A");
        assert_eq!(wide, "Automation · 鼓鼓鼓鼓鼓鼓  A: grid");
        assert_eq!(screen::text_width(&wide), usize::from(LEFT - 2));
        let s = frame(&song_line_app());
        assert!(s.row_text(1).starts_with(" Piano roll · Synth"), "{}", s.row_text(1));
        assert!(s.row_text(1).contains("v: grid│"), "{}", s.row_text(1));
    }

    #[test]
    fn every_parameter_fits_its_panel_cell() {
        let mut specs: Vec<&ParamSpec> = vec![&VOLUME, &PAN];
        specs.extend(mix::MIX_PARAMS.iter());
        for kind in InstrumentKind::ALL {
            specs.extend((0..strip::track_param_count(kind)).filter_map(|i| track_param(kind, i)));
        }
        for spec in specs {
            assert!(spec.label.chars().count() <= 15, "{}", spec.label);
            for k in 0..=40 {
                let v = spec.from_unit(k as f32 / 40.0);
                for value in [v, spec.min, spec.max, spec.default, spec.nudge(v, -1, false)] {
                    let text = spec.format(value);
                    assert!(text.chars().count() <= 9, "{} = {text}", spec.label);
                }
            }
        }
    }

    #[test]
    fn the_piano_roll_shows_the_track_through_the_song() {
        let mut a = song_line_app();
        let s = frame(&a);
        let y = song_line_row(&s);
        let row = s.row_text(y);
        assert!(row.starts_with(" Song: A in 1 of 4 entries"), "{row}");
        assert_eq!(&row[row.find('│').unwrap() + '│'.len_utf8()..].trim_end(), &"A C B -");
        let x = |e: u16| LEFT + e * 2;
        assert_eq!(s.style_at(x(0), y), a.style(Role::Entry).bold(), "the edited pattern stands out");
        assert_eq!(s.style_at(x(1), y), a.style(Role::Dim));
        // The entry playing now is marked, whatever the track plays there.
        a.play_pos = Some(PlayPosition { entry: Some(2), pattern: 1, step: 0, pulse: 0 });
        let s = frame(&a);
        assert_eq!(s.style_at(x(2), y).bg, a.style(Role::PlayColumn).bg);
        assert_ne!(s.style_at(x(1), y).bg, a.style(Role::PlayColumn).bg);
        // The pitches end above it: the line takes one of the roll's rows.
        assert!(s.row_text(y - 1).contains('·'), "{}", s.row_text(y - 1));
        // A click edits the pattern the track plays in that entry.
        click(&mut a, Target::SongCell(1));
        assert_eq!((a.pattern, a.song_cursor), (2, 1));
        assert!(frame(&a).row_text(y).starts_with(" Song: C in 1 of 4 entries"), "{}", frame(&a).row_text(y));
        click(&mut a, Target::SongCell(2));
        assert_eq!(a.pattern, 1);
        click(&mut a, Target::SongCell(3));
        assert_eq!(a.pattern, 1, "a rest has no pattern to edit");
        // The right button only moves the song cursor: nothing is cued.
        let at = spot(&a, Target::SongCell(1));
        mouse(&mut a, MouseKind::Press(Button::Right), at);
        assert_eq!((a.pattern, a.song_cursor), (1, 1));
        assert!(a.status_text().unwrap().ends_with("rests in entry 4"), "{:?}", a.status_text());
        a.pattern = 5;
        assert!(frame(&a).row_text(y).starts_with(" Song: F in no entry"), "{}", frame(&a).row_text(y));
    }

    #[test]
    fn the_song_line_follows_the_playing_entry_and_leaves_small_views_alone() {
        let mut a = song_line_app();
        for _ in 4..100 {
            a.project.song.push(0);
        }
        let s = frame(&a);
        let y = song_line_row(&s);
        let cap = usize::from((s.width() - LEFT) / 2);
        assert!(a.hits.borrow().iter().any(|h| h.target == Target::SongCell(0)));
        assert!(!a.hits.borrow().iter().any(|h| h.target == Target::SongCell(cap)), "a screenful at a time");
        a.play_pos = Some(PlayPosition { entry: Some(cap as u16 + 1), pattern: 0, step: 0, pulse: 0 });
        frame(&a);
        let hits = a.hits.borrow().clone();
        let first = hits.iter().find(|h| h.y == y && matches!(h.target, Target::SongCell(_))).unwrap();
        assert_eq!(first.target, Target::SongCell(cap), "the page with the playing entry");
        // The automation view ends with it too.
        a.play_pos = None;
        keys(&mut a, &[Key::Char('A')]);
        assert!(a.auto_view);
        assert_eq!(song_line_row(&frame(&a)), y);
        // An empty song, or a view too small for it, has none.
        a.project.song.clear();
        let s = frame(&a);
        assert!(!(0..s.height()).any(|y| s.row_text(y).trim_start().starts_with("Song: ")));
        a.project.song.push(0);
        let mut s = Screen::new(110, MIN_H);
        a.draw(&mut s);
        assert!(!(0..s.height()).any(|y| s.row_text(y).trim_start().starts_with("Song: ")), "{MIN_H} rows");
    }

    #[test]
    fn the_grid_shows_where_each_track_plays() {
        let mut a = parted_app();
        a.project.pattern_lens[2] = 4;
        a.project.tracks[0].parts[1] = Part::Pattern(2);
        a.project.tracks[1].parts[2] = Part::Rest;
        a.play_pos = Some(PlayPosition { entry: Some(1), pattern: 0, step: 5, pulse: 30 });
        a.pattern = 0;
        assert_eq!((a.play_step(0), a.play_step(1)), (None, Some(5)));
        a.pattern = 2;
        assert_eq!((a.play_step(0), a.play_step(1)), (Some(1), None));
        // The step a track's own pattern played, once the engine says it.
        a.track_play[0] = Some((2, 0));
        assert_eq!(a.play_step(0), Some(0), "a swung step not yet played");
        a.track_play[1] = Some((2, 3));
        assert_eq!(a.play_step(1), None, "a following track keeps the entry's step");
        a.track_play = [None; MAX_TRACKS];
        a.play_pos = Some(PlayPosition { entry: Some(2), pattern: 0, step: 5, pulse: 30 });
        a.pattern = 0;
        assert_eq!((a.play_step(0), a.play_step(1)), (Some(5), None), "a resting track plays nothing");
        // Outside the song every track plays the cued pattern.
        a.play_pos = Some(PlayPosition { entry: None, pattern: 0, step: 3, pulse: 18 });
        assert_eq!((a.play_step(0), a.play_step(1)), (Some(3), Some(3)));
    }

    #[test]
    fn the_song_view_shows_markers() {
        let mut a = App::new(Project::new(), None, None, 48_000, "test".into());
        keys(&mut a, &[Key::Char('S')]);
        for _ in 0..6 {
            keys(&mut a, &[Key::Enter]);
        }
        let s = frame(&a);
        assert!(s.row_text(2).contains("No markers. m names the entry under the cursor."), "{}", s.row_text(2));
        a.project.set_marker(2, "verse").unwrap();
        a.project.set_marker(4, "chorus").unwrap();
        a.song_cursor = 3;
        let s = frame(&a);
        assert!(s.row_text(1).trim_end().ends_with("· no loop · in verse"), "{}", s.row_text(1));
        assert!(s.row_text(2).contains("|verse 3  |chorus 5"), "{}", s.row_text(2));
        assert!(s.row_text(3).contains(" A   A  |A   A  |A   A "), "{}", s.row_text(3));
        let mut wide = Screen::new(180, 30);
        a.draw(&mut wide);
        let keys_line = (0..30).map(|y| wide.row_text(y)).find(|r| r.contains("loop section")).unwrap_or_default();
        assert!(keys_line.contains("m marker  PgUp PgDn jump  = loop section"), "{keys_line}");
        click(&mut a, Target::Marker(1));
        assert_eq!(a.song_cursor, 4);
        a.song_cursor = 0;
        let s = frame(&a);
        assert!(!s.row_text(1).contains(" in "), "the start of the song has no marker: {}", s.row_text(1));
        // The export prompt names a loop region that is a section.
        a.export_source = Source::Region;
        a.project.loop_region = Some((2, 3));
        assert_eq!(a.export_source_label(), "section 'verse'");
        a.project.loop_region = Some((0, 3));
        assert_eq!(a.export_source_label(), "the start to 'chorus'");
        a.project.loop_region = Some((1, 3));
        assert_eq!(a.export_source_label(), "loop region");
        // A long name is cut in the prompt; the repeats after it are not.
        a.project.set_marker(2, &"漢".repeat(16)).unwrap();
        a.project.loop_region = Some((2, 3));
        a.mode = Mode::Prompt(PromptKind::Export, "x".into());
        let mut s = Screen::new(80, 24);
        a.draw(&mut s);
        let line = s.row_text(23);
        assert!(line.contains("…' ×") && line.contains(&format!("×{}]", a.export_loops)), "{line}");
    }

    #[test]
    fn quit_asks_when_dirty() {
        let mut a = app();
        keys(&mut a, &[Key::Char('q')]);
        assert!(a.quit);
        // Something unsaved before the session ends (a plugin's own
        // change) asks first after all.
        a.dirty = true;
        a.tick();
        assert!(!a.quit);
        assert_eq!(a.mode, Mode::Confirm(Confirm::Quit));
        keys(&mut a, &[Key::Char('y')]);
        a.tick();
        assert!(a.quit, "once asked");
        let mut a = app();
        keys(&mut a, &[Key::Char('T'), Key::Char('q')]);
        assert!(!a.quit);
        assert_eq!(a.mode, Mode::Confirm(Confirm::Quit));
        keys(&mut a, &[Key::Char('y')]);
        assert!(a.quit);
    }

    #[test]
    fn engine_receives_exactly_the_applied_edits() {
        let initial = Project::demo();
        let (tx, mut rx) = spsc::channel(8);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(initial.clone(), None, Some(link), 48_000, "test".into());
        // More commands than the queue holds, to exercise the backlog.
        let script = [
            Key::Enter,
            Key::Right,
            Key::Enter,
            Key::Char('.'),
            Key::Char('m'),
            Key::Down,
            Key::Char('s'),
            Key::Tab,
            Key::Right,
            Key::Right,
            Key::Down,
            Key::Left,
            Key::Char('T'),
            Key::Char('l'),
            Key::Char('a'),
            Key::Char('2'),
            Key::Down,
            Key::Right,
            Key::Tab,
            Key::Enter,
            Key::Char(' '),
            Key::Char('D'),
            Key::Char('y'),
            Key::Char('u'),
            Key::Char('u'),
            Key::Char('U'),
            Key::Char('/'),
            Key::Char('G'),
            Key::Char('u'),
            Key::Char('u'),
            Key::Char('u'),
        ];
        let mut mirror = initial;
        let drain = |rx: &mut spsc::Consumer<Command>, mirror: &mut Project| {
            while let Some(cmd) = rx.pop() {
                if let Command::Edit(e) = cmd {
                    assert_eq!(mirror.apply(e), Ok(e), "engine got an edit the project would change");
                }
            }
        };
        for k in script {
            a.handle_key(k);
            if a.link.as_ref().unwrap().backlog.len() > 3 {
                drain(&mut rx, &mut mirror);
                a.tick();
            }
        }
        for _ in 0..10 {
            a.tick();
            drain(&mut rx, &mut mirror);
        }
        for (m, p) in mirror.tracks.iter_mut().zip(&a.project.tracks) {
            m.name = p.name.clone();
        }
        assert_eq!(mirror, a.project);
    }

    #[test]
    fn export_to_a_mid_file_writes_midi_from_the_prompt() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-midi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        a.export_loops = 2;
        let path = dir.join("beat.mid");
        a.mode = Mode::Prompt(PromptKind::Export, path.display().to_string());
        // Pattern A, twice.
        keys(&mut a, &[Key::Right, Key::Enter]);
        assert!(a.status_text().unwrap().contains("pattern A ×2 as a MIDI file"), "{:?}", a.status_text());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes, crate::smf::write(&a.project, Source::Pattern(0), 2).unwrap());
        let back = crate::smf::read(&bytes).unwrap().project;
        assert_eq!(back.tempo, a.project.tempo);
        // More repeats than a MIDI file takes are refused, not cut.
        std::fs::remove_file(&path).unwrap();
        a.export_loops = crate::smf::MAX_LOOPS + 1;
        a.export_to(&path);
        assert!(a.status_text().unwrap().contains("at most 32 repeats, not 33"), "{:?}", a.status_text());
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_writes_a_valid_wav() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        a.export_loops = 1;
        a.export_format = SampleFormat::Pcm16;
        let path = dir.join("beat.wav");
        a.export_to(&path);
        let d = wav::decode(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!((d.channels, d.bits, d.sample_rate), (2, 16, 48_000));
        assert!(
            d.samples.len() / 2
                >= render::main_frames(&a.project, &RenderOptions { loops: 1, ..Default::default() }) as usize
        );
        assert!(a.status_text().unwrap().starts_with("Exported"), "{:?}", a.status_text());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_prompt_adds_extension() {
        let dir = std::env::temp_dir().join(format!("tinvo-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        keys(&mut a, &[Key::Char('T'), Key::Char('w')]);
        assert!(matches!(a.mode, Mode::Prompt(PromptKind::SaveAs, _)));
        a.mode = Mode::Prompt(PromptKind::SaveAs, dir.join("song").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(!a.dirty);
        let saved = dir.join("song.tvo");
        assert_eq!(a.path.as_deref(), Some(saved.as_path()));
        assert_eq!(Project::load(&saved).unwrap(), a.project);
        drop(a);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_never_writes_over_a_sample_the_project_plays() {
        let dir = std::env::temp_dir().join(format!("tinvo-save-sample-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let kick = dir.join("kick.wav");
        wav::write_file(&kick, &[0.5; 480], 1, 48_000, SampleFormat::Float32).unwrap();
        let before = std::fs::read(&kick).unwrap();
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Sampler)).unwrap();
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.track = a.project.tracks.len() - 1;
        a.mode = Mode::Prompt(PromptKind::LoadSample, kick.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.project.tracks[a.track].sample.is_some(), "{:?}", a.status_text());
        // Named as it is, or spelled another way.
        for name in [kick.clone(), dir.join(".").join("kick.wav")] {
            a.save_to(name.clone());
            assert_eq!(
                a.status_text(),
                Some(format!("Not saved: {} is a sample the project plays", name.display()).as_str())
            );
        }
        // Save As keeps to .tvo files.
        a.mode = Mode::Prompt(PromptKind::SaveAs, dir.join("song.txt").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(
            a.status_text(),
            Some(format!("Not saved: {} is not a .tvo file", dir.join("song.txt").display()).as_str())
        );
        assert!(!dir.join("song.txt").exists() && a.path.is_none());
        assert_eq!(std::fs::read(&kick).unwrap(), before, "the sample is untouched");
        // A project opened under another name saves there again.
        let other = dir.join("song.txt");
        a.save_to(other.clone());
        assert_eq!(a.path.as_deref(), Some(other.as_path()));
        a.mode = Mode::Prompt(PromptKind::SaveAs, other.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some(format!("Saved {}", other.display()).as_str()));
        drop(a);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saving_takes_the_file_s_lock_and_refuses_one_held_elsewhere() {
        let dir = std::env::temp_dir().join(format!("tinvo-save-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a_tvo, b_tvo) = (dir.join("a.tvo"), dir.join("b.tvo"));
        let mut a = app();
        a.save_to(a_tvo.clone());
        assert_eq!(a.lock.as_ref().map(Lock::project), Some(a_tvo.as_path()));
        assert!(matches!(Lock::acquire(&a_tvo), Err(lock::Error::Held(_))), "held while the session has it");
        // Saving again, also by another spelling of the path, keeps it.
        a.save_to(a_tvo.clone());
        a.save_to(dir.join(".").join("a.tvo"));
        assert_eq!(a.status_text(), Some(format!("Saved {}", dir.join(".").join("a.tvo").display()).as_str()));
        assert_eq!(a.lock.as_ref().map(Lock::project), Some(a_tvo.as_path()));
        // A file another session holds is not written.
        let other = Lock::acquire(&b_tvo).unwrap();
        keys(&mut a, &[Key::Enter]);
        a.save_to(b_tvo.clone());
        assert!(a.status_text().unwrap().starts_with("Not saved: "), "{:?}", a.status_text());
        assert!(!b_tvo.exists() && a.dirty);
        drop(other);
        // Saving under a new name moves the lock: the old file is free.
        a.save_to(b_tvo.clone());
        assert!(b_tvo.exists() && !a.dirty);
        assert_eq!(a.lock.as_ref().map(Lock::project), Some(b_tvo.as_path()));
        drop(Lock::acquire(&a_tvo).expect("the old file is free"));
        // Also when the new file cannot be locked (a directory is in the
        // lock's way): it is saved, the old one is let go of.
        let c_tvo = dir.join("c.tvo");
        std::fs::create_dir(dir.join("c.tvo.lock")).unwrap();
        keys(&mut a, &[Key::Enter]);
        a.save_to(c_tvo.clone());
        assert!(c_tvo.exists() && !a.dirty && a.lock.is_none());
        assert!(a.status_text().unwrap().contains("another session could open it too"), "{:?}", a.status_text());
        drop(Lock::acquire(&b_tvo).expect("the old file is free"));
        drop(a);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sessions_lock_their_project_and_untitled_ones_take_a_free_slot() {
        let dir = std::env::temp_dir().join(format!("tinvo-session-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = dir.join("state");
        let song = dir.join("song.tvo");
        std::fs::create_dir_all(&dir).unwrap();
        let (base, held, news) = session_lock(Some(&song), Some(&state)).unwrap();
        assert_eq!((base.as_deref(), news), (Some(song.as_path()), None));
        let err = session_lock(Some(&song), Some(&state)).err().unwrap();
        assert!(err.contains("is open in another TINVO session"), "{err}");
        drop(held);
        // Untitled sessions: the first free slot, made in the state
        // directory; a free slot with an autosave first.
        let (one, l1, _) = session_lock(None, Some(&state)).unwrap();
        assert_eq!(one, Some(state.join("untitled.tvo")));
        let (two, l2, _) = session_lock(None, Some(&state)).unwrap();
        assert_eq!(two, Some(state.join("untitled-2.tvo")));
        std::fs::write(state.join("untitled-3.tvo.autosave"), "left by a crash").unwrap();
        drop(l1);
        let (three, l3, _) = session_lock(None, Some(&state)).unwrap();
        assert_eq!(three, Some(state.join("untitled-3.tvo")), "the crashed session's slot");
        let (again, l1, _) = session_lock(None, Some(&state)).unwrap();
        assert_eq!(again, Some(state.join("untitled.tvo")));
        assert_eq!(session_lock(None, None).unwrap().0, None, "no state directory, no autosave");
        drop((l1, l2, l3));
        // Without its lock, a session neither autosaves nor recovers.
        let other = dir.join("other.tvo");
        std::fs::write(dir.join("other.tvo.lock"), "someone's notes").unwrap();
        let (base, held, news) = session_lock(Some(&other), Some(&state)).unwrap();
        assert!(base.is_none() && held.is_none(), "no autosave to share");
        assert!(news.unwrap().ends_with("another session could open it too, and it is not autosaved."));
        // An autosave is not opened as a project.
        let err = session_lock(Some(&dir.join("song.tvo.autosave")), Some(&state)).err().unwrap();
        assert!(err.ends_with("is an autosave: open its project to recover it"), "{err}");
        // Nor when its state directory cannot be made.
        let blocked = dir.join("a-file");
        std::fs::write(&blocked, "").unwrap();
        let (base, held, news) = session_lock(None, Some(&blocked.join("state"))).unwrap();
        assert!(base.is_none() && held.is_none() && news.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn device_picker_asks_the_run_loop_for_the_chosen_output() {
        let mut a = app();
        let d = |id: &str, name: &str| Device { id: id.into(), name: name.into(), is_default: id == "{a}" };
        let devices = vec![d("{a}", "Speakers"), d("{b}", "Headphones")];
        a.audio_config = StreamConfig { device: Some("{b}".into()), low_latency: false };
        a.open_device_picker(devices.clone(), Vec::new());
        let Mode::Devices(p) = &a.mode else { panic!("picker not shown") };
        assert_eq!(p.cursor, 2, "starts on the device in use");
        keys(&mut a, &[Key::Up, Key::Up, Key::Up, Key::Tab, Key::Enter]);
        assert_eq!(a.mode, Mode::Normal);
        assert_eq!(a.take_audio_request(), Some(StreamConfig { device: None, low_latency: true }));
        assert_eq!(a.take_audio_request(), None);

        a.open_device_picker(devices, Vec::new());
        keys(&mut a, &[Key::Down, Key::Down, Key::Down, Key::Enter]);
        assert_eq!(a.take_audio_request(), Some(StreamConfig { device: Some("{b}".into()), low_latency: false }));

        a.open_device_picker(Vec::new(), Vec::new());
        keys(&mut a, &[Key::Down, Key::Esc]);
        assert_eq!((a.mode.clone(), a.take_audio_request()), (Mode::Normal, None));
    }

    #[test]
    fn the_input_page_chooses_where_recordings_come_from() {
        let mut a = app();
        let d = |id: &str, name: &str| Device { id: id.into(), name: name.into(), is_default: false };
        let inputs = vec![d("{m}", "Microphone"), d("{l}", "Line in")];
        a.open_device_picker(vec![d("{a}", "Speakers")], inputs.clone());
        // Tab is low latency on the output page only.
        keys(&mut a, &[Key::Right, Key::Tab, Key::Down, Key::Down, Key::Enter]);
        assert_eq!(a.input_device.as_deref(), Some("{l}"));
        assert_eq!(a.take_audio_request(), None, "choosing an input leaves the output alone");
        assert!(a.status_text().unwrap().contains("Line in"));
        a.open_device_picker(Vec::new(), inputs);
        let Mode::Devices(p) = &a.mode else { panic!("picker not shown") };
        assert_eq!((p.input_cursor, p.low_latency), (2, false));
        // Left switches pages too; entry 0 is the system default.
        keys(&mut a, &[Key::Left, Key::Up, Key::Up, Key::Enter]);
        assert_eq!(a.input_device, None);
        assert!(a.status_text().unwrap().contains("system default"));
    }

    #[test]
    fn recording_needs_a_sampler_track() {
        let mut a = app();
        a.track = 0; // kick
        a.toggle_recording();
        assert!(!a.recording());
        assert!(a.status_text().unwrap().contains("sampler"));
        a.song_view = true;
        a.toggle_recording();
        assert!(!a.recording());
    }

    /// Records into a sampler track on this machine's default input, with
    /// tracks inserted and removed meanwhile; skipped without an input.
    #[test]
    fn recording_loads_the_take_into_its_track_as_one_undo_step() {
        let _alone = crate::audio::devices_to_myself();
        let dir = std::env::temp_dir().join(format!("tinvo-app-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        a.path = Some(dir.join("song.tvo"));
        keys(&mut a, &[Key::Char('a'), Key::Char('7')]);
        let sampler = a.track_count() - 1;
        a.project.tracks[sampler].name = "Vox".into();
        a.track = sampler;
        a.toggle_recording();
        if !a.recording() {
            eprintln!("no input device; skipping: {:?}", a.status_text());
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        // The take follows its track while others come and go.
        assert!(a.edit(Edit::InsertTrack { index: 0, kind: InstrumentKind::Kick }));
        assert!(a.edit(Edit::RemoveTrack(1)));
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(300) {
            a.tick();
            std::thread::sleep(Duration::from_millis(16));
        }
        a.track = 0;
        keys(&mut a, &[Key::Char('I')]);
        assert!(!a.recording());
        let t = a.project.tracks.iter().position(|t| t.name == "Vox").unwrap();
        assert_eq!(a.track, t, "the recorded track is selected");
        let file = dir.join("song-Vox-01.wav");
        assert_eq!(a.project.tracks[t].sample.as_deref().map(PathBuf::from), Some(file.clone()));
        assert!(a.bank.contains_key(&file.to_string_lossy().into_owned()));
        assert!(a.status_text().unwrap().contains("Recorded"), "{:?}", a.status_text());
        a.undo();
        assert_eq!(a.project.tracks[t].sample, None);
        assert!(file.exists(), "undo keeps the file");
        // Ending under a prompt, the take loads into its track and leaves
        // the selection the prompt is about.
        a.track = t;
        a.toggle_recording();
        assert!(a.recording());
        // Some audio first: a take ended before the device delivered any
        // is empty, which no track can load.
        let begin = Instant::now();
        while begin.elapsed() < Duration::from_millis(200) {
            a.tick();
            std::thread::sleep(Duration::from_millis(16));
        }
        a.track = 0;
        a.mode = Mode::Prompt(PromptKind::Rename, "Kick 2".into());
        a.finish_take(true, None);
        assert_eq!(a.track, 0);
        assert_eq!(
            a.project.tracks[t].sample.as_deref().map(PathBuf::from),
            Some(dir.join("song-Vox-02.wav")),
            "{:?}",
            a.status_text()
        );
        keys(&mut a, &[Key::Enter]);
        assert_eq!((a.project.tracks[0].name.as_str(), a.project.tracks[t].name.as_str()), ("Kick 2", "Vox"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_follows_its_track_through_insertions_and_removals() {
        let ins = |index| Edit::InsertTrack { index, kind: InstrumentKind::Kick };
        assert_eq!(follow_track(Some(3), &ins(0)), Some(4));
        assert_eq!(follow_track(Some(3), &ins(3)), Some(4), "inserted at its place: it moves down");
        assert_eq!(follow_track(Some(3), &ins(4)), Some(3));
        assert_eq!(follow_track(Some(3), &Edit::RemoveTrack(1)), Some(2));
        assert_eq!(follow_track(Some(3), &Edit::RemoveTrack(3)), None, "its track is gone");
        assert_eq!(follow_track(Some(3), &Edit::RemoveTrack(5)), Some(3));
        assert_eq!(follow_track(Some(3), &Edit::AddTrack(InstrumentKind::Kick)), Some(3));
        assert_eq!(follow_track(None, &ins(0)), None);
    }

    /// Drives the real output on this machine's devices; skips where there
    /// is no audio device (as on CI runners).
    #[test]
    fn output_opens_switches_and_falls_back_on_real_devices() {
        let _alone = crate::audio::devices_to_myself();
        let mut a = app();
        let mut out = Output::new(StreamConfig::default(), None, None);
        if out.open(&mut a).is_err() {
            eprintln!("no audio device; skipping");
            return;
        }
        assert!(a.link.is_some() && out.stream.is_some() && !out.fallback);
        let devices = audio::output_devices().unwrap();
        for d in &devices {
            a.audio_request = Some(StreamConfig { device: Some(d.id.clone()), low_latency: false });
            out.poll(&mut a);
            assert_eq!(a.audio_config.device.as_deref(), Some(d.id.as_str()));
            if let Some(stream) = &out.stream {
                assert!(!out.fallback);
                assert_eq!(stream.info().device, d.name);
                assert!(a.status_text().unwrap().contains(&d.name), "{:?}", a.status_text());
            }
        }
        a.audio_request = Some(StreamConfig { device: Some("{no such device}".into()), low_latency: false });
        out.poll(&mut a);
        assert!(out.fallback && out.stream.is_some() && a.link.is_some());
        assert!(a.status_text().unwrap().contains("chosen device missing"));
        // Playing on the fallback, the check finds the device still missing.
        out.next_check = Instant::now();
        out.poll(&mut a);
        assert!(out.fallback && out.stream.is_some());
    }

    fn note_on(note: u8, velocity: u8) -> Message {
        Message::NoteOn { channel: 0, note, velocity }
    }

    fn note_off(note: u8) -> Message {
        Message::NoteOff { channel: 0, note }
    }

    #[test]
    fn step_entry_writes_notes_and_chords_at_the_cursor() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.step, a.pattern) = (bass, 3, 0);
        // Without step entry, notes only play (in the engine).
        a.midi_message(note_on(50, 90));
        a.midi_message(note_off(50));
        assert_eq!(a.step, 3);
        let before = a.project.tracks[bass].steps[0][3];

        keys(&mut a, &[Key::Char('R')]);
        assert!(a.step_entry);
        a.midi_message(note_on(64, 90));
        a.midi_message(note_on(60, 70));
        a.midi_message(note_on(67, 50));
        assert_eq!(a.step, 3, "the cursor waits until every key is up");
        a.midi_message(note_off(60));
        a.midi_message(note_off(64));
        a.midi_message(note_off(67));
        assert_eq!(a.step, 4);
        let s = a.project.tracks[bass].steps[0][3].unwrap();
        assert_eq!(s.notes().collect::<Vec<_>>(), [60, 64, 67]);
        assert_eq!(s.velocity, 90, "the first key's velocity");
        // One chord is one undo step.
        a.undo();
        assert_eq!(a.project.tracks[bass].steps[0][3], before);
        a.redo();
        assert_eq!(a.project.tracks[bass].steps[0][3], Some(s));

        // A single note at the next step; wrapping at the pattern end.
        a.step = a.pattern_len() - 1;
        a.midi_message(note_on(48, 127));
        a.midi_message(note_off(48));
        assert_eq!(a.step, 0);
        let last = a.project.tracks[bass].steps[0][a.pattern_len() - 1].unwrap();
        assert_eq!((last.note, last.velocity, last.chord), (48, 127, [0; MAX_CHORD - 1]));
        // A release with no press (the key was down before R) is ignored.
        a.midi_message(note_off(30));
        assert_eq!(a.step, 0);
    }

    #[test]
    fn a_chord_moved_to_another_step_is_an_undo_step_of_its_own() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.step, a.pattern) = (bass, 3, 0);
        let before = |a: &App, i: usize| a.project.tracks[bass].steps[0][i];
        let (three, four) = (before(&a, 3), before(&a, 4));
        keys(&mut a, &[Key::Char('R')]);
        a.midi_message(note_on(60, 90));
        keys(&mut a, &[Key::Right]);
        a.midi_message(note_on(64, 90));
        a.midi_message(note_off(60));
        a.midi_message(note_off(64));
        let notes = |a: &App, i: usize| before(a, i).map(|s| s.notes().collect::<Vec<_>>());
        assert_eq!((notes(&a, 3), notes(&a, 4)), (Some(vec![60]), Some(vec![60, 64])));
        a.undo();
        assert_eq!((notes(&a, 3), before(&a, 4)), (Some(vec![60]), four));
        a.undo();
        assert_eq!((before(&a, 3), before(&a, 4)), (three, four));
        a.redo();
        a.redo();
        assert_eq!((notes(&a, 3), notes(&a, 4)), (Some(vec![60]), Some(vec![60, 64])));
    }

    /// An editor with a synth holding `steps` from the first step on, and
    /// the scale typed in.
    fn in_scale(scale: &str, steps: &[&[u8]]) -> App {
        let mut p = Project::starter();
        for (i, notes) in steps.iter().enumerate() {
            p.tracks[3].steps[0][i] = Some(Step::new(60, 100, 1).with_notes(notes));
        }
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.track = 3;
        if !scale.is_empty() {
            type_scale(&mut a, scale);
        }
        a
    }

    fn type_scale(a: &mut App, text: &str) {
        a.handle_key(Key::Char('h'));
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Scale, String::new()));
        text.chars().for_each(|c| a.handle_key(Key::Char(c)));
        a.handle_key(Key::Enter);
        assert_eq!(a.mode, Mode::Normal);
    }

    fn notes_at(a: &App, step: usize) -> Vec<u8> {
        a.project.tracks[a.track].steps[a.pattern][step].map_or(Vec::new(), |s| s.notes().collect())
    }

    #[test]
    fn a_scale_is_set_and_taken_off_as_undo_steps() {
        let mut a = in_scale("", &[&[60], &[61], &[63, 66]]);
        type_scale(&mut a, "a MINOR");
        let name = |a: &App| a.project.scale.map(Scale::name);
        assert_eq!(name(&a).as_deref(), Some("A minor"));
        let status = "Scale A minor: 3 notes of Synth's pattern A outside it (h, then fit, moves them)";
        assert_eq!(a.status_text(), Some(status));
        assert_eq!((a.undo.len(), a.dirty, notes_at(&a, 1)), (1, true, vec![61]));
        type_scale(&mut a, "F# dorian");
        type_scale(&mut a, "off");
        assert_eq!((name(&a), a.status_text(), a.undo.len()), (None, Some("No scale"), 3));
        a.undo();
        assert_eq!((name(&a).as_deref(), a.status_text()), (Some("F# dorian"), Some("Undid scale")));
        a.undo();
        assert_eq!(name(&a).as_deref(), Some("A minor"));
        a.redo();
        assert_eq!(name(&a).as_deref(), Some("F# dorian"));
        // The same again, nothing, or something wrong is no step.
        type_scale(&mut a, "gbm dorian");
        assert!(a.status_text().unwrap().starts_with("Not changed: give one scale"), "{:?}", a.status_text());
        type_scale(&mut a, "gb dorian");
        type_scale(&mut a, "");
        a.dirty = false;
        type_scale(&mut a, "A blues");
        assert!(a.status_text().unwrap().starts_with("Not changed: blues is no key"), "{:?}", a.status_text());
        assert_eq!((name(&a).as_deref(), a.undo.len(), a.redo.len(), a.dirty), (Some("F# dorian"), 2, 1, false));
        // Any view has it, and the prompt says what is set.
        for view in ['S', '\'', 'A'] {
            keys(&mut a, &[Key::Char(view), Key::Char('h')]);
            assert!(frame(&a).row_text(29).contains("Scale [F# dorian]"), "{view}: {}", frame(&a).row_text(29));
            keys(&mut a, &[Key::Esc, Key::Char(view)]);
        }
    }

    #[test]
    fn the_pitch_keys_keep_to_the_scale() {
        for roll in [false, true] {
            let mut a = in_scale("C major", &[&[64], &[61], &[60, 64, 67], &[127]]);
            if roll {
                keys(&mut a, &[Key::Char('v')]);
                assert!(a.roll_active());
            }
            keys(&mut a, &[Key::Char('.')]);
            assert_eq!(notes_at(&a, 0), [65]);
            keys(&mut a, &[Key::Char(','), Key::Char(','), Key::Char(',')]);
            assert_eq!(notes_at(&a, 0), [60]);
            assert_eq!(a.undo.len(), 2, "quick presses are one undo step, as ever");
            keys(&mut a, &[Key::Char('>')]);
            assert_eq!(notes_at(&a, 0), [72], "an octave is an octave");
            keys(&mut a, &[Key::Right, Key::Char('>'), Key::Char('<'), Key::Char('.')]);
            assert_eq!(notes_at(&a, 1), [62]);
            keys(&mut a, &[Key::Right, Key::Char('.')]);
            assert_eq!(notes_at(&a, 2), [62, 65, 69], "C major to D minor");
            keys(&mut a, &[Key::Right, Key::Char('.')]);
            assert_eq!(notes_at(&a, 3), [127]);
            // An empty step: what the next one placed will be.
            if !roll {
                keys(&mut a, &[Key::Right, Key::Char(','), Key::Enter]);
                assert_eq!(notes_at(&a, 4), [125]);
            }
        }
        let mut a = in_scale("", &[&[64], &[60, 64, 67]]);
        keys(&mut a, &[Key::Char('.'), Key::Char('.'), Key::Right, Key::Char('.')]);
        assert_eq!((notes_at(&a, 0), notes_at(&a, 1)), (vec![66], vec![61, 65, 68]), "semitones without one");
    }

    #[test]
    fn a_scale_leaves_drums_and_kits_alone() {
        let mut a = in_scale("C major", &[]);
        let place = crate::slice::placements(&[0, 100], 200);
        a.project.tracks.push(TrackData {
            zones: place.iter().map(|&place| ZoneData { place, path: "a.wav".into() }).collect(),
            ..TrackData::new(InstrumentKind::Sampler)
        });
        a.brushes.push(Step::new(36, 100, 1));
        let off = a.style(Role::OffScale);
        for track in [0, 4] {
            (a.track, a.step) = (track, 0);
            keys(&mut a, &[Key::Enter]);
            let note = notes_at(&a, 0)[0];
            keys(&mut a, &[Key::Char('.')]);
            assert_eq!(notes_at(&a, 0), [note + 1], "track {track}");
            type_scale(&mut a, "fit");
            assert_eq!(notes_at(&a, 0), [note + 1]);
            assert!(a.status_text().unwrap().contains("plays no pitches"), "{:?}", a.status_text());
            a.step = 1;
            assert_ne!(frame(&a).style_at(LEFT, 2 + track as u16), off);
        }
        // The slices' roll is as it was, too.
        keys(&mut a, &[Key::Char('v')]);
        assert!(a.roll_active() && (2..20).all(|y| !frame(&a).row_text(y).contains('•')));
        // Chords there are the plain cycle.
        a.step = 0;
        keys(&mut a, &[Key::Char('c'), Key::Char('c'), Key::Char('c')]);
        assert_eq!(notes_at(&a, 0), [37, 41, 44, 47]);
    }

    #[test]
    fn the_chord_key_builds_the_scale_s_chords() {
        let cycle = |scale: &str, note: u8| -> Vec<String> {
            let mut a = in_scale(scale, &[&[note]]);
            let mut names = Vec::new();
            loop {
                keys(&mut a, &[Key::Char('c')]);
                let s = a.project.tracks[3].steps[0][0].unwrap();
                assert_eq!(s.note, note);
                if s.note_count() == 1 || names.len() > CHORDS.len() {
                    return names;
                }
                let summary = step_summary(&s, !scale.is_empty());
                names.push(summary.split(' ').next().unwrap()[note_name(note).len()..].to_string());
            }
        };
        let plain = ["maj", "min", "7", "m7", "maj7", "sus4"];
        assert_eq!(cycle("", 60), plain);
        assert_eq!(cycle("C major", 60), ["maj", "maj7", "sus4"]);
        assert_eq!(cycle("C major", 62), ["min", "m7", "sus4"]);
        assert_eq!(cycle("C major", 65), ["maj", "maj7"]);
        assert_eq!(cycle("C major", 67), ["maj", "7", "sus4"]);
        assert_eq!(cycle("C major", 71), ["dim", "m7b5"], "the seventh degree has chords of its own");
        assert_eq!(cycle("A harmonic", 69), ["min", "mMaj7", "sus4"]);
        assert_eq!(cycle("A harmonic", 68), ["dim", "aug", "dim7"]);
        assert_eq!(cycle("C major", 61), plain, "on a note outside it, as without a scale");
        // Every note of a seven-note scale has a chord.
        for scale in ["C major", "C minor", "C harmonic", "C dorian", "C mixolydian"] {
            let k = Scale::parse(scale).unwrap().unwrap();
            for note in (60..72).filter(|&n| k.contains(n)) {
                assert!(cycle(scale, note).len() >= 2, "{scale} {note}");
            }
        }
        // A note a pentatonic has no chord on stays one, and says so.
        assert_eq!(cycle("C pentatonic", 64), [""; 0]);
        let mut a = in_scale("C pentatonic", &[&[64]]);
        keys(&mut a, &[Key::Char('c')]);
        assert_eq!(a.status_text(), Some("C pentatonic has no chord on E4"));
        // From a chord partly outside, on to the next one inside.
        let mut a = in_scale("C major", &[&[60, 64, 67, 70]]);
        keys(&mut a, &[Key::Char('c')]);
        assert_eq!(notes_at(&a, 0), [60, 64, 67, 71]);
    }

    #[test]
    fn notes_outside_the_scale_move_into_it_as_one_undo_step() {
        let steps: [&[u8]; 4] = [&[61], &[60, 64, 70], &[62], &[66]];
        let mut a = in_scale("", &steps);
        a.edit(Edit::SetPatternLength { pattern: 0, len: 3 });
        a.edit(Edit::SetStep { track: 0, pattern: 0, step: 0, value: Some(Step::new(61, 100, 1)) });
        let before = a.project.clone();
        let undone = a.undo.len();
        type_scale(&mut a, "fit");
        assert!(a.status_text().unwrap().starts_with("Not changed: no scale"));
        type_scale(&mut a, "C major fit");
        assert_eq!(a.status_text(), Some("Scale C major: moved 2 notes of Synth's pattern A into it"));
        let now = |a: &App| (0..4).map(|i| notes_at(a, i)).collect::<Vec<_>>();
        assert_eq!(now(&a), [vec![60], vec![60, 64, 69], vec![62], vec![66]], "not past the pattern's end");
        assert_eq!(a.project.tracks[0].steps, before.tracks[0].steps, "nor on another track");
        assert_eq!(a.undo.len(), undone + 1, "with the scale");
        let after = a.project.clone();
        a.undo();
        assert_eq!((&a.project, a.status_text()), (&before, Some("Undid notes into the scale")));
        a.redo();
        assert_eq!(a.project, after);
        // Into the scale there is.
        type_scale(&mut a, "B major");
        assert!(a.status_text().unwrap().contains("4 notes of Synth's pattern A outside"), "{:?}", a.status_text());
        type_scale(&mut a, "FIT");
        assert_eq!(now(&a), [vec![59], vec![59, 64, 68], vec![61], vec![66]]);
        let steps = a.undo.len();
        type_scale(&mut a, "fit");
        assert_eq!(a.status_text(), Some("Scale B major: moved 0 notes of Synth's pattern A into it"));
        assert_eq!(a.undo.len(), steps);
    }

    #[test]
    fn the_roll_and_the_grid_mark_what_is_outside_the_scale() {
        let steps: [&[u8]; 4] = [&[60], &[61], &[60, 63], &[62]];
        let plain = frame(&in_scale("", &steps));
        let mut a = in_scale("C major", &steps);
        a.step = 3;
        for theme in theme_mod::BUILT_IN {
            a.theme = Theme::built_in(theme).unwrap();
            let s = frame(&a);
            let at = |i: u16| s.style_at(LEFT + i * CELL, 5);
            let outside = a.style(Role::OffScale);
            assert_eq!((at(0), at(1), at(2)), (a.style(Role::Note), outside, outside.bold()), "the third is a chord");
        }
        assert_eq!(plain.style_at(LEFT + CELL, 5), Theme::default().get(Role::Note));
        a.theme = Theme::default();
        a.project.tracks[3].mute = true;
        assert_eq!(frame(&a).style_at(LEFT + CELL, 5), a.style(Role::OffScale), "readable on a muted track");
        // Readable while it plays too, where the column is pale.
        a.theme = Theme::built_in("light").unwrap();
        a.project.tracks[3].mute = false;
        for (step, role) in [(0u8, Role::Note), (1, Role::OffScale)] {
            a.play_pos = Some(PlayPosition { entry: None, pattern: 0, step, pulse: 6 * u16::from(step) });
            let played = frame(&a).style_at(LEFT + u16::from(step) * CELL, 5);
            let bg = if role == Role::Note { Role::PlayColumn } else { role };
            assert_eq!(played, Style { bg: a.style(bg).bg, ..a.style(role) });
        }
        a.play_pos = None;
        a.theme = Theme::default();

        keys(&mut a, &[Key::Home, Key::Char('v')]);
        a.roll_note = 61;
        let s = frame(&a);
        let row = |name: &str| (2..20).find(|&y| s.row_text(y).trim_start().starts_with(name)).unwrap();
        for (name, marked) in [("C4 ", false), ("C4•", true), ("C#4", false), ("D4•", true)] {
            let there = (2..20).any(|y| s.row_text(y).trim_start().starts_with(name));
            assert_eq!(there, marked || name == "C#4", "{name}");
        }
        assert!(s.row_text(row("C#4")).contains("□□□") && !s.row_text(row("C#4")).contains('•'));
        assert!(s.row_text(row("C4•")).contains("■■■"));
        assert_eq!(s.style_at(LEFT + CELL, row("C#4")), a.style(Role::OffScale));
        assert_eq!(s.style_at(LEFT - 2, row("D4•")), a.style(Role::InScale));
        let empty = |name: &str| s.style_at(LEFT + 5 * CELL, row(name)).fg;
        assert_eq!((empty("C#4"), empty("D4•")), (a.style(Role::BlackKey).fg, a.style(Role::Dim).fg));
        // The row under the cursor has its mark, and in E major the black
        // keys' rows are the ones to see.
        a.roll_note = 64;
        type_scale(&mut a, "E major");
        let s = frame(&a);
        let row = |name: &str| (2..20).find(|&y| s.row_text(y).trim_start().starts_with(name)).unwrap();
        assert_eq!(s.style_at(LEFT - 4, row("E4•")), a.style(Role::PitchCursor));
        let empty = |name: &str| s.style_at(LEFT + 5 * CELL, row(name)).fg;
        assert_eq!((empty("F#4•"), empty("F4")), (a.style(Role::Dim).fg, a.style(Role::BlackKey).fg));
    }

    #[test]
    fn the_header_shows_the_scale_where_it_fits() {
        let mut a = in_scale("F# minor-pentatonic", &[]);
        a.dirty = true;
        a.step_entry = true;
        let top = |a: &App, w: u16| {
            let mut s = Screen::new(w, MIN_H);
            a.draw(&mut s);
            s.row_text(0)
        };
        for w in [MIN_W, 80, 100, 120, 160] {
            let line = top(&a, w);
            assert_eq!(line.contains("F# minor-pentatonic"), w >= 100, "{w}: {line}");
            assert!(line.contains("REC") && line.contains('*'), "{w}: {line}");
        }
        assert!(top(&a, 160).contains(" in 4/4  F# minor"), "{}", top(&a, 160));
        // A click on it asks for another.
        let hit = a.hits.borrow().iter().find(|h| h.target == Target::Scale).copied().unwrap();
        a.handle_mouse(Mouse { kind: MouseKind::Press(Button::Left), x: hit.x + 1, y: 0 });
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Scale, String::new()));
        keys(&mut a, &[Key::Esc]);
        type_scale(&mut a, "off");
        a.step_entry = false;
        let without = top(&a, 100);
        assert!(without.contains("swing 50%") && !a.hits.borrow().iter().any(|h| h.target == Target::Scale));
    }

    #[test]
    fn notes_from_a_keyboard_are_written_as_played_whatever_the_scale() {
        let mut a = in_scale("C major", &[]);
        a.step = 0;
        keys(&mut a, &[Key::Char('R')]);
        for n in [61, 66] {
            a.midi_message(note_on(n, 90));
        }
        for n in [61, 66] {
            a.midi_message(note_off(n));
        }
        assert_eq!(notes_at(&a, 0), [61, 66]);
    }

    /// Taps the tempo at these milliseconds from now.
    fn tap_at(a: &mut App, start: Instant, times: &[u64]) {
        for &ms in times {
            a.tap_tempo(start + Duration::from_millis(ms));
        }
    }

    #[test]
    fn taps_set_the_tempo_as_one_undo_step() {
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::default()));
        let mut a = App::new(Project::starter(), None, Some(link), 48_000, "test".into());
        let start = Instant::now();
        tap_at(&mut a, start, &[0, 600]);
        assert_eq!((a.project.tempo, a.undo.len(), a.dirty), (120.0, 0, false));
        assert_eq!(a.status_text(), Some("Tap 2: go on with the beat, tap 3 sets the tempo"));
        tap_at(&mut a, start, &[1200]);
        assert_eq!(a.project.tempo, 100.0);
        // Slower than quick nudges of a value join, and still one step.
        tap_at(&mut a, start, &[2500, 3800, 5100, 6400]);
        assert_eq!((a.project.tempo, a.undo.len()), (46.0, 1));
        assert_eq!(a.status_text(), Some("Tempo 46 BPM from 7 taps"));
        let sent = std::iter::from_fn(|| rx.pop())
            .filter_map(|c| if let Command::Edit(Edit::SetTempo(bpm)) = c { Some(bpm) } else { None });
        assert_eq!(sent.last(), Some(46.0), "the engine plays at it");
        a.undo();
        assert_eq!(a.project.tempo, 120.0);
        a.redo();
        assert_eq!(a.project.tempo, 46.0);
        // After an undo or another edit, the run goes on in a new step.
        tap_at(&mut a, start, &[7000, 7600, 8200, 8800, 9400]);
        assert_eq!(a.undo.len(), 2);
        a.edit(Edit::SetSwing(60.0));
        tap_at(&mut a, start, &[9800, 10_200, 10_600, 11_000, 11_400, 11_800]);
        assert_eq!((a.project.tempo, a.undo.len()), (150.0, 4));
        // So does a run after a pause.
        tap_at(&mut a, start, &[20_000, 20_500]);
        assert_eq!(a.project.tempo, 150.0);
        tap_at(&mut a, start, &[21_000]);
        assert_eq!((a.project.tempo, a.undo.len()), (120.0, 5));
        // As fast as it goes, and no step where nothing changes.
        tap_at(&mut a, start, &[30_000, 30_120, 30_240]);
        assert_eq!(a.project.tempo, crate::engine::MAX_TEMPO);
        assert_eq!(a.status_text(), Some("Tempo 300 BPM from 3 taps"));
        let steps = a.undo.len();
        tap_at(&mut a, start, &[40_000, 40_200, 40_400, 40_600]);
        assert_eq!(a.undo.len(), steps);
    }

    #[test]
    fn a_held_tap_key_sets_no_tempo() {
        let mut a = app();
        let (tempo, start) = (a.project.tempo, Instant::now());
        tap_at(&mut a, start, &[0, 500, 533, 566, 600]);
        assert_eq!((a.project.tempo, a.undo.len()), (tempo, 0));
        // Two taps, the second held: what its first repeat set goes again.
        tap_at(&mut a, start, &[10_000, 10_700, 11_200]);
        assert_ne!(a.project.tempo, tempo);
        tap_at(&mut a, start, &[11_233]);
        assert_eq!((a.project.tempo, a.undo.len()), (tempo, 0));
        // Where the terminal tells, a repeat is not even looked at.
        let mut a = app();
        let tempo = a.project.tempo;
        keys(&mut a, &[Key::Char('j')]);
        let count = a.taps.count();
        a.repeat_key(Key::Char('j'));
        assert_eq!((count, a.taps.count()), (1, 1));
        // Other keys repeat, and so does a j that is text.
        a.repeat_key(Key::Char('T'));
        assert_eq!(a.project.tempo, tempo + 1.0);
        keys(&mut a, &[Key::Char('h')]);
        a.repeat_key(Key::Char('j'));
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Scale, "j".into()));
    }

    #[test]
    fn taps_leave_a_song_s_tempo_points() {
        let mut a = app();
        a.edit(Edit::SetTempoPoint { index: 1, bpm: Some(90.0) });
        tap_at(&mut a, Instant::now(), &[0, 400, 800]);
        assert_eq!((a.project.tempo, a.project.tempo_points[1]), (150.0, Some(90.0)));
        assert_eq!(a.status_text(), Some("Tempo 150 BPM from 3 taps; the song's tempo points stay as they are"));
    }

    #[test]
    fn a_prompt_edits_at_its_cursor() {
        let mut a = app();
        a.mode = Mode::Prompt(PromptKind::Rename, "Bas".into());
        let text = |a: &App| match &a.mode {
            Mode::Prompt(_, t) => t.clone(),
            m => panic!("{m:?}"),
        };
        keys(&mut a, &[Key::Left, Key::Left, Key::Char('x'), Key::Home, Key::Char('>')]);
        assert_eq!(text(&a), ">Bxas");
        keys(&mut a, &[Key::End, Key::Char('s'), Key::Left, Key::Delete, Key::Backspace]);
        assert_eq!(text(&a), ">Bxa");
        keys(&mut a, &[Key::Home, Key::Backspace, Key::Delete, Key::Left, Key::Right]);
        assert_eq!(text(&a), "Bxa", "nothing before the start to erase");
        // Drawn with the character under the cursor.
        let mut s = Screen::new(80, 24);
        a.draw(&mut s);
        assert!(s.row_text(23).starts_with("Track name: Bxa"), "{}", s.row_text(23));
        assert_ne!(s.style_at(13, 23), s.style_at(12, 23), "the cursor is on the x");
        assert_eq!(s.style_at(12, 23), a.style(Role::Input));
        // A letter and the accent written after it are one step, one
        // deletion and one cell under the cursor.
        a.mode = Mode::Prompt(PromptKind::Rename, "ae\u{301}x".into());
        keys(&mut a, &[Key::End, Key::Left, Key::Left]);
        assert_eq!(a.prompt_back, 3);
        a.draw(&mut s);
        assert!(s.row_text(23).starts_with("Track name: ae\u{301}x"), "{}", s.row_text(23));
        assert_ne!(s.style_at(13, 23), a.style(Role::Input), "the cursor is on the é");
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.prompt_back, 1);
        keys(&mut a, &[Key::Left, Key::Delete]);
        assert_eq!((text(&a), a.prompt_back), ("ax".into(), 1));
        // Ctrl+C leaves the prompt as Esc does, and the next one starts at
        // its end.
        keys(&mut a, &[Key::Ctrl('c')]);
        assert_eq!(a.mode, Mode::Normal);
        a.mode = Mode::Prompt(PromptKind::Rename, "ab".into());
        keys(&mut a, &[Key::Char('c')]);
        assert_eq!(text(&a), "abc");
        // Whatever closed the last one, a prompt opened by a key starts at
        // the end of its text.
        a.mode = Mode::Normal;
        a.prompt_back = 2;
        keys(&mut a, &[Key::Char('W'), Key::Char('x')]);
        assert!(matches!(a.mode, Mode::Prompt(PromptKind::SaveAs, _)) && text(&a).ends_with('x'), "{:?}", a.mode);
        // A long path is taken, up to a sample path's limit, in bytes.
        a.mode = Mode::Prompt(PromptKind::LoadSample, "a".repeat(MAX_PROMPT - 1));
        keys(&mut a, &[Key::Char('é'), Key::Char('b'), Key::Char('c')]);
        assert_eq!(text(&a).len(), MAX_PROMPT);
        assert!(text(&a).ends_with('b'));
        assert!(a.status_text().unwrap().contains("at most 4096 bytes"));
    }

    #[test]
    fn a_prompt_shows_the_end_of_wide_text() {
        let mut a = app();
        a.mode = Mode::Prompt(PromptKind::LoadSample, "钢琴".repeat(40));
        let mut s = Screen::new(64, 20);
        a.draw(&mut s);
        let row = s.row_text(19);
        assert!(row.trim_end().ends_with("琴█"), "{row}");
        // At the start, the start of the text shows.
        keys(&mut a, &[Key::Home]);
        a.draw(&mut s);
        assert!(s.row_text(19).contains("Load WAV sample or SFZ instrument: 钢琴钢"), "{}", s.row_text(19));
    }

    #[test]
    fn pasted_text_goes_into_a_prompt_only() {
        let mut a = app();
        a.mode = Mode::Prompt(PromptKind::Rename, "A".into());
        a.paste("Lead\r\nX\t", false);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Rename, "ALeadX".into()), "line breaks do not submit it");
        keys(&mut a, &[Key::Home]);
        a.paste("é", false);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Rename, "éALeadX".into()));
        a.mode = Mode::Prompt(PromptKind::Rename, "a".repeat(MAX_PROMPT - 1));
        a.paste("éé", false);
        assert!(matches!(&a.mode, Mode::Prompt(_, t) if t.len() == MAX_PROMPT - 1));
        assert!(a.status_text().unwrap().contains("cut"));
        // The prompt itself says it is full, as the status line is not shown.
        let mut s = Screen::new(80, 24);
        a.draw(&mut s);
        assert!(s.row_text(23).contains("[4096 bytes, full]"), "{}", s.row_text(23));
        // Also beside the longest label, on the narrowest screen.
        a.mode = Mode::Prompt(PromptKind::Export, "a".repeat(MAX_PROMPT - 1));
        let mut narrow = Screen::new(MIN_W, 24);
        a.draw(&mut narrow);
        assert!(narrow.row_text(23).starts_with("[4096 bytes, full] Export"), "{}", narrow.row_text(23));
        // The colour prompt is drawn by the settings page.
        a.mode = Mode::Prompt(PromptKind::Style(Role::Title), "a".repeat(MAX_PROMPT - 1));
        a.draw(&mut s);
        assert!(s.row_text(22).contains("[4096 bytes, full] Colour of title"), "{}", s.row_text(22));
        a.mode = Mode::Prompt(PromptKind::Rename, "a".repeat(MAX_PROMPT - 4));
        a.draw(&mut s);
        assert!(!s.row_text(23).contains("full"), "{}", s.row_text(23));
        // Elsewhere it runs nothing.
        a.mode = Mode::Normal;
        let steps = a.project.tracks[0].steps.clone();
        // A paste the terminal cut says so, even when what was left of it
        // fits.
        a.mode = Mode::Prompt(PromptKind::Rename, String::new());
        a.paste("\t", true);
        assert_eq!(a.status_text(), Some("Pasted text cut: a paste is read up to 8192 bytes"));
        a.draw(&mut s);
        assert!(s.row_text(23).contains("[paste cut]"), "{}", s.row_text(23));
        keys(&mut a, &[Key::Char('x')]);
        a.draw(&mut s);
        assert!(!s.row_text(23).contains("cut"), "the next key clears it: {}", s.row_text(23));
        a.mode = Mode::Normal;
        a.paste("xXq", false);
        assert_eq!((a.project.tracks[0].steps.clone(), a.quit), (steps, false));
        assert_eq!(a.status_text(), Some("Pasting works in a text prompt only"));
    }

    #[test]
    fn saving_or_exporting_over_another_file_asks_first() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-over-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        let (other, wav) = (dir.join("other.tvo"), dir.join("mix.wav"));
        std::fs::write(&other, "someone's project").unwrap();
        std::fs::write(&wav, "an earlier mix").unwrap();
        for (kind, path) in [(PromptKind::SaveAs, &other), (PromptKind::Export, &wav)] {
            a.mode = Mode::Prompt(kind, path.display().to_string());
            keys(&mut a, &[Key::Enter]);
            let mut s = Screen::new(100, 30);
            a.draw(&mut s);
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(s.row_text(29).contains(&format!("{name} exists. Replace it? (y/n)")), "{}", s.row_text(29));
            keys(&mut a, &[Key::Char('n')]);
            assert_eq!(a.mode, Mode::Normal);
            assert!(std::fs::read_to_string(path).unwrap().starts_with(if kind == PromptKind::SaveAs {
                "someone"
            } else {
                "an earlier"
            }));
            a.mode = Mode::Prompt(kind, path.display().to_string());
            keys(&mut a, &[Key::Enter, Key::Char('y')]);
            let written = std::fs::read(path).unwrap();
            assert!(written.starts_with(if kind == PromptKind::SaveAs { b"tinvo " } else { b"RIFF" }));
        }
        assert_eq!(a.path.as_deref(), Some(other.as_path()));
        // The project's own file is saved over without asking.
        a.mode = Mode::Prompt(PromptKind::SaveAs, other.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.mode, Mode::Normal);
        assert!(a.status_text().unwrap().starts_with("Saved "), "{:?}", a.status_text());
        // A new file is written at once; one there by the time it is
        // written is kept, and the export takes the next free name.
        a.mode = Mode::Prompt(PromptKind::Export, dir.join("new.wav").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(dir.join("new.wav").exists());
        std::fs::write(dir.join("late.wav"), "another program's").unwrap();
        a.export_new(&dir.join("late.wav"));
        assert_eq!(std::fs::read_to_string(dir.join("late.wav")).unwrap(), "another program's");
        assert!(a.status_text().unwrap().contains("late-2.wav"), "{:?}", a.status_text());
        // A long name loses its start, not the question.
        let long = dir.join(format!("{}.tvo", "b".repeat(150)));
        std::fs::write(&long, "someone's project").unwrap();
        a.mode = Mode::Prompt(PromptKind::SaveAs, long.display().to_string());
        keys(&mut a, &[Key::Enter]);
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!(s.row_text(29).trim_end().ends_with("bbb.tvo exists. Replace it? (y/n)"), "{}", s.row_text(29));
        keys(&mut a, &[Key::Char('n')]);
        // Columns count, not characters: a wide character takes two.
        let wide = dir.join(format!("{}.tvo", "漢".repeat(30)));
        std::fs::write(&wide, "someone's project").unwrap();
        a.mode = Mode::Prompt(PromptKind::SaveAs, wide.display().to_string());
        keys(&mut a, &[Key::Enter]);
        let mut s = Screen::new(MIN_W, 30);
        a.draw(&mut s);
        let row = s.row_text(29);
        assert!(row.starts_with('…') && row.trim_end().ends_with(".tvo exists. Replace it? (y/n)"), "{row}");
        keys(&mut a, &[Key::Char('n')]);
        // A MIDI file is asked about even when the WAV file would be too
        // long, as a MIDI export is not refused for that.
        let mid = dir.join("old.mid");
        std::fs::write(&mid, "an earlier MIDI file").unwrap();
        let mut b = app();
        b.project.tempo = crate::engine::MIN_TEMPO;
        for index in 0..64 {
            assert!(b.edit(Edit::InsertSongEntry { index, pattern: 0 }));
        }
        (b.export_loops, b.export_source, b.export_format) = (32, Source::Song, crate::wav::SampleFormat::Float32);
        assert!(render::check_length(&b.project, &b.export_options(), b.export_format).is_err());
        b.mode = Mode::Prompt(PromptKind::Export, mid.display().to_string());
        keys(&mut b, &[Key::Enter]);
        assert_eq!(b.mode, Mode::Confirm(Confirm::ExportOver(mid.clone())));
        keys(&mut b, &[Key::Char('n')]);
        assert_eq!(std::fs::read_to_string(&mid).unwrap(), "an earlier MIDI file");
        // Nor is a save asked about that would be refused: a project open
        // in another session, or one with a crashed session's autosave.
        let held = dir.join("held.tvo");
        std::fs::write(&held, "someone's project").unwrap();
        let lock = Lock::acquire(&held).unwrap();
        a.mode = Mode::Prompt(PromptKind::SaveAs, held.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.mode, Mode::Normal);
        assert!(a.status_text().unwrap().contains("is open in another TINVO session"), "{:?}", a.status_text());
        drop(lock);
        let crashed = dir.join("crashed.tvo");
        std::fs::write(dir.join("crashed.tvo.autosave"), "the only copy").unwrap();
        a.save_to(crashed.clone());
        let status = a.status_text().unwrap();
        assert!(status.contains("has an autosave of a session that did not end"), "{status}");
        assert_eq!(std::fs::read_to_string(dir.join("crashed.tvo.autosave")).unwrap(), "the only copy");
        assert!(!crashed.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_save_without_its_lock_stops_autosaving_and_leaves_the_other_autosave() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-unlocked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        a.autosave = Autosave::at(dir.join("first.tvo.autosave"));
        let song = dir.join("song.tvo");
        // A file of another program where the lock goes: saved, unlocked.
        std::fs::write(dir.join("song.tvo.lock"), "someone's notes").unwrap();
        // With another session's autosave there it is not saved at all.
        std::fs::write(dir.join("song.tvo.autosave"), "another session's work").unwrap();
        a.save_to(song.clone());
        assert!(a.status_text().unwrap().contains("has an autosave of a session that did not end"));
        assert_eq!(std::fs::read_to_string(dir.join("song.tvo.autosave")).unwrap(), "another session's work");
        assert!(!song.exists());
        std::fs::remove_file(dir.join("song.tvo.autosave")).unwrap();
        a.save_to(song.clone());
        assert!(a.status_text().unwrap().ends_with("and it is not autosaved"), "{:?}", a.status_text());
        assert_eq!(a.autosave.path(), None);
        assert!(song.exists());
        assert!(!dir.join("song.tvo.autosave").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_callback_filled_in_parts_is_on_the_clock_from_when_it_began() {
        let shared = Arc::new(Shared::new());
        let (tx, mut rx) = spsc::channel(16);
        let mut cb = EngineCallback {
            engine: Engine::with_edits(48_000.0, &[], shared.clone(), None),
            shared,
            sample_rate: 48_000.0,
            load: 0.0,
            clock: tx,
            began: CallbackClock::default(),
        };
        let mut out = vec![0.0; 2 * 1024];
        // Filled at once: each call noted.
        cb.process(&mut out);
        cb.process(&mut out);
        let whole: Vec<_> = std::iter::from_fn(|| rx.pop()).collect();
        assert_eq!(whole.iter().map(|t| t.1).collect::<Vec<_>>(), [0, 1024]);
        // In two parts, the second rendered late: noted once, as it began.
        let began = Instant::now();
        cb.begin(2048);
        cb.process(&mut out);
        std::thread::sleep(std::time::Duration::from_millis(20));
        cb.process(&mut out);
        let parts: Vec<_> = std::iter::from_fn(|| rx.pop()).collect();
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].1, 2048);
        assert!(parts[0].0.duration_since(began) < std::time::Duration::from_millis(10));
    }

    #[test]
    fn nothing_the_history_or_the_saved_file_plays_is_written_over_nor_recorded_onto() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("take.wav");
        wav::write_file(&take, &[0.5; 4800], 1, 48_000, SampleFormat::Float32).unwrap();
        let before = std::fs::read(&take).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        let mut a = App::new(p, Some(dir.join("song.tvo")), None, 48_000, "test".into());
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Audio)));
        let t = a.track_count() - 1;
        a.track = t;
        a.place_clip(t, &take.display().to_string()).unwrap();
        // Its track removed, undo would bring the clip back.
        assert!(a.edit(Edit::RemoveTrack(t as u8)));
        a.export_to(&take);
        assert!(
            a.status_text().unwrap().contains("the undo history or the saved project still plays"),
            "{:?}",
            a.status_text()
        );
        assert_eq!(std::fs::read(&take).unwrap(), before);
        // Saved with it, and its history gone, the saved file still plays it.
        let mut saved = Project::new();
        saved.song = vec![0];
        saved.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        saved.tracks[0].clips = vec![ClipData::new(take.display().to_string(), 0, 0, 4800)].into();
        let mut a = App::new(saved, Some(dir.join("song.tvo")), None, 48_000, "test".into());
        assert!(a.edit(Edit::RemoveTrack(0)));
        a.undo.clear();
        a.export_to(&take);
        assert!(a.status_text().unwrap().contains("still plays"), "{:?}", a.status_text());
        a.save_to(dir.join("song.tvo"));
        assert!(a.status_text().unwrap().starts_with("Saved"), "{:?}", a.status_text());
        // Saved without it, it may go.
        a.export_to(&take);
        assert!(a.status_text().unwrap().starts_with("Exported"), "{:?}", a.status_text());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_is_not_named_as_a_file_the_project_names_though_it_is_gone() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-take-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        let mut a = App::new(p, Some(dir.join("song.tvo")), None, 48_000, "test".into());
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Audio)));
        let t = a.track_count() - 1;
        a.track = t;
        let first = a.take_path();
        // A sampler's sample, spelled another way, gone.
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Sampler)));
        let s = a.track_count() - 1;
        let spelled = dir.join("sub").join("..").join(first.file_name().unwrap());
        a.project.tracks[s].sample = Some(spelled.display().to_string());
        let next = a.take_path();
        assert_ne!(crate::fsutil::resolved(&next), crate::fsutil::resolved(&first));
        assert!(!next.exists());
        // Its track removed, the history still names it; then only the
        // saved file does.
        assert!(a.edit(Edit::RemoveTrack(s as u8)));
        assert_eq!(a.take_path(), next);
        a.undo.clear();
        a.redo.clear();
        assert_eq!(a.take_path(), first);
        a.saved_files = vec![spelled.display().to_string()];
        assert_eq!(a.take_path(), next);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pattern_exports_without_clip_files_and_the_song_not_with_one_changed() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-clip-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("take.wav");
        wav::write_file(&take, &[0.5; 4800], 1, 48_000, SampleFormat::Float32).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.export_loops = 1;
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Audio)));
        let t = a.track_count() - 1;
        a.place_clip(t, &take.display().to_string()).unwrap();
        // Its file changed since: shorter than the clip plays to.
        let mut c = a.project.tracks[t].clips[0].clone();
        c.len = 9600;
        a.project.tracks[t].clips = vec![c.clone()].into();
        let out = dir.join("out.wav");
        a.export_source = Source::Song;
        a.export_to(&out);
        assert!(a.status_text().unwrap().contains("holds 4800 frames, fewer than"), "{:?}", a.status_text());
        assert!(!out.exists());
        // Missing, it stops the song's export, not a pattern's.
        c.path = dir.join("gone.wav").display().to_string();
        a.project.tracks[t].clips = vec![c].into();
        a.export_to(&out);
        assert!(a.status_text().unwrap().contains("the clip file"), "{:?}", a.status_text());
        a.export_source = Source::Pattern(0);
        a.export_to(&out);
        assert!(a.status_text().unwrap().starts_with("Exported"), "{:?}", a.status_text());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_export_keeps_the_project_and_its_samples() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-dest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = app();
        let song = dir.join("song.tvo");
        a.save_to(song.clone());
        let saved = std::fs::read(&song).unwrap();
        a.mode = Mode::Prompt(PromptKind::Export, song.display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(std::fs::read(&song).unwrap(), saved);
        assert!(a.status_text().unwrap().contains("is not a .wav or .mid file"), "{:?}", a.status_text());
        // A sampler track whose file is missing would be silent in it.
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Sampler)));
        let gone = dir.join("gone.wav").display().to_string();
        let t = a.track_count() - 1;
        a.project.tracks[t].sample = Some(gone.clone());
        let out = dir.join("out.wav");
        a.export_to(&out);
        assert!(!out.exists());
        assert_eq!(
            a.status_text().unwrap(),
            format!(
                "Not exported: the sample {gone} of {} is missing; {} on that track loads it again",
                a.project.tracks[t].name,
                a.k(Action::LoadSample)
            )
        );
        // As MIDI it does not matter.
        a.export_to(&dir.join("out.mid"));
        assert!(dir.join("out.mid").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_entry_on_drums_keeps_their_pitch_and_limits_chords() {
        let mut a = app();
        (a.track, a.step) = (0, 1); // kick
        let pitch = a.brushes[0].note;
        keys(&mut a, &[Key::Char('R')]);
        a.midi_message(note_on(90, 33));
        a.midi_message(note_off(90));
        let s = a.project.tracks[0].steps[0][1].unwrap();
        assert_eq!((s.note, s.velocity, s.chord), (pitch, 33, [0; MAX_CHORD - 1]));

        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.step) = (bass, 5);
        for n in [60, 62, 64, 65, 67, 69] {
            a.midi_message(note_on(n, 100));
        }
        let s = a.project.tracks[bass].steps[0][5].unwrap();
        assert_eq!(s.notes().count(), MAX_CHORD, "extra keys beyond a chord's size are ignored");
        // Step entry pauses in the song view and in dialogs.
        for n in [60, 62, 64, 65, 67, 69] {
            a.midi_message(note_off(n));
        }
        a.song_view = true;
        a.midi_message(note_on(72, 100));
        a.midi_message(note_off(72));
        assert_eq!(a.step, 6);
    }

    #[test]
    fn midi_picker_asks_for_the_chosen_input() {
        let mut a = app();
        let ports = vec![
            midi::Port { id: "a".into(), name: "Keys".into() },
            midi::Port { id: "b".into(), name: "Pads".into() },
        ];
        a.midi_input = Some(("b".into(), "Pads".into()));
        a.open_midi_picker(ports.clone());
        let Mode::MidiInputs(p) = &a.mode else { panic!("picker not shown") };
        assert_eq!(p.cursor, 2);
        keys(&mut a, &[Key::Up, Key::Enter]);
        assert_eq!(a.take_midi_request(), Some(Some("a".into())));
        a.open_midi_picker(ports);
        keys(&mut a, &[Key::Up, Key::Up, Key::Up, Key::Enter]);
        assert_eq!(a.take_midi_request(), Some(None), "entry 0 turns MIDI off");
        assert_eq!(a.take_midi_request(), None);
    }

    #[test]
    fn a_track_goes_to_the_midi_output_and_back_as_one_undo_step() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        let kick = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Kick).unwrap();
        a.track = bass;
        keys(&mut a, &[Key::Char('V')]);
        assert!(a.project.tracks[bass].midi_out);
        let status = a.status_text().unwrap();
        assert!(status.contains("MIDI channel 1, but no MIDI output is open (Z chooses one)"), "{status}");
        assert!(frame(&a).row_text(2 + bass as u16).contains("Synth→ 1"), "{}", frame(&a).row_text(2 + bass as u16));
        // Drums go on channel 10; the track's own channel otherwise.
        a.midi_output = Some(("x".into(), "Synth box".into()));
        a.track = kick;
        keys(&mut a, &[Key::Char('V')]);
        assert!(a.status_text().unwrap().contains("plays on Synth box, channel 10"), "{:?}", a.status_text());
        assert!(frame(&a).row_text(2 + kick as u16).contains("Kick →10"), "{}", frame(&a).row_text(2 + kick as u16));
        a.track = bass;
        a.edit(Edit::SetChannel { track: bass as u8, channel: Some(4) });
        assert!(frame(&a).row_text(2 + bass as u16).contains("Synth→ 5"));
        keys(&mut a, &[Key::Char('V')]);
        assert!(!a.project.tracks[bass].midi_out);
        assert!(a.status_text().unwrap().contains("sounds again"));
        a.undo();
        assert!(a.project.tracks[bass].midi_out);
    }

    #[test]
    fn midi_output_picker_asks_for_the_chosen_output() {
        let mut a = app();
        let ports = vec![
            midi::Port { id: "a".into(), name: "Synth box".into() },
            midi::Port { id: "b".into(), name: "Drum box".into() },
        ];
        a.midi_output = Some(("b".into(), "Drum box".into()));
        a.open_midi_out_picker(ports.clone());
        let Mode::MidiInputs(p) = &a.mode else { panic!("picker not shown") };
        assert_eq!((p.cursor, p.output), (2, true));
        let f = frame(&a);
        assert!(f.row_text(1).contains("MIDI output") && f.row_text(2).contains("Now: Drum box"), "{}", f.row_text(2));
        assert!(f.row_text(2).contains("clock off, delay 0 ms"), "{}", f.row_text(2));
        keys(&mut a, &[Key::Up, Key::Enter]);
        assert_eq!((a.take_midi_out_request(), a.take_midi_request()), (Some(Some("a".into())), None));
        a.open_midi_out_picker(ports);
        keys(&mut a, &[Key::Up, Key::Up, Key::Up, Key::Enter]);
        assert_eq!(a.take_midi_out_request(), Some(None), "entry 0 turns the output off");
        // Its own key closes it.
        a.open_midi_out_picker(Vec::new());
        keys(&mut a, &[Key::Char('Z')]);
        assert_eq!(a.mode, Mode::Normal);
    }

    #[test]
    fn the_metronome_key_is_for_the_session_and_the_setting_for_the_next() {
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut a = App::new(Project::demo(), None, Some(link), 48_000, "t".into());
        let mut sent = move || {
            let mut v = Vec::new();
            while let Some(c) = rx.pop() {
                if let Command::SetMetronome(m) = c {
                    v.push(m);
                }
            }
            v
        };
        let header = |a: &App| frame(a).row_text(0);
        assert!(!header(&a).contains("CLICK"));
        keys(&mut a, &[Key::Char('!')]);
        assert_eq!((sent(), a.status_text()), (vec![Metronome::On], Some("Metronome on")));
        assert!(header(&a).contains("CLICK"), "{}", header(&a));
        assert!(!a.settings_changed && a.settings().metronome == Metronome::Off, "the settings stay");
        keys(&mut a, &[Key::Char('!')]);
        assert_eq!((sent(), a.status_text()), (vec![Metronome::Off], Some("Metronome off")));
        // From a session that clicks while recording, on and back.
        let option = OPTIONS.iter().position(|o| o.0 == "metronome").unwrap();
        a.set_option(option, 1);
        assert_eq!((sent(), a.status_text()), (vec![Metronome::Recording], Some("metronome = record")));
        assert!(a.settings_changed && a.settings().metronome == Metronome::Recording);
        keys(&mut a, &[Key::Char('!'), Key::Char('!')]);
        assert_eq!(sent(), [Metronome::On, Metronome::Recording]);
        // The setting on, the key turns it off; a new engine is told so.
        a.set_option(option, 2);
        keys(&mut a, &[Key::Char('!')]);
        assert_eq!(sent(), [Metronome::On, Metronome::Off]);
        let (tx, mut rx) = spsc::channel(256);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "t".into());
        assert!(std::iter::from_fn(|| rx.pop()).any(|c| c == Command::SetMetronome(Metronome::Off)));
        // A session starts with what the settings say.
        let b = app().with_settings(a.settings());
        assert_eq!(b.metronome, Metronome::On);
    }

    #[test]
    fn the_midi_clock_setting_reaches_every_engine() {
        let (tx, mut rx) = spsc::channel(256);
        let mut a =
            App::new(Project::demo(), None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "t".into());
        let clock = OPTIONS.iter().position(|o| o.0 == "midi_clock").unwrap();
        let delay = OPTIONS.iter().position(|o| o.0 == "midi_delay").unwrap();
        a.set_option(clock, 1);
        a.set_option(delay, 3);
        assert_eq!((a.midi_out.clock, a.midi_out.delay_ms()), (true, 20));
        assert!(a.settings_changed);
        a.tick();
        let mut sent = Vec::new();
        while let Some(c) = rx.pop() {
            sent.push(c);
        }
        assert!(sent.contains(&Command::SetMidiClock(true)), "{sent:?}");
        // A new engine is told too.
        let (tx, mut rx) = spsc::channel(256);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "t".into());
        a.tick();
        let mut sent = Vec::new();
        while let Some(c) = rx.pop() {
            sent.push(c);
        }
        assert!(sent.contains(&Command::SetMidiClock(true)), "{sent:?}");
        assert_eq!(a.settings().midi_out, MidiOut { clock: true, delay: 3 });
    }

    #[test]
    fn a_track_gets_a_midi_channel_its_notes_alone_enter() {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.track = bass;
        keys(&mut a, &[Key::Char('H'), Key::Char('1'), Key::Char('7'), Key::Enter]);
        assert!(a.status_text().unwrap().contains("1 to 16, not '17'"), "{:?}", a.status_text());
        assert_eq!(a.project.tracks[bass].channel, None);
        keys(&mut a, &[Key::Char('H'), Key::Char('1'), Key::Char('2'), Key::Enter]);
        assert_eq!(a.project.tracks[bass].channel, Some(11));
        assert!(frame(&a).row_text(2 + bass as u16).contains("Synth 12"), "{}", frame(&a).row_text(2 + bass as u16));
        // The prompt starts from the channel set; empty takes it away.
        keys(&mut a, &[Key::Char('H')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::Channel, "12".into()));
        keys(&mut a, &[Key::Backspace, Key::Backspace, Key::Enter]);
        assert_eq!(a.project.tracks[bass].channel, None);
        a.undo();
        assert_eq!(a.project.tracks[bass].channel, Some(11));
        // Step entry on another track takes no notes of channel 12, and
        // takes the others.
        a.track = 0;
        a.step = 0;
        keys(&mut a, &[Key::Char('R')]);
        let before = a.project.tracks[0].steps[0][0];
        a.midi_message(Message::note(11, 50, 90));
        a.midi_message(Message::note(11, 50, 0));
        assert_eq!((a.step, a.project.tracks[0].steps[0][0]), (0, before));
        a.midi_message(Message::note(0, 50, 90));
        a.midi_message(Message::note(0, 50, 0));
        assert_eq!(a.step, 1);
        // A key of channel 12 pressed on its track ends there, even once
        // another track is selected; the same pitch on another channel is
        // a key of its own.
        a.track = bass;
        a.midi_message(Message::note(11, 50, 90));
        a.track = 0;
        a.midi_message(Message::note(0, 50, 90));
        assert_eq!(a.entry_held, [(11, 50), (0, 50)]);
        a.midi_message(Message::note(11, 50, 0));
        a.midi_message(Message::note(0, 50, 0));
        assert!(a.entry_held.is_empty() && a.entry_notes.is_empty());
        // All Notes Off ends a channel's keys as their releases would: the
        // chord is done once those of every channel are up.
        let at = a.step;
        a.midi_message(Message::note(0, 52, 90));
        a.midi_message(Message::note(1, 55, 90));
        a.midi_message(Message::Control { channel: 0, controller: midi::ALL_NOTES_OFF, value: 0 });
        assert_eq!((a.entry_held.clone(), a.step), (vec![(1, 55)], at));
        a.midi_message(Message::Control { channel: 1, controller: midi::ALL_SOUND_OFF, value: 0 });
        assert!(a.entry_held.is_empty() && a.entry_notes.is_empty());
        assert_eq!(a.step, (at + 1) % a.pattern_len());
        // Another controller ends nothing.
        a.midi_message(Message::note(0, 52, 90));
        a.midi_message(Message::Control { channel: 0, controller: 119, value: 0 });
        assert_eq!(a.entry_held, [(0, 52)]);
        a.midi_message(Message::note(0, 52, 0));
    }

    #[test]
    fn controllers_reach_only_the_engine_and_a_lost_bend_lets_nothing_go() {
        let mut session = MidiSession::new();
        let mut a = app();
        let mut handler = session.handler();
        let bend = Message::Bend { channel: 0, value: 100 };
        let pedal = Message::Control { channel: 0, controller: midi::SUSTAIN, value: 0 };
        handler(bend);
        handler(pedal);
        assert_eq!((session.live.pop(), session.live.pop(), session.ui.pop()), (Some(bend), Some(pedal), None));
        for _ in 0..LIVE_QUEUE {
            session.live.push(bend).unwrap();
        }
        handler(bend);
        session.poll(&mut a);
        assert!(!session.release, "the next bend makes up for it");
        handler(pedal);
        session.poll(&mut a);
        assert!(session.release, "a lost pedal could hold notes");
        // A lost All Sound Off is sent again after the release, once the
        // mailbox has room.
        let mut session = MidiSession::new();
        let mut handler = session.handler();
        for _ in 0..LIVE_QUEUE {
            session.live.push(bend).unwrap();
        }
        handler(Message::Control { channel: 3, controller: midi::ALL_SOUND_OFF, value: 0 });
        session.poll(&mut a);
        while session.live.pop().is_some() {}
        session.poll(&mut a);
        let hush = Message::Control { channel: 3, controller: midi::ALL_SOUND_OFF, value: 0 };
        assert_eq!(
            (session.live.pop(), session.live.pop(), session.live.pop()),
            (Some(Message::Lost), Some(hush), None)
        );
        // As could a lost controller that ends a channel's notes; not a
        // lost mod wheel.
        for controller in [midi::ALL_SOUND_OFF, midi::ALL_NOTES_OFF, 127, midi::MOD_WHEEL, 119] {
            let mut session = MidiSession::new();
            let mut handler = session.handler();
            for _ in 0..LIVE_QUEUE {
                session.live.push(bend).unwrap();
            }
            handler(Message::Control { channel: 0, controller, value: 0 });
            session.poll(&mut a);
            assert_eq!(session.release, ![midi::MOD_WHEEL, 119].contains(&controller), "{controller}");
        }
    }

    #[test]
    fn midi_messages_reach_the_engine_and_the_ui() {
        let mut session = MidiSession::new();
        let mut handler = session.handler();
        handler(note_on(60, 99));
        handler(note_off(60));
        assert_eq!(session.live.pop(), Some(Message::note(0, 60, 99)));
        assert_eq!(session.live.pop(), Some(Message::note(0, 60, 0)));
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.step, a.step_entry) = (bass, 2, true);
        session.poll(&mut a);
        assert_eq!(a.project.tracks[bass].steps[0][2].map(|s| s.note), Some(60));
        assert_eq!(a.step, 3);
        assert_eq!(session.ui.pop(), None);
    }

    /// The demo with its bass selected in the panel and a MIDI input open.
    fn knobs_app() -> (App, usize) {
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.focus, a.param) = (bass, Focus::Params, 0);
        a.midi_input = Some(("id".into(), "Knobs".into()));
        (a, bass)
    }

    fn press(a: &mut App, key: char) {
        a.handle_key(Key::Char(key));
    }

    #[test]
    fn a_parameter_learns_a_knob_which_moves_it_without_a_jump() {
        let (mut a, bass) = knobs_app();
        a.project.apply(Edit::SetGain { track: bass as u8, db: 0.0 }).unwrap();
        let gain = |a: &App| a.project.tracks[bass].gain_db;
        press(&mut a, '*');
        a.midi_control(0, 21, 10);
        assert_eq!(gain(&a), 0.0, "the move that teaches sets nothing");
        assert_eq!(a.project.controls.len(), 1);
        // Below where the volume is: left alone until the knob passes it.
        a.midi_control(0, 21, 40);
        assert_eq!(gain(&a), 0.0);
        assert!(a.status_text().unwrap().contains("up to it"), "{:?}", a.status_text());
        a.midi_control(0, 21, 127);
        assert_eq!(gain(&a), VOLUME.max);
        a.midi_control(0, 21, 0);
        assert_eq!(gain(&a), VOLUME.min, "held from there on, however fast");
        // Set here, it is picked up again; another track's selection and
        // another channel's knob change nothing.
        a.track = 0;
        a.set_param_value(0, -20.0, false);
        a.edit(Edit::SetGain { track: bass as u8, db: 0.0 });
        a.midi_control(0, 21, 5);
        assert_eq!(gain(&a), 0.0);
        a.midi_control(1, 21, 127);
        assert_eq!(gain(&a), 0.0);
        a.midi_control(0, 21, 120);
        assert!(gain(&a) > 0.0);
        assert_eq!(a.project.tracks[0].gain_db, -20.0);
    }

    #[test]
    fn a_knob_in_the_middle_is_the_middle() {
        let (mut a, bass) = knobs_app();
        a.param = 1;
        press(&mut a, '*');
        a.midi_control(3, 10, 0);
        for (value, pan) in [(127, 1.0), (0, -1.0), (64, 0.0)] {
            a.midi_control(3, 10, value);
            assert_eq!(a.project.tracks[bass].pan, pan);
        }
    }

    #[test]
    fn a_knob_keeps_its_parameter_as_tracks_move() {
        let (mut a, bass) = knobs_app();
        let params = a.project.tracks[bass].params.len() as u8;
        // Every parameter, from every place: a value set and read back
        // need not be to the bit where the knob is.
        for (index, value) in (0..2 + params).flat_map(|i| [3, 29, 77, 126].map(|v| (i, v))) {
            let c = Control { channel: 0, controller: 21, track: Some(bass as u8), target: LaneTarget::Track(index) };
            a.project.set_control(c).unwrap();
            a.turned.clear();
            a.midi_control(0, 21, 0);
            a.midi_control(0, 21, 127);
            a.midi_control(0, 21, value);
            a.edit(Edit::InsertTrack { index: 0, kind: InstrumentKind::Kick });
            let to = if value < 64 { 127 } else { 0 };
            a.midi_control(0, 21, to);
            let spec = c.target.spec(InstrumentKind::Synth).unwrap();
            let end = spec.from_unit(midi::unit(to));
            assert_eq!(a.project.value_of(bass as u8 + 1, c.target), Some(end), "{} from {value}", spec.id);
            a.edit(Edit::RemoveTrack(0));
        }
    }

    #[test]
    fn a_switch_follows_its_button_at_once() {
        let (mut a, bass) = knobs_app();
        let target = LaneTarget::Slot { slot: 0, kind: EffectKind::Drive, index: 0 };
        a.edit(Edit::SetSlot { chain: ChainId::Track(bass as u8), slot: 0, kind: Some(EffectKind::Drive) });
        let c = Control { channel: 0, controller: 80, track: Some(bass as u8), target };
        a.project.set_control(c).unwrap();
        for (value, bypass) in [(127, 1.0), (0, 0.0), (127, 1.0)] {
            a.midi_control(0, 80, value);
            assert_eq!(a.project.value_of(bass as u8, target), Some(bypass));
        }
    }

    #[test]
    fn learning_ends_with_any_key_and_its_own_takes_the_knob_off() {
        let (mut a, _) = knobs_app();
        for key in [Key::Esc, Key::Down, Key::Char(' '), Key::Char('*')] {
            a.param = 0;
            press(&mut a, '*');
            assert!(a.learning.is_some());
            a.handle_key(key);
            assert!(a.learning.is_none(), "{key:?}");
            a.midi_control(0, 21, 64);
            assert!(a.project.controls.is_empty(), "{key:?}");
        }
        a.param = 0;
        press(&mut a, '*');
        a.midi_control(0, 21, 64);
        // Escape keeps it, its own key takes it off, and undo brings it back.
        press(&mut a, '*');
        a.handle_key(Key::Esc);
        assert_eq!(a.project.controls.len(), 1);
        press(&mut a, '*');
        press(&mut a, '*');
        assert!(a.project.controls.is_empty());
        press(&mut a, 'u');
        assert_eq!(a.project.controls.len(), 1);
        press(&mut a, 'u');
        assert!(a.project.controls.is_empty(), "and learning it was a step too");
        // Without an input there is nothing to learn from.
        a.midi_input = None;
        press(&mut a, '*');
        assert!(a.learning.is_none());
    }

    #[test]
    fn one_knob_moves_one_parameter_and_the_panel_shows_which() {
        let (mut a, bass) = knobs_app();
        press(&mut a, '*');
        a.midi_control(0, 21, 64);
        a.param = 1;
        press(&mut a, '*');
        a.midi_control(0, 21, 64);
        let on: Vec<_> = a.project.controls.iter().map(|c| (c.controller, c.track, c.target)).collect();
        assert_eq!(on, [(21, Some(bass as u8), LaneTarget::Track(1))]);
        assert!(a.status_text().unwrap().contains("no longer Volume"), "{:?}", a.status_text());
        // Another knob for it replaces the first.
        press(&mut a, '*');
        a.midi_control(0, 22, 64);
        assert_eq!(a.project.controls.iter().map(|c| c.controller).collect::<Vec<_>>(), [22]);
        let mut s = Screen::new(140, 45);
        a.draw(&mut s);
        let text: Vec<String> = (0..45).map(|y| s.row_text(y)).collect();
        assert!(text.iter().any(|r| r.contains("CC 22 (channel 1)")), "{text:#?}");
        assert!(text.iter().any(|r| r.contains("Pan            •")), "{text:#?}");
    }

    #[test]
    fn two_knobs_turned_together_are_two_undo_steps() {
        let (mut a, bass) = knobs_app();
        let t = bass as u8;
        let (db, pan) = (a.project.tracks[bass].gain_db, a.project.tracks[bass].pan);
        for (controller, target) in [(20, LaneTarget::Track(0)), (21, LaneTarget::Track(1))] {
            a.project.set_control(Control { channel: 0, controller, track: Some(t), target }).unwrap();
            a.midi_control(0, controller, 0);
        }
        let steps = a.undo.len();
        for value in 1..=127 {
            a.midi_control(0, 20, value);
            a.midi_control(0, 21, value);
        }
        assert_eq!((a.project.tracks[bass].gain_db, a.project.tracks[bass].pan), (VOLUME.max, 1.0));
        assert_eq!(a.undo.len(), steps + 2);
        press(&mut a, 'u');
        press(&mut a, 'u');
        assert_eq!((a.project.tracks[bass].gain_db, a.project.tracks[bass].pan), (db, pan));
        press(&mut a, 'U');
        press(&mut a, 'U');
        assert_eq!((a.project.tracks[bass].gain_db, a.project.tracks[bass].pan), (VOLUME.max, 1.0));
        // Turned on after an undo, a knob does not merge into what was undone.
        press(&mut a, 'u');
        a.midi_control(0, 20, 0);
        assert_eq!(a.undo.len(), steps + 2);
    }

    #[test]
    fn deleting_a_track_takes_its_knobs_and_undo_brings_them_back() {
        let (mut a, bass) = knobs_app();
        press(&mut a, '*');
        a.midi_control(0, 21, 64);
        let controls = a.project.controls.clone();
        a.edit(Edit::RemoveTrack(0));
        assert_eq!(a.project.controls[0].track, Some(bass as u8 - 1), "it follows its track");
        a.edit(Edit::RemoveTrack(bass as u8 - 1));
        assert!(a.project.controls.is_empty());
        press(&mut a, 'u');
        press(&mut a, 'u');
        assert_eq!(a.project.controls, controls);
    }

    /// An editor whose sounds folder is in `dir`, and the engine's queue.
    fn sounds_app(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tinvo-app-sounds-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (app().with_settings_file(Some(dir.join("settings.toml"))), dir)
    }

    #[test]
    fn a_sound_is_saved_by_name_and_put_on_another_track() {
        let (mut a, dir) = sounds_app("move");
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.track = bass;
        a.edit(Edit::SetSlot { chain: ChainId::Track(bass as u8), slot: 1, kind: Some(EffectKind::Chorus) });
        a.edit(Edit::SetParam { track: bass as u8, index: 3, value: 1.0 });
        // The list's first row saves under the track's name, or another.
        keys(&mut a, &[Key::Char('$'), Key::Home, Key::Enter]);
        let name = sounds::file_name(&a.project.tracks[bass].name);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::SaveSound, name));
        a.mode = Mode::Prompt(PromptKind::SaveSound, "Fat bass".into());
        keys(&mut a, &[Key::Enter]);
        let file = dir.join("sounds").join("Fat bass.tvs");
        assert!(file.exists(), "{:?}", a.status_text());
        // The same name again asks first.
        a.mode = Mode::Prompt(PromptKind::SaveSound, "Fat bass".into());
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.mode, Mode::Confirm(Confirm::SoundOver(file)));
        keys(&mut a, &[Key::Char('n')]);
        // Onto a kick: its notes, volume and name stay.
        let kick = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Kick).unwrap();
        a.track = kick;
        a.brushes[kick].velocity = 77;
        let before = a.project.clone();
        keys(&mut a, &[Key::Char('$')]);
        let mut s = Screen::new(120, 30);
        a.draw(&mut s);
        // The user's own come first, under a heading.
        assert_eq!(s.row_text(6).trim(), "Yours");
        assert_eq!(s.row_text(7).split_whitespace().collect::<Vec<_>>(), ["Fat", "bass", "Synth"]);
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Loaded Fat bass onto track"), "{:?}", a.status_text());
        let (t, b, old) = (&a.project.tracks[kick], &a.project.tracks[bass], &before.tracks[kick]);
        assert_eq!((t.kind, &t.params, &t.chain), (b.kind, &b.params, &b.chain));
        assert_eq!((&t.steps, &t.parts, t.gain_db, t.pan), (&old.steps, &old.parts, old.gain_db, old.pan));
        assert_eq!(a.brushes[kick].velocity, 77);
        let after = a.project.clone();
        // One step, back and forth.
        a.undo();
        assert_eq!(a.project, before);
        a.redo();
        assert_eq!(a.project, after);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The list's sounds and headings, as it is drawn at 24 rows with the
    /// cursor on each in turn.
    fn listed(a: &mut App) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        keys(a, &[Key::Home]);
        loop {
            let mut s = Screen::new(100, 24);
            a.draw(&mut s);
            let rows: Vec<String> = (6..21).map(|y| s.row_text(y).trim().to_string()).collect();
            for r in rows.into_iter().filter(|r| !r.is_empty()) {
                if !seen.contains(&r) {
                    seen.push(r);
                }
            }
            let Mode::Sounds(p) = &a.mode else { panic!("{:?}", a.mode) };
            let at = p.cursor;
            keys(a, &[Key::Down]);
            if matches!(&a.mode, Mode::Sounds(p) if p.cursor == at) {
                return seen;
            }
        }
    }

    #[test]
    fn the_list_groups_the_sounds_the_users_first() {
        let (mut a, dir) = sounds_app("groups");
        a.save_sound(&dir.join("sounds").join("Mine.tvs"));
        keys(&mut a, &[Key::Char('$')]);
        let mut want = vec!["Yours".to_string(), "Mine".to_string()];
        let mut group = "";
        for f in sounds::FACTORY {
            if f.group != group {
                group = f.group;
                want.push(group.to_string());
            }
            want.push(f.name.to_string());
        }
        let shown = listed(&mut a);
        assert_eq!(shown.len(), want.len(), "{shown:?}");
        for (row, want) in shown.iter().zip(&want) {
            assert!(row.starts_with(want.as_str()), "{row} for {want}");
        }
        // Left and right go from group to group, by its first sound.
        let on = |a: &App| match &a.mode {
            Mode::Sounds(p) => p.cursor.checked_sub(SOUND_ROWS).map(|i| p.sounds[i].name.clone()),
            m => panic!("{m:?}"),
        };
        keys(&mut a, &[Key::Home, Key::Right]);
        assert_eq!(on(&a).as_deref(), Some("Mine"));
        keys(&mut a, &[Key::Right, Key::Down]);
        assert_eq!(on(&a).as_deref(), Some(sounds::FACTORY[1].name));
        keys(&mut a, &[Key::Left]);
        assert_eq!(on(&a).as_deref(), Some(sounds::FACTORY[0].name));
        keys(&mut a, &[Key::Left, Key::Left, Key::Left]);
        assert_eq!(on(&a), None);
        keys(&mut a, &[Key::End, Key::Right]);
        assert_eq!(on(&a).as_deref(), sounds::FACTORY.last().map(|f| f.name));
        // A click loads the row under it; a heading is not one.
        keys(&mut a, &[Key::Home]);
        let mut s = Screen::new(100, 24);
        a.draw(&mut s);
        let before = a.project.clone();
        let press = |a: &mut App, y| a.handle_mouse(Mouse { kind: MouseKind::Press(Button::Left), x: 4, y });
        press(&mut a, 8);
        assert_eq!(a.project, before, "a heading");
        press(&mut a, 9);
        let loaded = format!("Loaded {} onto", sounds::FACTORY[0].name);
        assert!(a.status_text().unwrap().starts_with(&loaded), "{:?}", a.status_text());
        // Without the user's folder TINVO's are still there, and why it could
        // not be read.
        std::fs::remove_dir_all(dir.join("sounds")).unwrap();
        std::fs::write(dir.join("sounds"), "a file").unwrap();
        keys(&mut a, &[Key::Esc, Key::Char('$')]);
        assert!(a.status_text().unwrap().starts_with("Cannot list your sounds"), "{:?}", a.status_text());
        assert_eq!(listed(&mut a).len(), want.len() - 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tinvos_sounds_are_tried_one_after_another() {
        let (mut a, dir) = sounds_app("try");
        let (tx, mut rx) = spsc::channel(4096);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "t".into());
        let t = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        a.track = t;
        a.edit(Edit::SetGain { track: t as u8, db: -5.0 });
        a.edit(Edit::SetPan { track: t as u8, pan: 0.25 });
        let cutoff = InstrumentKind::Synth.params().iter().position(|p| p.id == "cutoff").unwrap();
        let cutoff = LaneTarget::Track(2 + cutoff as u8);
        a.edit(Edit::SetLane { track: t as u8, lane: 0, target: Some(cutoff), ramp: false });
        a.project.tracks[t].name = "Synth".into();
        let before = a.project.clone();
        let steps = a.undo.len();
        // The first two, both on the synth: the list stays, says which one
        // plays, and plays the track's first notes with it.
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char('$'), Key::Enter]);
        let first = &sounds::FACTORY[0];
        assert_eq!(a.project.tracks[t].name, first.name);
        let heard = std::iter::from_fn(|| rx.pop()).filter_map(|c| match c {
            Command::Audition { track, step, .. } => Some((usize::from(track), step.note)),
            _ => None,
        });
        let note = a.project.tracks[t].steps[0].iter().flatten().next().unwrap().note;
        assert_eq!(heard.collect::<Vec<_>>(), [(t, note)]);
        let mut s = Screen::new(100, 24);
        a.draw(&mut s);
        let marked = |s: &Screen| (4..20).find(|&y| s.row_text(y).contains('●')).map(|y| s.row_text(y));
        assert!(marked(&s).unwrap().contains(first.name), "{:?}", marked(&s));
        assert!(s.row_text(21).contains(&format!("Loaded {} onto track", first.name)), "{}", s.row_text(21));
        keys(&mut a, &[Key::Down, Key::Enter, Key::Esc]);
        assert_eq!(a.mode, Mode::Normal);
        let second = &sounds::FACTORY[1];
        let sound = second.load().unwrap();
        let (now, was) = (&a.project.tracks[t], &before.tracks[t]);
        assert_eq!((&now.params, &now.chain, now.kind), (&sound.tracks[0].params, &sound.tracks[0].chain, was.kind));
        assert_eq!((&now.steps, now.gain_db, now.pan, &now.lanes), (&was.steps, was.gain_db, was.pan, &was.lanes));
        // It has the second one's name, not the first's: neither was its own.
        assert_eq!(now.name, second.name);
        // Each is one undo step.
        assert_eq!(a.undo.len(), steps + 2);
        let after = a.project.clone();
        a.undo();
        assert_eq!(a.project.tracks[t].name, first.name);
        a.undo();
        assert_eq!(a.project, before);
        a.redo();
        a.redo();
        assert_eq!(a.project, after);
        // The list opens where it was left, and a name the user gave stays.
        a.project.tracks[t].name = "Low end".into();
        keys(&mut a, &[Key::Char('$')]);
        assert!(matches!(&a.mode, Mode::Sounds(p) if p.cursor == SOUND_ROWS + 1 && p.loaded.is_none()));
        keys(&mut a, &[Key::Down, Key::Enter]);
        assert_eq!(a.project.tracks[t].name, "Low end");
        // Even where it is the name of the sound last loaded.
        a.project.tracks[t].name = sounds::FACTORY[3].name.into();
        keys(&mut a, &[Key::Down, Key::Enter, Key::Up, Key::Enter]);
        assert_eq!(a.project.tracks[t].name, sounds::FACTORY[3].name);
        // Play works from the list, and a sound loaded then is not played on
        // top.
        keys(&mut a, &[Key::Char(' ')]);
        assert!(a.playing && matches!(a.mode, Mode::Sounds(_)));
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Down, Key::Enter]);
        assert!(!std::iter::from_fn(|| rx.pop()).any(|c| matches!(c, Command::Audition { .. })));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_second_click_or_a_held_key_plays_the_same_sound_again() {
        let (mut a, dir) = sounds_app("again");
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        let draw = |a: &App, h| {
            let mut s = Screen::new(80, h);
            a.draw(&mut s);
            s
        };
        keys(&mut a, &[Key::Char('$')]);
        for place in [1.0, 0.0, 0.5] {
            draw(&a, 24);
            let is_sound = |t: &Hit| matches!(t.target, Target::Item(i) if i >= SOUND_ROWS);
            let ys: Vec<u16> = a.hits.borrow().iter().filter(|t| is_sound(t)).map(|t| t.y).collect();
            let y = ys[((ys.len() - 1) as f32 * place) as usize];
            let steps = a.undo.len();
            let press = Mouse { kind: MouseKind::Press(Button::Left), x: 6, y };
            a.handle_mouse(press);
            let row = draw(&a, 24).row_text(y);
            assert!(row.contains('●'), "row {y} stays under the pointer: {row}");
            let after = a.project.clone();
            a.handle_mouse(press);
            (0..30).for_each(|_| a.repeat_key(Key::Enter));
            assert_eq!(draw(&a, 24).row_text(y), row);
            assert_eq!((a.undo.len(), &a.project), (steps + 1, &after), "one step, for row {y}");
        }
        // Changed since (a MIDI knob moves in the list too), it goes on again.
        let after = a.project.clone();
        let other = if after.tracks[a.track].params[0] == 0.0 { 1.0 } else { 0.0 };
        a.edit(Edit::SetParam { track: a.track as u8, index: 0, value: other });
        assert!(a.project != after);
        keys(&mut a, &[Key::Enter]);
        assert!(a.project == after);
        // The cursor stays in view wherever it goes, at any height.
        for h in [24, 16, 40] {
            for key in [Key::Home, Key::Down, Key::Right, Key::End, Key::Up, Key::Left] {
                for _ in 0..70 {
                    keys(&mut a, &[key]);
                    let s = draw(&a, h);
                    let at = match &a.mode {
                        Mode::Sounds(p) => p.cursor,
                        m => panic!("{m:?}"),
                    };
                    let shown = a.hits.borrow().iter().any(|t| t.target == Target::Item(at));
                    assert!(shown, "{key:?} to {at} at {h} rows: {}", s.row_text(4));
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_track_goes_by_its_sound_until_the_user_names_it() {
        let mut a = app();
        let load =
            |a: &mut App, i: usize| assert!(a.put_sound(&sounds::Source::Factory(&sounds::FACTORY[i]), usize::MAX));
        let name = |i: usize| sounds::FACTORY[i].name;
        keys(&mut a, &[Key::Char('a'), Key::Char('1')]);
        let one = a.track;
        load(&mut a, 0);
        load(&mut a, 1);
        a.undo();
        load(&mut a, 2);
        assert_eq!(a.project.tracks[one].name, name(2), "after an undo");
        keys(&mut a, &[Key::Char('a'), Key::Char('1')]);
        let two = a.track;
        load(&mut a, 3);
        a.track = one;
        load(&mut a, 4);
        assert_eq!((&*a.project.tracks[one].name, &*a.project.tracks[two].name), (name(4), name(3)));
        // The user's own stays, though a sound has it.
        a.track = two;
        a.rename_track(name(4));
        load(&mut a, 5);
        assert_eq!(a.project.tracks[two].name, name(4));
    }

    #[test]
    fn a_sound_is_heard_on_a_step_of_the_pattern_as_long_as_it_is() {
        let mut a = app();
        let (tx, mut rx) = spsc::channel(4096);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "t".into());
        keys(&mut a, &[Key::Char('a'), Key::Char('1')]);
        let (t, note) = (a.track as u8, a.brushes[a.track].note);
        let past = Step { note: 99, ..a.brushes[a.track] };
        a.edit(Edit::SetStep { track: t, pattern: a.pattern as u8, step: 21, value: Some(past) });
        assert_eq!(a.pattern_len(), 16);
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char('$'), Key::Enter]);
        let heard = std::iter::from_fn(|| rx.pop()).find_map(|c| match c {
            Command::Audition { step, .. } => Some(step.note),
            _ => None,
        });
        assert_eq!(heard, Some(note));
    }

    #[test]
    fn tinvos_sounds_are_refused_where_a_file_would_be() {
        let mut a = app();
        keys(&mut a, &[Key::Char('a'), Key::Char('0')]);
        let before = a.project.clone();
        keys(&mut a, &[Key::Char('$'), Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Not loaded"), "{:?}", a.status_text());
        assert!(matches!(&a.mode, Mode::Sounds(p) if p.loaded.is_none()));
        assert_eq!(a.project, before);
    }

    #[test]
    fn a_drum_put_on_a_new_synth_track_gets_its_steps_at_its_own_pitch() {
        let mut a = app();
        let kick = sounds::FACTORY.iter().find(|f| f.group == "Kicks").unwrap();
        let bass = sounds::FACTORY.iter().find(|f| f.group == "Bass").unwrap();
        keys(&mut a, &[Key::Char('a'), Key::Char('1')]);
        let t = a.track;
        let load = |a: &mut App, f| assert!(a.put_sound(&sounds::Source::Factory(f), usize::MAX));
        load(&mut a, kick);
        assert_eq!(a.brushes[t].note, InstrumentKind::Kick.default_note());
        load(&mut a, bass);
        assert_eq!(a.brushes[t].note, InstrumentKind::Synth.default_note());
        // A note the user chose stays.
        a.brushes[t].note = 41;
        load(&mut a, kick);
        assert_eq!(a.brushes[t].note, 41);
    }

    #[test]
    fn a_sound_brings_its_samples_and_says_which_are_gone() {
        let (mut a, dir) = sounds_app("files");
        let wav = dir.join("sounds").join("hit.wav");
        std::fs::create_dir_all(dir.join("sounds")).unwrap();
        wav::write_file(&wav, &[0.5; 100], 1, 48_000, SampleFormat::Float32).unwrap();
        keys(&mut a, &[Key::Char('a'), Key::Char('7')]);
        let sampler = a.track;
        a.load_sample(sampler, &wav.display().to_string()).unwrap();
        let saved = dir.join("sounds").join("Hit.tvs");
        a.save_sound(&saved);
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains("\nsample hit.wav\n"), "beside it, so the folder can move: {text}");
        // In another session, onto a drum.
        let mut b = app();
        (b.track, b.focus) = (0, Focus::Grid);
        b.load_sound(&saved);
        let path = b.project.tracks[0].sample.clone().unwrap();
        assert_eq!(Path::new(&path), wav);
        assert_eq!(b.bank[&path].frames(), 100);
        // Without its file the sound still loads, and says so.
        std::fs::remove_file(&wav).unwrap();
        let mut c = app();
        c.track = 0;
        c.load_sound(&saved);
        assert_eq!(c.project.tracks[0].kind, InstrumentKind::Sampler);
        assert!(c.status_text().unwrap().contains("hit.wav"), "{:?}", c.status_text());
        // What is not a sound changes nothing.
        let before = c.project.clone();
        let song = dir.join("song.tvo");
        before.save(&song).unwrap();
        c.load_sound(&song);
        assert!(c.status_text().unwrap().contains("not a sound"), "{:?}", c.status_text());
        c.load_sound(&dir.join("none.tvs"));
        assert!(c.status_text().unwrap().starts_with("Not loaded"), "{:?}", c.status_text());
        assert_eq!(c.project, before);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sound_stays_within_the_sample_budget_and_mends_other_tracks() {
        let (mut a, dir) = sounds_app("budget");
        let wav = |name: &str| dir.join(name).display().to_string();
        for name in ["one.wav", "two.wav"] {
            wav::write_file(Path::new(&wav(name)), &[0.5; 100], 1, 48_000, SampleFormat::Float32).unwrap();
        }
        keys(&mut a, &[Key::Char('a'), Key::Char('7')]);
        let t = a.track;
        a.load_sample(t, &wav("one.wav")).unwrap();
        a.save_sound(&dir.join("One.tvs"));
        // The file is only the history's now, but loaded.
        a.load_sample(t, &wav("two.wav")).unwrap();
        assert!(a.bank.contains_key(&wav("one.wav")));
        a.track = 0;
        let before = a.project.clone();
        a.load_sound_within(&dir.join("One.tvs"), 199);
        assert!(a.status_text().unwrap().contains("more than it may"), "{:?}", a.status_text());
        assert_eq!(a.project, before);
        a.load_sound_within(&dir.join("One.tvs"), 200);
        assert_eq!(a.project.tracks[0].kind, InstrumentKind::Sampler, "{:?}", a.status_text());

        // A track whose file was missing plays it once a sound reads it.
        let mut p = Project::new();
        for kind in [InstrumentKind::Sampler, InstrumentKind::Kick] {
            p.apply(Edit::AddTrack(kind)).unwrap();
        }
        p.tracks[0].sample = Some(wav("one.wav"));
        let (tx, mut rx) = spsc::channel(1024);
        let mut b = App::new(p, None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "test".into());
        b.bank.clear();
        while rx.pop().is_some() {}
        b.track = 1;
        b.load_sound(&dir.join("One.tvs"));
        let mut sent = Vec::new();
        while let Some(c) = rx.pop() {
            if let Command::SetSamples { track, map } = c {
                sent.push((track, map.is_some()));
            }
        }
        sent.sort_unstable();
        assert_eq!(sent, [(0, true), (1, true)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sound_on_the_last_track_leaves_it_the_live_one() {
        let (mut a, dir) = sounds_app("live");
        a.save_sound(&dir.join("Any.tvs"));
        let (tx, mut rx) = spsc::channel(1024);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "t".into());
        a.track = a.track_count() - 1;
        a.tick();
        let steps: [fn(&mut App, &Path); 3] = [|a, p| a.load_sound(p), |a, _| a.undo(), |a, _| a.redo()];
        for step in steps {
            while rx.pop().is_some() {}
            step(&mut a, &dir.join("Any.tvs"));
            a.tick();
            let (mut removed, mut live) = (false, None);
            while let Some(c) = rx.pop() {
                match c {
                    Command::Edit(Edit::RemoveTrack(_)) => (removed, live) = (true, None),
                    Command::SetLiveTrack(t) => live = Some(usize::from(t)),
                    _ => {}
                }
            }
            assert!(removed);
            assert_eq!(live, Some(a.track));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_flood_of_knob_moves_reaches_the_ui_as_the_last_place_and_loses_no_note() {
        let mut session = MidiSession::new();
        let (mut a, bass) = knobs_app();
        let t = bass as u8;
        a.project
            .set_control(Control { channel: 2, controller: 119, track: Some(t), target: LaneTarget::Track(1) })
            .unwrap();
        a.edit(Edit::SetPan { track: t, pan: -1.0 });
        let mut handler = session.handler();
        for i in 0..10 * LIVE_QUEUE {
            handler(Message::Control { channel: 2, controller: 119, value: (i % 100) as u8 });
        }
        handler(Message::Control { channel: 2, controller: 119, value: 0 });
        handler(note_on(60, 99));
        session.poll(&mut a);
        assert!(!session.release);
        assert_eq!(session.live.pop(), Some(Message::note(0, 60, 99)));
        assert_eq!(a.project.tracks[bass].pan, -1.0);
        handler(Message::Control { channel: 2, controller: 119, value: 127 });
        session.poll(&mut a);
        assert_eq!(a.project.tracks[bass].pan, 1.0);
        // The pedal and the wheel stay the engine's.
        for controller in [midi::SUSTAIN, midi::MOD_WHEEL] {
            let m = Message::Control { channel: 0, controller, value: 90 };
            handler(m);
            assert_eq!(session.live.pop(), Some(m));
        }
        session.poll(&mut a);
        assert!(!a.turned.contains_key(&(0, midi::MOD_WHEEL)));
        // Another input's knobs stand elsewhere.
        session.open(&mut a, None);
        assert!(a.turned.is_empty());
    }

    #[test]
    fn closing_the_input_or_losing_a_release_lets_every_note_go() {
        let mut session = MidiSession::new();
        let mut a = app();
        let bass = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        (a.track, a.step_entry) = (bass, true);
        let mut handler = session.handler();
        handler(note_on(60, 99));
        session.poll(&mut a);
        assert_eq!(a.entry_held, [(0, 60)]);
        assert_eq!(session.live.pop(), Some(Message::note(0, 60, 99)));
        // A full mailbox loses the release: everything is let go instead.
        for _ in 0..LIVE_QUEUE {
            session.live.push(Message::note(0, 1, 1)).unwrap();
        }
        handler(note_off(60));
        session.poll(&mut a);
        assert!(a.entry_held.is_empty() && a.entry_notes.is_empty());
        assert!(session.release, "waits for room");
        session.live.clear();
        session.poll(&mut a);
        assert_eq!((session.live.pop(), session.release), (Some(Message::Lost), false));
        // So does an input that lost messages itself.
        handler(note_on(62, 99));
        session.poll(&mut a);
        assert_eq!(a.entry_held, [(0, 62)]);
        session.live.clear();
        handler(Message::Lost);
        session.poll(&mut a);
        assert!(a.entry_held.is_empty());
        assert_eq!((session.live.pop(), session.live.pop()), (Some(Message::Lost), None));
        // With no input open, turning MIDI off has nothing to let go.
        session.open(&mut a, None);
        session.poll(&mut a);
        assert_eq!(session.live.pop(), None);
    }

    #[test]
    fn the_engine_learns_the_live_track() {
        let mut a = app();
        let (tx, mut rx) = spsc::channel::<Command>(16);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 48_000, "Test".into());
        a.tick();
        a.tick();
        a.track = 2;
        a.tick();
        let sent: Vec<u8> = std::iter::from_fn(|| rx.pop())
            .filter_map(|c| if let Command::SetLiveTrack(t) = c { Some(t) } else { None })
            .collect();
        assert_eq!(sent, [0, 2], "sent once per change");
    }

    #[test]
    fn reconnecting_resets_playback_and_meters() {
        let mut a = app();
        a.playing = true;
        a.meters[0] = 0.5;
        a.loudness = [-20.0; 3];
        let (tx, _rx) = spsc::channel::<Command>(4);
        a.reconnect(EngineLink::new(tx, Arc::new(Shared::new())), 44_100, "Test 44100 Hz".into());
        assert!(a.link.is_some() && !a.playing && a.meters[0] == 0.0 && a.loudness[0].is_nan());
        assert_eq!(a.sample_rate, 44_100);
        a.audio_failed("unplugged".into());
        assert!(a.link.is_none());
        assert_eq!(a.audio_label, "audio offline");
        assert!(a.status_text().unwrap().contains("Reconnecting"));
    }

    #[test]
    fn draws_without_panicking_at_any_size() {
        let mut a = app();
        let synth = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        for (w, h) in [(20, 5), (64, 16), (80, 24), (120, 40), (300, 80), (300, 200)] {
            let mut s = Screen::new(w, h);
            for (roll, note) in [(false, 48), (true, 0), (true, 127), (true, 60)] {
                (a.roll, a.roll_note, a.track) = (roll, note, if roll { synth } else { 0 });
                let picker = DevicePicker {
                    devices: vec![Device { id: "{x}".into(), name: "Speakers".into(), is_default: true }],
                    cursor: 1,
                    low_latency: false,
                    inputs: vec![Device { id: "{m}".into(), name: "Microphone".into(), is_default: true }],
                    input_cursor: 1,
                    input_page: false,
                };
                let input_picker = DevicePicker { input_page: true, ..picker.clone() };
                for mode in [
                    Mode::Normal,
                    Mode::Help(0),
                    Mode::Help(usize::MAX),
                    Mode::AddTrack,
                    Mode::Prompt(PromptKind::Export, "x".into()),
                    Mode::Plugins(PluginPicker { target: PluginFor::Track, cursor: 0 }),
                    Mode::Plugins(PluginPicker { target: PluginFor::Slot(ChainId::Master, 7), cursor: 3 }),
                    Mode::Devices(picker.clone()),
                    Mode::Devices(input_picker.clone()),
                    Mode::MidiInputs(MidiPicker {
                        output: false,
                        ports: vec![midi::Port { id: "0".into(), name: "Keys".into() }],
                        cursor: 0,
                    }),
                    Mode::MidiInputs(MidiPicker { ports: Vec::new(), cursor: 0, output: true }),
                ] {
                    a.mode = mode;
                    a.draw(&mut s);
                    let mut out = String::new();
                    s.flush_into(&mut out);
                }
            }
        }
        (a.roll, a.track) = (false, 0);
        a.mode = Mode::Normal;
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        assert!(s.row_text(0).contains("TINVO"));
        assert!(s.row_text(2).contains("Kick"));
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(36), "C2");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(0), "C-1");
        assert_eq!(note_name(127), "G9");
        // In a grid cell, every name takes at most its three columns.
        assert!((0..=127).all(|n| cell_note_name(n).chars().count() <= 3));
        assert_eq!(
            (cell_note_name(1), cell_note_name(0), cell_note_name(61)),
            ("C#-".into(), "C-1".into(), "C#4".into())
        );
    }

    #[test]
    fn undo_brings_back_each_plugin_s_state_where_its_plugin_lands() {
        use crate::clap::PluginRef;
        let (one, two) = (PluginRef::new("com.example.one").unwrap(), PluginRef::new("com.example.two").unwrap());
        let mut a = app();
        let n = a.project.tracks.len() as u8;
        a.edit(Edit::AddTrack(InstrumentKind::Plugin(one)));
        a.edit(Edit::AddTrack(InstrumentKind::Plugin(two)));
        let (first, second): (Arc<[u8]>, Arc<[u8]>) = (vec![1u8].into(), vec![2u8, 2].into());
        assert!(a.project.set_plugin_state(PluginPlace::Track(n), Some(first.clone())));
        assert!(a.project.set_plugin_state(PluginPlace::Track(n + 1), Some(second.clone())));
        // Both gone in one step; undone, the second track comes back first,
        // and moves as the first comes back before it.
        a.edit_group(vec![Edit::RemoveTrack(n), Edit::RemoveTrack(n)], "delete tracks");
        assert_eq!(a.project.tracks.len(), usize::from(n));
        a.undo();
        assert_eq!(a.project.plugin_state(PluginPlace::Track(n)), Some(&first));
        assert_eq!(a.project.plugin_state(PluginPlace::Track(n + 1)), Some(&second));
        a.redo();
        a.undo();
        assert_eq!(a.project.plugin_state(PluginPlace::Track(n + 1)), Some(&second));
        // The same plugin put in a slot again starts afresh: a change, undone
        // with its state.
        let slot = PluginPlace::Slot(ChainId::Track(n), 0);
        let put = Edit::SetSlot { chain: ChainId::Track(n), slot: 0, kind: Some(EffectKind::Plugin(one)) };
        assert!(a.edit(put));
        assert!(a.project.set_plugin_state(slot, Some(first.clone())));
        a.dirty = false;
        assert!(a.edit(put));
        assert_eq!(a.project.plugin_state(slot), None);
        assert!(a.dirty);
        a.undo();
        assert_eq!(a.project.plugin_state(slot), Some(&first));
    }

    #[test]
    fn unsaved_edits_are_autosaved_and_saving_removes_the_autosave() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-autosave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.tvo.autosave");
        let mut a = app();
        a.autosave = Autosave::at(file.clone());
        let t0 = Instant::now();
        a.tick_autosave(t0);
        assert!(!file.exists(), "nothing to save yet");
        keys(&mut a, &[Key::Enter]);
        assert!(a.dirty && a.revision == 1);
        a.tick_autosave(t0);
        let written = Project::load(&file).unwrap();
        assert_eq!(written.to_text(), a.project.to_text(), "the autosave is the project as edited");
        // The next edit waits for the interval.
        keys(&mut a, &[Key::Right, Key::Enter]);
        a.tick_autosave(t0 + autosave::INTERVAL / 2);
        assert_ne!(Project::load(&file).unwrap().to_text(), a.project.to_text());
        a.tick_autosave(t0 + autosave::INTERVAL);
        assert_eq!(Project::load(&file).unwrap().to_text(), a.project.to_text());
        // Saving makes it stale: it goes, and later autosaves sit next to the save.
        a.save_to(dir.join("song.tvo"));
        assert!(!file.exists() && !a.dirty);
        assert_eq!(a.autosave.path(), Some(file.as_path()));
        keys(&mut a, &[Key::Right, Key::Enter]);
        let kept = a.autosave_now();
        assert!(file.exists(), "an abnormal end writes at once");
        assert_eq!(kept, format!("; the unsaved edits were autosaved to {}", file.display()));
        a.save_to(dir.join("song.tvo"));
        assert_eq!(a.autosave_now(), "", "nothing to keep");
        drop(a);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_autosave_is_reported_once() {
        let dir = std::env::temp_dir().join(format!("tinvo-app-autosave-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A directory where the file should be makes every write fail.
        let file = dir.join("song.tvo.autosave");
        std::fs::create_dir_all(&file).unwrap();
        let mut a = app();
        a.autosave = Autosave::at(file);
        keys(&mut a, &[Key::Enter]);
        let t0 = Instant::now();
        a.tick_autosave(t0);
        assert!(a.status_text().unwrap().contains("Autosave failed"), "{:?}", a.status_text());
        a.set_status("other");
        keys(&mut a, &[Key::Right, Key::Enter]);
        a.tick_autosave(t0 + autosave::INTERVAL);
        assert_eq!(a.status_text(), Some("other"), "not repeated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A keymap in which every action has one key of its own, none of them
    /// a default key.
    fn moved_keys() -> Keymap {
        let mut k = Keymap::default();
        for (i, &a) in Action::ALL.iter().enumerate() {
            k.bind(a, vec![Key::Char(char::from_u32(0x100 + i as u32).unwrap())]);
        }
        k.check().unwrap();
        k
    }

    /// Everything a key can change, to compare two apps.
    #[allow(clippy::type_complexity)]
    fn state(a: &App) -> (Project, [usize; 8], u8, Mode, [bool; 5], Focus, Page, Vec<Step>) {
        (
            a.project.clone(),
            [a.track, a.step, a.param, a.pattern, a.song_cursor, a.lane, a.undo.len(), a.redo.len()],
            a.roll_note,
            a.mode.clone(),
            [a.roll, a.song_view, a.auto_view, a.dirty, a.quit],
            a.focus,
            a.page,
            a.brushes.clone(),
        )
    }

    #[test]
    fn every_action_works_the_same_on_any_key() {
        enum Press {
            Do(Action),
            Raw(Key),
        }
        use Action::*;
        use Press::{Do, Raw};
        let synth = Project::demo().tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        let mut script = vec![
            Do(Right),
            Do(Right),
            Do(Enter),
            Do(VelocityDown),
            Do(VelocityUp),
            Do(Longer),
            Do(Shorter),
            Do(ChanceDown),
            Do(ChanceUp),
            Do(Ratchet),
            Do(Earlier),
            Do(Later),
            Do(PitchUp),
            Do(PitchDown),
            Do(OctaveUp),
            Do(OctaveDown),
            Do(Last),
            Do(First),
            Do(Clear),
            Do(Down),
            Do(Enter),
            Do(Up),
            Do(Copy),
            Do(NextPattern),
            Do(Paste),
            Do(ClearPattern),
            Do(PrevPattern),
            Do(TempoUp),
            Do(TempoDown),
            Do(SwingUp),
            Do(SwingDown),
            Do(PatternShorter),
            Do(PatternLonger),
            Do(Mute),
            Do(Solo),
            Do(Preview),
            Do(StepEntry),
            Do(StepEntry),
            Do(Focus),
            Do(Down),
            Do(Right),
            Do(CoarseUp),
            Do(Left),
            Do(CoarseDown),
            Do(Default),
            Do(Page),
            Do(Down),
            Do(Right),
            Do(Automate),
            Do(Enter),
            Do(PointUp),
            Do(PointCoarseDown),
            Do(PointDown),
            Do(PointCoarseUp),
            Do(Ramp),
            Do(Right),
            Do(Enter),
            Do(Clear),
            Do(Down),
            Do(Up),
            Do(RemoveLane),
            Do(Automate),
            Do(Page),
            Do(Page),
        ];
        script.extend((0..synth).map(|_| Do(Down)));
        script.extend([
            Do(PianoRoll),
            Do(Up),
            Do(RollOctaveUp),
            Do(Enter),
            Do(RollOctaveDown),
            Do(Enter),
            Do(Chord),
            Do(Right),
            Do(Enter),
            Do(Clear),
            Do(PianoRoll),
            Do(Chord),
            Do(SongView),
            Do(Enter),
            Do(Enter),
            Do(Up),
            Do(Down),
            Do(Up),
            Do(Left),
            Do(LoopStart),
            Do(Right),
            Do(LoopEnd),
            Do(NoLoop),
            Do(Clear),
            Do(Last),
            Do(First),
            Do(PianoRoll),
            Do(SongView),
            Do(Undo),
            Do(Undo),
            Do(Redo),
            Do(Help),
            Do(Down),
            Do(Down),
            Do(Up),
            Raw(Key::Esc),
            Do(AddTrack),
            Raw(Key::Char('2')),
            Do(RenameTrack),
            Raw(Key::Char('z')),
            Raw(Key::Enter),
            Do(SaveAs),
            Raw(Key::Esc),
            Do(Export),
            Raw(Key::Esc),
            Do(LoadSample),
            Do(DeleteTrack),
            Raw(Key::Char('y')),
            Do(Save),
            Raw(Key::Esc),
            Do(Quit),
            Raw(Key::Char('n')),
        ]);
        let mut by_default = app();
        let mut moved = app()
            .with_settings(crate::settings::Settings { keys: moved_keys(), ..crate::settings::Settings::default() });
        for (n, press) in script.iter().enumerate() {
            let (d, m) = match *press {
                Do(a) => (a.defaults()[0], moved.keys.keys(a)[0]),
                Raw(k) => (k, k),
            };
            by_default.handle_key(d);
            moved.handle_key(m);
            assert!(state(&by_default) == state(&moved), "after press {n} ({d:?})");
        }
        assert!(by_default.undo.len() > 20, "the script did little");
        assert_eq!(by_default.project.tracks.len(), app().project.tracks.len(), "added, then deleted");
        assert!(!by_default.quit && by_default.mode == Mode::Normal);
    }

    #[test]
    fn rebound_default_keys_do_nothing() {
        let mut a = app().with_settings(Settings { keys: moved_keys(), ..Settings::default() });
        let before = state(&a);
        for view in 0..4 {
            match view {
                1 => a.focus = Focus::Params,
                2 => (a.focus, a.song_view) = (Focus::Grid, true),
                3 => (a.song_view, a.auto_view) = (false, true),
                _ => {}
            }
            let expected = state(&a);
            for act in Action::ALL {
                for &k in act.defaults() {
                    // Esc is no action's default; Enter, the arrows and the rest are.
                    a.handle_key(k);
                    assert!(state(&a) == expected, "{k:?} still does {}", act.id());
                }
            }
        }
        assert!(before.0 == a.project);
    }

    #[test]
    fn hints_and_the_key_list_name_the_bound_keys() {
        let settings = settings::parse(
            "[keys]\nundo = z ctrl+z\nplay = f5\nhelp = h\nvelocity_down = ö\nvelocity_up = ç\npattern_shorter =\n",
        )
        .unwrap();
        let mut a = app().with_settings(settings);
        let mut s = Screen::new(140, 40);
        a.draw(&mut s);
        let bottom = s.row_text(39);
        assert!(bottom.contains("ö ç vel") && bottom.contains("z undo  F5 play  h help"), "{bottom}");
        a.handle_key(Key::Char('h'));
        assert_eq!(a.mode, Mode::Help(0));
        a.draw(&mut s);
        let text: Vec<String> = (0..40).map(|y| s.row_text(y)).collect();
        let line = |id: &str| text.iter().find(|l| l.contains(&format!(" {id} "))).cloned().unwrap_or_default();
        assert!(line("undo").trim_start().starts_with("z Ctrl+Z"), "{}", line("undo"));
        assert!(line("pattern_shorter").trim_start().starts_with("(unbound)"), "{}", line("pattern_shorter"));
        // Scrolling stops once the last line is in view, then any other key closes.
        for _ in 0..500 {
            a.handle_key(Key::Down);
        }
        let Mode::Help(top) = a.mode else { panic!("{:?}", a.mode) };
        assert_eq!(top, a.help_lines().len() - 38);
        a.draw(&mut s);
        assert!(s.row_text(39).contains("in other prompts"), "{}", s.row_text(39));
        let vel = a.help_lines().into_iter().find(|l| l.text.starts_with("velocity_down ")).unwrap();
        assert!(vel.keys.starts_with('ö'), "{}", vel.keys);
        a.handle_key(Key::Up);
        assert_eq!(a.mode, Mode::Help(top - 1));
        a.handle_key(Key::Char('x'));
        assert_eq!(a.mode, Mode::Normal);
        a.handle_key(Key::Char('l'));
        assert!(!a.dirty, "l has no action now");
        a.mode = Mode::Normal;
        a.focus = Focus::Params;
        a.draw(&mut s);
        assert!(s.row_text(39).contains("PgUp PgDn coarse  0 default"), "{}", s.row_text(39));
    }

    #[test]
    fn the_panel_hints_a_plugin_s_window_key() {
        let mut a = app();
        a.focus = Focus::Params;
        let mut s = Screen::new(160, 40);
        a.draw(&mut s);
        assert!(!s.row_text(39).contains("c window"), "{}", s.row_text(39));
        let r = PluginRef::new("org.tinvo.test.hint").unwrap();
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Plugin(r))));
        a.track = a.project.tracks.len() - 1;
        a.draw(&mut s);
        assert!(s.row_text(39).contains("c window"), "{}", s.row_text(39));
        a.page = Page::Inserts;
        a.draw(&mut s);
        assert!(s.row_text(39).contains("c plugin window"), "{}", s.row_text(39));
    }

    #[test]
    fn what_a_step_is_shows_without_its_colour() {
        let mut a = app();
        let track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        let note = Step::new(60, 100, 1);
        let steps = [note, note.with_notes(&[60, 64, 67]), Step { chance: 50, ..note }];
        for (i, st) in steps.into_iter().enumerate() {
            a.edit(Edit::SetStep { track: track as u8, pattern: 0, step: i as u8, value: Some(st) });
        }
        let s = frame(&a);
        let look = |i: u16| s.style_at(LEFT + i * CELL, 2 + track as u16);
        assert_eq!(
            [0, 1, 2].map(|i| (look(i).bold, look(i).underline)),
            [(false, false), (true, false), (false, true)]
        );
        // In the piano roll a step that may not play is drawn lighter.
        a.track = track;
        a.roll_note = 60;
        keys(&mut a, &[Key::Char('v')]);
        let rows = screen_text(&a);
        assert!(rows.contains('■') && rows.contains('▒'), "{rows}");
    }

    #[test]
    fn wide_names_keep_to_their_cell_of_the_panel() {
        assert_eq!(param_cell("Cutoff", ' ', "1200.0 Hz"), "Cutoff          1200.0 Hz");
        for (label, value) in [("カットオフ周波数エンベロープ", "0.5"), ("A name past its cell", "低音ベース低音")]
        {
            let cell = param_cell(label, '•', value);
            assert_eq!(screen::text_width(&cell), 25, "{cell}");
        }
    }

    /// One step of a random walk through the editor: a key, a click, a note
    /// or an answer to a prompt. Prompts for files are cancelled.
    fn random_input(a: &mut App, r: &mut crate::dsp::noise::Rng, (w, h): (u16, u16)) {
        const ANSWERS: [&str; 12] = [
            "A minor",
            "fit",
            "off",
            "t 80",
            "8",
            "110%",
            "+3",
            "x y",
            "",
            "chromatic 10% 0ms",
            "鼓鼓鼓鼓鼓鼓鼓",
            "red on blue bold",
        ];
        const KEYS: [Key; 16] = [
            Key::Up,
            Key::Down,
            Key::Left,
            Key::Right,
            Key::Enter,
            Key::Tab,
            Key::Delete,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::PageDown,
            Key::Char(' '),
            Key::Ctrl('z'),
            Key::Ctrl('y'),
            Key::F(2),
            Key::Esc,
        ];
        let mut pick = |n: usize| (r.next_u64() % n as u64) as usize;
        if let Mode::Prompt(kind, _) = &a.mode {
            use PromptKind::*;
            if !matches!(kind, SaveAs | Export | LoadSample | PlaceClip | SaveSound | LoadSound) {
                (0..40).for_each(|_| a.handle_key(Key::Backspace));
                ANSWERS[pick(ANSWERS.len())].chars().for_each(|c| a.handle_key(Key::Char(c)));
                a.handle_key(Key::Enter);
            }
            if matches!(a.mode, Mode::Prompt(..)) {
                a.handle_key(Key::Esc);
            }
            return;
        }
        let byte = pick(128) as u8;
        match pick(20) {
            0..=12 => a.handle_key(Key::Char(char::from(33 + pick(94) as u8))),
            13..=16 => a.handle_key(KEYS[pick(KEYS.len())]),
            17 => a.midi_message(match pick(3) {
                0 => Message::NoteOn { channel: 0, note: byte, velocity: 90 },
                1 => Message::NoteOff { channel: 0, note: byte },
                _ => Message::Control { channel: 0, controller: pick(30) as u8, value: byte },
            }),
            _ => {
                let kind = [
                    MouseKind::Press(Button::Left),
                    MouseKind::Press(Button::Right),
                    MouseKind::Drag(Button::Left),
                    MouseKind::Release,
                    MouseKind::ScrollUp,
                    MouseKind::ScrollDown,
                ][pick(6)];
                a.handle_mouse(Mouse { kind, x: pick(usize::from(w)) as u16, y: pick(usize::from(h)) as u16 });
            }
        }
    }

    /// Whatever is pressed: nothing panics, the project can be saved and
    /// loaded at any time, and undo goes back to the start and redo to the
    /// end.
    #[test]
    fn random_walks_through_the_editor_leave_a_project_that_saves_and_undoes() {
        const SIZES: [(u16, u16); 8] =
            [(64, 16), (64, 40), (80, 24), (110, 30), (300, 17), (200, 60), (40, 10), (1, 1)];
        for seed in 0..48 {
            let start = if seed % 2 == 0 { Project::demo() } else { Project::starter() };
            let mut r = crate::dsp::noise::Rng::new(seed);
            let mut a = App::new(start.clone(), None, None, 48_000, "test".into());
            a.home = std::env::temp_dir().join("tinvo-no-such-home");
            let mut size = SIZES[3];
            for n in 0..300 {
                if r.next_u64() % 40 == 0 {
                    size = SIZES[(r.next_u64() % SIZES.len() as u64) as usize];
                }
                random_input(&mut a, &mut r, size);
                a.quit = false;
                a.draw(&mut Screen::new(size.0, size.1));
                if n % 25 == 24 {
                    assert!(
                        Project::from_text(&a.project.to_text()).as_ref() == Ok(&a.project),
                        "walk {seed}, step {n}"
                    );
                }
            }
            let (end, steps) = (a.project.clone(), a.undo.len());
            a.redo.clear();
            (0..steps).for_each(|_| a.undo());
            assert!(a.project == start, "walk {seed}: undo leads elsewhere");
            (0..steps).for_each(|_| a.redo());
            assert!(a.project == end, "walk {seed}: redo leads elsewhere");
        }
    }

    #[test]
    fn hints_are_whole_and_end_with_the_way_out_at_any_width() {
        let mut a = app();
        keys(&mut a, &[Key::Char('S')]);
        a.edit(Edit::InsertSongEntry { index: 0, pattern: 0 });
        a.status = None;
        for w in [MIN_W, 96, 180] {
            let mut s = Screen::new(w, 30);
            a.draw(&mut s);
            let line = (2..29).map(|y| s.row_text(y)).find(|r| r.contains(" row  ")).unwrap();
            assert!(line.trim_end().ends_with("  S grid"), "{w}: {line}");
        }
        let hints = ["a one", "b two", "c three"];
        assert_eq!(fit_hints(&hints, "Esc close", 100), "a one  b two  c three  Esc close");
        assert_eq!(fit_hints(&hints, "Esc close", 31), "a one  b two  Esc close");
        assert_eq!(fit_hints(&hints, "Esc close", 5), "Esc close");
    }

    #[test]
    fn long_news_takes_the_rows_above_and_stays_as_long_as_it_takes_to_read() {
        let mut a = app();
        let mut s = Screen::new(MIN_W, MIN_H);
        let end = "The system cannot find the path specified. (os error 3)";
        a.set_status(format!("Cannot save C:\\Users\\someone\\Music\\{}\\song.tvo: {end}", "a folder ".repeat(4)));
        a.draw(&mut s);
        let rows: Vec<String> = (0..MIN_H).map(|y| s.row_text(y).trim_end().to_string()).collect();
        let news = rows[usize::from(MIN_H) - 3..].join(" ");
        assert!(news.contains("Cannot save") && news.ends_with(end), "{news}");
        // What it covers is not clicked through it.
        assert_eq!(a.target_at(3, MIN_H - 2), Some(Target::Inert));
        // More than three rows of it are cut, and seen to be.
        a.set_status("word ".repeat(80));
        a.draw(&mut s);
        assert!(s.row_text(MIN_H - 1).trim_end().ends_with('…'), "{}", s.row_text(MIN_H - 1));
        assert!(!s.row_text(MIN_H - 4).contains("word"));
        // A path without a space goes on in the next row.
        assert_eq!(wrap("to /a/very/long/path", 8), ["to", "/a/very/", "long/pat", "h"]);
        assert_eq!(wrap("鼓", 1), [""], "what no row can hold ends too");
        assert_eq!(news_time("Group 1 muted"), Duration::from_secs(STATUS_SECONDS));
        assert_eq!(news_time(&"x".repeat(180)), Duration::from_secs(15));
    }

    #[test]
    fn an_audio_track_s_panel_says_nothing_of_steps() {
        let mut a = app();
        assert!(a.edit(Edit::AddTrack(InstrumentKind::Audio)));
        for (t, says) in [(0, true), (a.project.tracks.len() - 1, false)] {
            a.track = t;
            let rows = screen_text(&a);
            assert_eq!(rows.contains("new step:") || rows.contains(" step 1:"), says, "{rows}");
        }
    }

    #[test]
    fn a_click_that_ends_a_wait_for_a_knob_says_so() {
        let (mut a, _) = knobs_app();
        press(&mut a, '*');
        assert!(a.learning.is_some());
        frame(&a);
        a.handle_mouse(Mouse { kind: MouseKind::Press(Button::Left), x: 50, y: 0 });
        assert!(a.learning.is_none());
        assert!(a.status_text().unwrap().starts_with("No controller moved"), "{:?}", a.status_text());
    }

    #[test]
    fn the_theme_colours_the_screen() {
        let mut a = app();
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        let header = Style::fg(Color::Indexed(231)).on(Color::Indexed(24));
        assert_eq!(s.style_at(0, 0), header.bold());
        assert_eq!(s.style_at(99, 0).bg, Color::Indexed(24), "the meter on the bar");
        let cursor = (LEFT, 2);
        assert_eq!(s.style_at(cursor.0, cursor.1), Style::fg(Color::Indexed(16)).on(Color::Indexed(231)));
        a = a.with_settings(settings::parse("[theme]\nbase = light\nheader = bright-white on #102030 bold\n").unwrap());
        a.draw(&mut s);
        assert_eq!(s.style_at(0, 0), Style::fg(Color::BrightWhite).on(Color::Rgb(16, 32, 48)).bold());
        assert_eq!(s.style_at(cursor.0, cursor.1), Theme::built_in("light").unwrap().get(Role::Cursor));
        assert_eq!(s.style_at(0, 29).bg, Color::Indexed(252), "the light status bar");
        // The terminal's own colours, and its own background behind them.
        a = a.with_settings(settings::parse("[theme]\nbase = terminal\n").unwrap());
        a.draw(&mut s);
        assert_eq!(s.style_at(0, 0), Style::fg(Color::BrightWhite).on(Color::Blue).bold());
        let mut out = String::new();
        s.flush_into(&mut out);
        assert!(!out.contains("38;5;") && !out.contains("48;5;"), "{out}");
    }

    #[test]
    fn the_piano_roll_holds_a_note_past_the_end_of_the_pattern_into_its_start() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        let (track, len) = (a.track as u8, 8u8);
        a.edit(Edit::SetPatternLength { pattern: 0, len });
        for step in 0..MAX_STEPS as u8 {
            a.edit(Edit::SetStep { track, pattern: 0, step, value: None });
        }
        // Hidden past the pattern's end: plays nothing, so holds nothing.
        a.edit(Edit::SetStep { track, pattern: 0, step: 12, value: Some(Step::new(50, 100, 8)) });
        a.edit(Edit::SetStep { track, pattern: 0, step: 6, value: Some(Step::new(60, 100, 4)) });
        a.edit(Edit::SetStep { track, pattern: 0, step: 1, value: Some(Step::new(62, 100, 20)) });
        let held = a.held_notes();
        let at = |step: usize, note: u8| held[step] >> note & 1 == 1;
        let sixty: Vec<usize> = (0..MAX_STEPS).filter(|&i| at(i, 60)).collect();
        assert_eq!(sixty, [0, 1, 7], "steps 7, then 0 and 1 of the next pass");
        // Longer than the pattern: everywhere but its own step.
        let long: Vec<usize> = (0..MAX_STEPS).filter(|&i| at(i, 62)).collect();
        assert_eq!(long, [0, 2, 3, 4, 5, 6, 7]);
        assert!((0..MAX_STEPS).all(|i| !at(i, 50)));
        a.roll = true;
        a.roll_note = 60;
        let mut s = Screen::new(100, 30);
        a.draw(&mut s);
        let row = (2..28).find(|&y| s.row_text(y).contains(" C4 ") || s.row_text(y).contains("C4 │")).unwrap();
        let cell = |i: u16| s.row_text(row).chars().skip(usize::from(LEFT + i * CELL)).take(3).collect::<String>();
        assert_eq!(cell(0), "───");
        assert_eq!(cell(7), "───");
        assert_eq!(cell(6), "■■■");
        assert_ne!(cell(2), "───");
    }

    #[test]
    fn the_recovery_screen_takes_only_clear_answers() {
        assert_eq!(recovery_key(Key::Char('y')), Some(Some(Recovery::Recover)));
        assert_eq!(recovery_key(Key::Char('N')), Some(Some(Recovery::Discard)));
        assert_eq!(recovery_key(Key::Esc), Some(None));
        assert_eq!(recovery_key(Key::Ctrl('c')), Some(None));
        // A stray key, Enter included, decides nothing.
        assert_eq!(recovery_key(Key::Enter), None);
        assert_eq!(recovery_key(Key::Char(' ')), None);
        assert_eq!(age(Duration::from_secs(42)), "42 s ago");
        assert_eq!(age(Duration::from_secs(185)), "3 min ago");
        assert_eq!(age(Duration::from_secs(7300)), "2 h ago");
        assert_eq!(age(Duration::from_secs(200_000)), "2 days ago");
    }

    fn frame(a: &App) -> Screen {
        let mut s = Screen::new(110, 30);
        a.draw(&mut s);
        s
    }

    /// Draws `a` and returns a cell where `t` is.
    fn spot(a: &App, t: Target) -> (u16, u16) {
        frame(a);
        let hits = a.hits.borrow();
        let h = hits.iter().find(|h| h.target == t).unwrap_or_else(|| panic!("{t:?} is not drawn"));
        (h.x + h.width / 2, h.y)
    }

    fn mouse(a: &mut App, kind: MouseKind, (x, y): (u16, u16)) {
        a.handle_mouse(Mouse { kind, x, y });
    }

    fn click(a: &mut App, t: Target) {
        let at = spot(a, t);
        mouse(a, MouseKind::Press(Button::Left), at);
        mouse(a, MouseKind::Release, at);
    }

    /// Moves the settings page's cursor to action `a`.
    fn to_action(a: &mut App, action: Action) {
        a.settings_page.cursor[0] = actions_by_context().iter().position(|&x| x == action).unwrap();
    }

    #[test]
    fn the_settings_page_adds_and_removes_keys() {
        let mut a = app();
        keys(&mut a, &[Key::F(2)]);
        assert_eq!((a.mode.clone(), a.settings_page.tab), (Mode::Settings, SettingsTab::Keys));
        // Enter waits for a key, which is added to the action.
        to_action(&mut a, Action::Undo);
        keys(&mut a, &[Key::Enter]);
        assert!(a.settings_page.capture);
        assert!(frame(&a).row_text(28).contains("Press the key to add to undo"), "{}", frame(&a).row_text(28));
        keys(&mut a, &[Key::Char('z')]);
        assert_eq!(a.keys.keys(Action::Undo), [Key::Char('u'), Key::Ctrl('z'), Key::Char('z')]);
        assert!(a.settings_changed && !a.settings_page.capture);
        // The wheel does not move the cursor off the action a key is
        // waited for.
        let undo = a.settings_page.cursor[0];
        keys(&mut a, &[Key::Enter]);
        mouse(&mut a, MouseKind::ScrollDown, (10, 10));
        assert_eq!(a.settings_page.cursor[0], undo);
        mouse(&mut a, MouseKind::ScrollUp, (10, 10));
        assert_eq!(a.settings_page.cursor[0], undo);
        keys(&mut a, &[Key::Esc]);
        // A key another action has where both work is refused.
        keys(&mut a, &[Key::Enter, Key::Char('n')]);
        assert_eq!(a.keys.keys(Action::Undo).len(), 3);
        assert!(a.status_text().unwrap().starts_with("Not changed: n is bound to both"), "{:?}", a.status_text());
        // Even keys that mean something on this page can be given.
        keys(&mut a, &[Key::Enter, Key::Char('r')]);
        assert!(a.status_text().unwrap().contains("bound to both"), "r renames tracks: {:?}", a.status_text());
        keys(&mut a, &[Key::Enter, Key::Esc]);
        assert_eq!(a.status_text(), Some("No key added"));
        assert_eq!(a.mode, Mode::Settings, "Esc while waiting only cancels the wait");
        // Up to eight keys.
        for n in 3..8 {
            keys(&mut a, &[Key::Enter, Key::F(n)]);
        }
        assert_eq!(a.keys.keys(Action::Undo).len(), 8, "{:?}", a.status_text());
        keys(&mut a, &[Key::Enter, Key::F(8)]);
        assert_eq!(a.status_text(), Some("Not changed: undo has 8 keys, the most it can"));
        assert_eq!(a.keys.keys(Action::Undo).len(), 8);
        for _ in 3..8 {
            keys(&mut a, &[Key::Delete]);
        }
        // Del removes the last key, r puts the defaults back.
        keys(&mut a, &[Key::Delete, Key::Delete]);
        assert_eq!(a.keys.keys(Action::Undo), [Key::Char('u')]);
        keys(&mut a, &[Key::Char('r')]);
        assert_eq!(a.keys.keys(Action::Undo), Action::Undo.defaults());
        // The keys that open this page and quit keep one key each.
        for action in [Action::Settings, Action::Quit] {
            to_action(&mut a, action);
            for _ in 0..4 {
                keys(&mut a, &[Key::Delete]);
            }
            assert_eq!(a.keys.keys(action).len(), 1, "{action:?}");
            assert!(a.status_text().unwrap().ends_with("keeps at least one key"), "{:?}", a.status_text());
        }
        // The new keys work at once: a new key for the settings page closes it.
        keys(&mut a, &[Key::Char('r')]);
        to_action(&mut a, Action::Settings);
        keys(&mut a, &[Key::Enter, Key::F(9), Key::F(9)]);
        assert_eq!(a.mode, Mode::Normal);
        assert!(
            a.status_text().unwrap().contains("apply until TINVO quits"),
            "no settings file: {:?}",
            a.status_text()
        );
        keys(&mut a, &[Key::F(9)]);
        assert_eq!(a.mode, Mode::Settings);
    }

    #[test]
    fn the_settings_page_changes_colours_and_the_mouse() {
        let mut a = app();
        keys(&mut a, &[Key::Char('P'), Key::Right]);
        assert_eq!(a.settings_page.tab, SettingsTab::Colours);
        // The base theme cycles; a colour of one's own stays.
        let cursor_row = 1 + Role::ALL.iter().position(|&r| r == Role::Cursor).unwrap();
        a.settings_page.cursor[1] = cursor_row;
        keys(&mut a, &[Key::Enter]);
        assert!(matches!(&a.mode, Mode::Prompt(PromptKind::Style(Role::Cursor), _)));
        assert!(frame(&a).row_text(28).starts_with("  Colour of cursor"), "the page stays: {}", frame(&a).row_text(28));
        if let Mode::Prompt(k, _) = a.mode.clone() {
            a.mode = Mode::Prompt(k, "green on black bold".into());
        }
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.mode, Mode::Settings);
        assert_eq!(a.theme.get(Role::Cursor), Style::fg(Color::Green).on(Color::Black).bold());
        a.settings_page.cursor[1] = 0;
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.theme_base, "light");
        assert_eq!(a.theme.get(Role::Title), Theme::built_in("light").unwrap().get(Role::Title));
        assert_eq!(a.theme.get(Role::Cursor), Style::fg(Color::Green).on(Color::Black).bold());
        // A mistake in a colour changes nothing; Esc keeps it.
        a.settings_page.cursor[1] = cursor_row;
        keys(&mut a, &[Key::Enter]);
        if let Mode::Prompt(k, _) = a.mode.clone() {
            a.mode = Mode::Prompt(k, "pink".into());
        }
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Not changed: unknown colour 'pink'"), "{:?}", a.status_text());
        keys(&mut a, &[Key::Enter, Key::Esc]);
        assert_eq!(a.mode, Mode::Settings);
        assert_eq!(a.theme.get(Role::Cursor), Style::fg(Color::Green).on(Color::Black).bold());
        // r puts the base theme's colour back.
        keys(&mut a, &[Key::Char('r')]);
        assert_eq!(a.theme.get(Role::Cursor), Theme::built_in("light").unwrap().get(Role::Cursor));
        // The mouse: off asks the terminal to let go of it.
        keys(&mut a, &[Key::Right, Key::Enter]);
        assert_eq!(a.settings_page.tab, SettingsTab::Options);
        assert!(!a.mouse);
        assert_eq!(a.take_mouse_request(), Some(false));
        keys(&mut a, &[Key::Char('r')]);
        assert_eq!((a.mouse, a.take_mouse_request()), (true, Some(true)));
        // The recording options cycle through their values.
        keys(&mut a, &[Key::Down, Key::Enter]);
        assert!(a.recording.replace);
        assert_eq!(a.status_text(), Some("record_mode = replace"));
        keys(&mut a, &[Key::Down, Key::Down, Key::Enter, Key::Enter, Key::Enter]);
        assert_eq!(a.recording.count_in, 0, "count_in wraps");
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.recording, Recording { replace: true, quantize: false, count_in: 1, round_trip_us: 0 });
        assert!((0..30).any(|y| frame(&a).row_text(y).starts_with("  * count_in           1 ")));
        keys(&mut a, &[Key::Char('r')]);
        assert_eq!(a.recording.count_in, 0);
        keys(&mut a, &[Key::Right]);
        assert_eq!(a.settings_page.tab, SettingsTab::Keys, "the tabs wrap");
    }

    #[test]
    fn closing_the_settings_page_writes_the_changes_into_the_file() {
        let dir = std::env::temp_dir().join(format!("tinvo-settings-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("tinvo.conf");
        let mut a = app().with_settings_file(Some(path.clone()));
        // Nothing changed, nothing written.
        keys(&mut a, &[Key::F(2), Key::Esc]);
        assert!(!path.exists());
        keys(&mut a, &[Key::F(2)]);
        to_action(&mut a, Action::Redo);
        keys(&mut a, &[Key::Delete, Key::Right, Key::Right, Key::Enter, Key::Char('q')]);
        assert_eq!(a.mode, Mode::Normal, "the quit key closes the page");
        assert_eq!(a.status_text(), Some(format!("Settings saved to {}", path.display()).as_str()));
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "[keys]\nredo = U\n\n[options]\nmouse = off\n");
        assert_eq!(settings_mod::parse(&text).unwrap(), a.settings());
        // An existing file keeps its comments and other lines.
        std::fs::write(&path, "# mine\n[theme]\n# warm\nbase = light\n\n[options]\nmouse = off\n").unwrap();
        let mut a = app().with_settings(settings_mod::load(&path).unwrap().0).with_settings_file(Some(path.clone()));
        keys(&mut a, &[Key::F(2), Key::Left, Key::Enter, Key::Esc]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# mine\n[theme]\n# warm\nbase = light\n\n[options]\nmouse = on\n"
        );
        // A file that no longer reads is left alone; the settings still apply.
        std::fs::write(&path, "[keys]\nundoo = u\n").unwrap();
        keys(&mut a, &[Key::F(2), Key::Enter, Key::Esc]);
        assert!(!a.mouse);
        assert!(
            a.status_text().unwrap().starts_with("Settings not saved (they apply until TINVO quits)"),
            "{:?}",
            a.status_text()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[keys]\nundoo = u\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_settings_page_s_own_keys_come_before_bindings() {
        let mut a = app();
        a.keys.bind(Action::Up, vec![Key::Enter]);
        a.keys.bind(Action::Enter, vec![Key::F(11)]);
        a.keys.check().unwrap();
        keys(&mut a, &[Key::F(2)]);
        to_action(&mut a, Action::Undo);
        let row = a.settings_page.cursor[0];
        keys(&mut a, &[Key::Enter]);
        assert!(a.settings_page.capture, "Enter still adds a key");
        assert_eq!(a.settings_page.cursor[0], row);
        keys(&mut a, &[Key::Esc, Key::F(11)]);
        assert!(a.settings_page.capture, "and so does a key bound to enter");
        // A key the settings file cannot name is refused.
        keys(&mut a, &[Key::Ctrl('m')]);
        assert_eq!(a.keys.keys(Action::Undo), Action::Undo.defaults());
        assert!(
            a.status_text().unwrap().ends_with("Ctrl+M cannot be written in the settings file"),
            "{:?}",
            a.status_text()
        );
    }

    #[test]
    fn closing_the_settings_page_keeps_what_another_session_saved() {
        let dir = std::env::temp_dir().join(format!("tinvo-settings-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("tinvo.conf");
        let mut first = app().with_settings_file(Some(path.clone()));
        let mut second = app().with_settings_file(Some(path.clone()));
        keys(&mut first, &[Key::F(2), Key::Left, Key::Enter, Key::Esc]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[options]\nmouse = off\n");
        keys(&mut second, &[Key::F(2)]);
        to_action(&mut second, Action::Redo);
        keys(&mut second, &[Key::Delete, Key::Esc]);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[options]\nmouse = off\n\n[keys]\nredo = U\n");
        assert!(
            second.status_text().unwrap().ends_with("with what another session saved there"),
            "{:?}",
            second.status_text()
        );
        assert_eq!((second.mouse, second.take_mouse_request()), (false, Some(false)), "the second session takes it up");
        // A change the other session saved that clashes with this one's is
        // not written over.
        let other = "[options]\nmouse = off\n\n[keys]\nredo = U f11\n";
        std::fs::write(&path, other).unwrap();
        keys(&mut first, &[Key::F(2)]);
        first.settings_page.tab = SettingsTab::Keys;
        to_action(&mut first, Action::Undo);
        keys(&mut first, &[Key::Enter, Key::F(11), Key::Esc]);
        let status = first.status_text().unwrap();
        assert!(status.starts_with("Settings not saved"), "{status}");
        assert!(
            status.contains("another session changed the settings file, and with it f11 is bound to both"),
            "{status}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), other);
        // The MIDI clock another session turned on plays here too.
        std::fs::write(&path, "[options]\nmidi_clock = on\n").unwrap();
        let mut third = app().with_settings_file(Some(path.clone()));
        assert!(!third.midi_out.clock);
        keys(&mut third, &[Key::F(2), Key::Left, Key::Enter, Key::Esc]);
        assert!(third.midi_out.clock, "{:?}", third.status_text());
        // While another session saves, this one waits, then gives up (here
        // with the Colours tab's base theme changed).
        let held = Lock::acquire(&path).unwrap();
        keys(&mut third, &[Key::F(2), Key::Left, Key::Enter, Key::Esc]);
        assert!(third.status_text().unwrap().contains("another session is saving"), "{:?}", third.status_text());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[options]\nmidi_clock = on\nmouse = off\n");
        drop(held);
        // Nor does it save past a lock it cannot take.
        let lock_path = lock::path_for(&path).unwrap();
        std::fs::write(&lock_path, "not a lock\n").unwrap();
        keys(&mut third, &[Key::F(2), Key::Esc]);
        let status = third.status_text().unwrap();
        assert!(status.contains("is not a TINVO lock file; move it away; the settings were not saved"), "{status}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[options]\nmidi_clock = on\nmouse = off\n");
        std::fs::remove_file(&lock_path).unwrap();
        keys(&mut third, &[Key::F(2), Key::Esc]);
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[options]\nmidi_clock = on\nmouse = off\n\n[theme]\nbase = light\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn descriptions_are_shown_whole_on_a_narrow_screen() {
        let mut a = app();
        let mut s = Screen::new(80, 24);
        let all_text = |s: &Screen| (0..24).map(|y| s.row_text(y).trim().to_string()).collect::<Vec<_>>().join(" ");
        // The key list wraps them.
        keys(&mut a, &[Key::Char('?')]);
        a.draw(&mut s);
        let line = a.help_lines().iter().position(|l| l.text.starts_with("delete_group ")).unwrap();
        a.mode = Mode::Help(line);
        a.draw(&mut s);
        assert!(all_text(&s).contains("its tracks go to the master, its lanes go"), "{}", all_text(&s));
        assert!((0..24).all(|y| screen::text_width(s.row_text(y).trim_end()) <= 80));
        // Whole on a narrow screen too, continued lines and all.
        let mut s = Screen::new(64, 24);
        a.draw(&mut s);
        let line = a.help_lines().iter().position(|l| l.text.starts_with("record_notes ")).unwrap();
        a.mode = Mode::Help(line);
        a.draw(&mut s);
        let help = Action::RecordNotes.help();
        assert!(all_text(&s).contains(help), "{}", all_text(&s));
        // The settings page shows the selected one below its list.
        a.mode = Mode::Normal;
        keys(&mut a, &[Key::F(2)]);
        a.settings_page.tab = SettingsTab::Options;
        a.settings_page.cursor[SettingsTab::Options as usize] = 1;
        a.draw(&mut s);
        assert!(all_text(&s).contains("keeping what that pass played"), "{}", all_text(&s));
    }

    #[test]
    fn the_settings_page_draws_and_clicks() {
        let mut a = app();
        a.set_status("a message from the grid");
        a.keys.bind(Action::Undo, vec![Key::Char('z')]);
        keys(&mut a, &[Key::F(2)]);
        let f = frame(&a);
        assert!(f.row_text(1).contains(" Keys   Colours   Options "), "{}", f.row_text(1));
        assert!(f.row_text(4).contains("Anywhere"), "{}", f.row_text(4));
        assert!(f.row_text(5).starts_with("  ") && f.row_text(5).contains("play"), "{}", f.row_text(5));
        let text: Vec<String> = (4..27).map(|y| f.row_text(y)).collect();
        assert!(text.iter().any(|l| l.contains("* undo               z")), "{text:#?}");
        assert!(!(0..30).any(|y| f.row_text(y).contains("a message from the grid")), "the grid's message stays behind");
        click(&mut a, Target::SettingsTab(1));
        assert_eq!(a.settings_page.tab, SettingsTab::Colours);
        let f = frame(&a);
        assert!(f.row_text(4).contains("base theme         default"), "{}", f.row_text(4));
        assert!(f.row_text(5).contains(" Sample "), "{}", f.row_text(5));
        click(&mut a, Target::Item(3));
        assert_eq!(a.settings_page.cursor[1], 3);
        let at = spot(&a, Target::Item(3));
        mouse(&mut a, MouseKind::ScrollDown, at);
        assert_eq!(a.settings_page.cursor[1], 4);
        // The key list scrolls to keep the cursor in view.
        click(&mut a, Target::SettingsTab(0));
        a.settings_page.cursor[0] = Action::ALL.len() - 1;
        let f = frame(&a);
        let last = actions_by_context()[Action::ALL.len() - 1];
        assert!((4..27).any(|y| f.row_text(y).contains(last.id())), "the last action is in view");
    }

    fn filled(a: &App, track: usize) -> Vec<usize> {
        (0..a.pattern_len()).filter(|&i| a.project.tracks[track].steps[a.pattern][i].is_some()).collect()
    }

    #[test]
    fn clicks_select_and_toggle_steps() {
        let mut a = app();
        let (x, y) = spot(&a, Target::Step(1, 2));
        // The spot is that step's cell, on that track's row.
        assert!(frame(&a).row_text(y).contains(&a.project.tracks[1].name));
        assert_eq!((x - LEFT) / CELL, 2);
        let before = a.project.tracks[1].steps[0][2];
        click(&mut a, Target::Step(1, 2));
        assert_eq!((a.track, a.step, a.focus), (1, 2, Focus::Grid));
        assert_eq!(a.project.tracks[1].steps[0][2].is_some(), before.is_none());
        a.undo();
        assert_eq!(a.project.tracks[1].steps[0][2], before);
        // The right button only moves the cursor.
        a.focus = Focus::Params;
        let steps = a.project.tracks[2].steps[0];
        let at = spot(&a, Target::Step(2, 5));
        mouse(&mut a, MouseKind::Press(Button::Right), at);
        assert_eq!((a.track, a.step, a.focus), (2, 5, Focus::Grid));
        assert_eq!(a.project.tracks[2].steps[0], steps);
        // So does a click on the track's name.
        click(&mut a, Target::Track(0));
        assert_eq!((a.track, a.step), (0, 5));
    }

    #[test]
    fn dragging_paints_and_erases_as_one_undo_step() {
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Kick)).unwrap();
        let mut a = App::new(p, None, None, 48_000, "test".into());
        let (x, y) = spot(&a, Target::Step(0, 1));
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        // The pointer skips cells and wanders off the row.
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 3 * CELL, y + 1));
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 5 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x + 5 * CELL, y));
        assert_eq!(filled(&a, 0), [1, 2, 3, 4, 5, 6]);
        assert_eq!(a.step, 6);
        a.undo();
        assert_eq!(filled(&a, 0), []);
        a.redo();
        assert_eq!(filled(&a, 0), [1, 2, 3, 4, 5, 6]);
        // Starting on a filled step clears, here leftwards.
        let (x6, _) = spot(&a, Target::Step(0, 6));
        mouse(&mut a, MouseKind::Press(Button::Left), (x6, y));
        mouse(&mut a, MouseKind::Drag(Button::Left), (x6 - 3 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x6 - 3 * CELL, y));
        assert_eq!(filled(&a, 0), [1, 2]);
        a.undo();
        assert_eq!(filled(&a, 0), [1, 2, 3, 4, 5, 6]);
        // A drag after the button is let go paints nothing.
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 10 * CELL, y));
        assert_eq!(filled(&a, 0), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn mute_solo_and_play_are_clickable() {
        let mut a = app();
        let s = frame(&a);
        let (mx, my) = spot(&a, Target::Mute(2));
        let (sx, sy) = spot(&a, Target::Solo(3));
        assert_eq!((s.char_at(mx, my), s.char_at(sx, sy)), ('m', 's'));
        click(&mut a, Target::Mute(2));
        click(&mut a, Target::Solo(3));
        assert!(a.project.tracks[2].mute && a.project.tracks[3].solo);
        // On, the letters are capitals, not only another colour.
        let s = frame(&a);
        assert_eq!((s.char_at(mx, my), s.char_at(sx, sy)), ('M', 'S'));
        assert_eq!(a.track, 3);
        click(&mut a, Target::Play);
        assert!(a.status_text().unwrap().starts_with("No audio output. Use 'e'"));
    }

    #[test]
    fn the_wheel_changes_the_value_under_the_pointer() {
        let mut a = app();
        let wheel = |a: &mut App, t: Target, up: bool| {
            let at = spot(a, t);
            mouse(a, if up { MouseKind::ScrollUp } else { MouseKind::ScrollDown }, at);
        };
        let (tempo, len) = (a.project.tempo, a.pattern_len());
        let (x, y) = spot(&a, Target::Tempo);
        let s = frame(&a);
        let around: String = (x - 4..x + 4).map(|c| s.char_at(c, y)).collect();
        assert!(around.contains(&format!("{tempo:.0} BPM")), "{around}");
        wheel(&mut a, Target::Tempo, true);
        wheel(&mut a, Target::Length, false);
        wheel(&mut a, Target::Pattern, true);
        assert_eq!((a.project.tempo, a.project.pattern_lens[0], a.pattern), (tempo + 1.0, len as u8 - 1, 1));
        wheel(&mut a, Target::Pattern, false);
        // Over the tracks, the wheel moves the selection.
        wheel(&mut a, Target::Step(0, 3), false);
        assert_eq!(a.track, 1);
        wheel(&mut a, Target::Step(1, 3), true);
        assert_eq!(a.track, 0);
        // Over a parameter, it selects and nudges it; the right button
        // puts it back.
        let i = a.page_params()[2];
        let v = a.param_value(i);
        wheel(&mut a, Target::Param(i), true);
        assert_eq!((a.param, a.focus), (i, Focus::Params));
        assert!(a.param_value(i) > v);
        let at = spot(&a, Target::Param(i));
        mouse(&mut a, MouseKind::Press(Button::Right), at);
        assert_eq!(a.param_value(i), a.param_spec(i).default);
        // A click on the panel outside a parameter focuses it.
        a.focus = Focus::Grid;
        let (_, py) = spot(&a, Target::Param(i));
        mouse(&mut a, MouseKind::Press(Button::Left), (109, py));
        assert_eq!(a.focus, Focus::Params);
    }

    #[test]
    fn the_piano_roll_takes_notes_and_lengths_from_the_mouse() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Char('v')]);
        assert!(a.roll_active());
        let i = (0..12).find(|&i| a.project.tracks[a.track].steps[0][i].is_none()).unwrap();
        let p = a.roll_note;
        let (x, y) = spot(&a, Target::Note(i, p));
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 3 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x + 3 * CELL, y));
        let step = |a: &App| a.project.tracks[a.track].steps[0][i];
        assert!(step(&a).is_some_and(|s| s.has_note(p) && s.length == 4));
        // Adding and stretching the note is one undo step.
        a.undo();
        assert_eq!(step(&a), None);
        a.redo();
        // Pressing on the note and dragging only changes its length.
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + CELL, y));
        mouse(&mut a, MouseKind::Release, (x + CELL, y));
        assert!(step(&a).is_some_and(|s| s.has_note(p) && s.length == 2));
        // Pressing on it and letting go removes it.
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        mouse(&mut a, MouseKind::Release, (x, y));
        assert_eq!(step(&a), None);
        // A click on another pitch moves the cursor but not the view.
        let other = Target::Pitch(p + 3);
        let before = spot(&a, other);
        click(&mut a, other);
        assert_eq!(a.roll_note, p + 3);
        assert_eq!(spot(&a, other), before);
        // The wheel scrolls the view and the cursor together.
        mouse(&mut a, MouseKind::ScrollUp, before);
        assert_eq!(a.roll_note, p + 4);
        assert_eq!(spot(&a, Target::Pitch(p + 4)), before);
    }

    #[test]
    fn a_key_during_a_drag_ends_it() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Char('v')]);
        let i = (0..12).find(|&i| a.project.tracks[a.track].steps[0][i].is_none()).unwrap();
        let p = a.roll_note;
        click(&mut a, Target::Note(i, p));
        let (x, y) = spot(&a, Target::Note(i, p));
        // Pressed on the note, then another pattern, then let go: no note
        // goes or comes in either pattern.
        let before = (a.project.tracks[a.track].steps[0], a.project.tracks[a.track].steps[1]);
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        keys(&mut a, &[Key::Char('n')]);
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 2 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x + 2 * CELL, y));
        assert_eq!((a.project.tracks[a.track].steps[0], a.project.tracks[a.track].steps[1]), before);
        // The same for painting in the grid.
        keys(&mut a, &[Key::Char('N'), Key::Char('v')]);
        let mut p = Project::new();
        p.apply(Edit::AddTrack(InstrumentKind::Kick)).unwrap();
        let mut a = App::new(p, None, None, 48_000, "test".into());
        let (x, y) = spot(&a, Target::Step(0, 1));
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        keys(&mut a, &[Key::Char('n')]);
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 3 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x + 3 * CELL, y));
        assert_eq!((filled(&a, 0), a.pattern), (vec![], 1));
        keys(&mut a, &[Key::Char('N')]);
        assert_eq!(filled(&a, 0), [1]);
    }

    #[test]
    fn a_note_that_could_not_be_added_is_not_stretched() {
        let mut a = app();
        a.track = a.project.tracks.iter().position(|t| t.kind == InstrumentKind::Synth).unwrap();
        keys(&mut a, &[Key::Char('v')]);
        let i = (0..12).find(|&i| a.project.tracks[a.track].steps[0][i].is_none()).unwrap();
        let p = a.roll_note;
        for k in 0..4 {
            click(&mut a, Target::Note(i, p - k));
        }
        let chord = a.project.tracks[a.track].steps[0][i].unwrap();
        assert_eq!(chord.note_count(), 4);
        // A fifth note is refused, and dragging from it changes nothing.
        let (x, y) = spot(&a, Target::Note(i, p + 1));
        mouse(&mut a, MouseKind::Press(Button::Left), (x, y));
        assert!(a.status_text().unwrap().contains("at most"));
        mouse(&mut a, MouseKind::Drag(Button::Left), (x + 2 * CELL, y));
        mouse(&mut a, MouseKind::Release, (x + 2 * CELL, y));
        assert_eq!(a.project.tracks[a.track].steps[0][i], Some(chord));
    }

    #[test]
    fn a_click_on_an_entry_the_page_no_longer_has_is_ignored() {
        let mut a = app();
        let device = |id: &str| Device { id: id.into(), name: id.into(), is_default: false };
        a.open_device_picker(vec![device("a"), device("b")], vec![device("mic")]);
        let (tab, item) = (spot(&a, Target::Tab(true)), spot(&a, Target::Item(2)));
        // The page switch and the click come in one batch, before a frame.
        mouse(&mut a, MouseKind::Press(Button::Left), tab);
        mouse(&mut a, MouseKind::Press(Button::Left), item);
        assert!(matches!(&a.mode, Mode::Devices(p) if p.input_page && p.input_cursor == 0));
        assert_eq!(a.input_device, None);
    }

    #[test]
    fn the_clip_view_places_edits_and_undoes_clips() {
        let dir = std::env::temp_dir().join(format!("tinvo-clipview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Two seconds at 48 kHz, at half of full scale.
        let path = dir.join("take.wav");
        wav::write_file(&path, &[0.5; 96_000], 1, 48_000, SampleFormat::Float32).unwrap();
        let (tx, mut rx) = spsc::channel(256);
        let link = EngineLink::new(tx, Arc::new(Shared::new()));
        let mut p = Project::new();
        p.song = vec![0, 0];
        let mut a = App::new(p, None, Some(link), 48_000, "test".into());
        let sent = |rx: &mut spsc::Consumer<Command>| {
            let mut v = Vec::new();
            while let Some(cmd) = rx.pop() {
                match cmd {
                    Command::SetClips { track, clips } => v.push((track, clips.map(|l| l.clips().len()))),
                    Command::PlaySong { entry } => v.push((u8::MAX, Some(usize::from(entry)))),
                    _ => {}
                }
            }
            v
        };
        keys(&mut a, &[Key::Char('\'')]);
        assert!(a.clip_view && !a.song_view);
        assert!(screen_text(&a).contains("No audio tracks. a, then 0, adds one."), "{}", screen_text(&a));
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Clips go on audio tracks (a, then 0"));
        keys(&mut a, &[Key::Char('a'), Key::Char('1'), Key::Char('a'), Key::Char('0')]);
        let t = 1;
        assert_eq!((a.track, a.project.tracks[t].kind), (t, InstrumentKind::Audio));
        // A beat in, in columns of a 16th.
        keys(&mut a, &[Key::Right, Key::Right, Key::Right, Key::Right, Key::Enter]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::PlaceClip, String::new()));
        a.mode = Mode::Prompt(PromptKind::PlaceClip, dir.join("nope.wav").display().to_string());
        keys(&mut a, &[Key::Enter]);
        assert!(a.status_text().unwrap().starts_with("Cannot place the clip"), "{:?}", a.status_text());
        assert!(a.undo.iter().all(|c| c.what != "place clip"));
        while rx.pop().is_some() {}
        a.mode = Mode::Prompt(PromptKind::PlaceClip, path.display().to_string());
        keys(&mut a, &[Key::Enter]);
        let status = a.status_text().unwrap();
        assert!(status.starts_with("Placed take.wav · 2.00 s from its start"), "{status}");
        assert!(status.ends_with("48000 Hz mono · entry 1, pulse 24"), "{status}");
        let at = |a: &App| a.project.tracks[t].clips.iter().map(|c| (c.at(), c.start, c.len)).collect::<Vec<_>>();
        assert_eq!(at(&a), [((0, 24), 0, 96_000)]);
        assert!(Path::new(&a.project.tracks[t].clips[0].path).is_absolute());
        assert_eq!(sent(&mut rx), [(1, Some(1))]);

        // Drawn from the cursor's column for two seconds, a 16th to a
        // column, under the song's patterns and beats.
        let f = frame(&a);
        let x = |col: u16| SONG_LEFT + col;
        assert!(f.row_text(1).contains("take.wav · 2.00 s from its start · +0.0 dB"), "{}", f.row_text(1));
        assert_eq!([0, 4, 16].map(|c| f.char_at(x(c), 2)), ['A', '·', 'A']);
        let row: String = (3..21).map(|c| f.char_at(x(c), 3)).collect();
        assert_eq!(row, " ▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇ ");
        assert_eq!(f.style_at(x(4), 3), a.style(Role::Cursor));
        assert_eq!(f.style_at(x(5), 3), a.style(Role::ClipSelected));

        // Moved: quick repeats are one undo step, and the cursor follows.
        keys(&mut a, &[Key::Char('.'), Key::Char('.')]);
        assert_eq!((at(&a), a.clip_cursor), (vec![((0, 36), 0, 96_000)], (0, 36)));
        assert_eq!(sent(&mut rx), [(1, Some(1)), (1, Some(1))]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(at(&a), [((0, 24), 0, 96_000)]);
        assert_eq!(a.status_text(), Some("Undid move clip"));
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(at(&a), [((0, 36), 0, 96_000)]);
        // Trimmed at the start, keeping what plays in place, and at the end.
        keys(&mut a, &[Key::Char(']')]);
        assert_eq!((at(&a), a.clip_cursor), (vec![((0, 42), 6000, 90_000)], (0, 42)));
        keys(&mut a, &[Key::Char('{')]);
        assert_eq!(at(&a), [((0, 42), 6000, 84_000)]);
        // Faded and turned down.
        keys(&mut a, &[Key::Char(')'), Key::Char('>'), Key::Char('>')]);
        let c = a.project.tracks[t].clips[0].clone();
        assert_eq!((c.fade_in, c.fade_out), (240, 480));
        let steps = a.undo.len();
        keys(&mut a, &[Key::Char('-'), Key::Char('-'), Key::Char('-')]);
        assert_eq!((a.project.tracks[t].clips[0].gain_db, a.undo.len()), (-3.0, steps + 1));
        assert!(a.status_text().unwrap().contains("-3.0 dB · fades 5 ms / 10 ms"), "{:?}", a.status_text());

        // A second clip cuts the first off; one cannot move onto another.
        a.clip_cursor = (0, 48);
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::PlaceClip, a.project.tracks[t].clips[0].path.clone()));
        keys(&mut a, &[Key::Enter]);
        assert_eq!(at(&a), [((0, 42), 6000, 84_000), ((0, 48), 0, 96_000)]);
        keys(&mut a, &[Key::Char(',')]);
        assert_eq!(a.status_text(), Some("Another clip starts there"));
        let f = frame(&a);
        let start = a.style(Role::ClipStart);
        let cursor = a.style(Role::Cursor);
        assert_eq!([7, 8].map(|c| (f.char_at(x(c), 3), f.style_at(x(c), 3))), [('▇', start), ('▇', cursor)]);
        // Where no clip sounds, nothing to change.
        a.clip_cursor = (0, 0);
        keys(&mut a, &[Key::Char('.')]);
        assert_eq!(a.status_text(), Some("No clip under the cursor (Enter places one)"));
        // To the next clip's start and the one after, and removed.
        keys(&mut a, &[Key::PageDown, Key::PageDown]);
        assert_eq!(a.clip_cursor, (0, 48));
        keys(&mut a, &[Key::PageUp, Key::Delete]);
        assert_eq!(at(&a), [((0, 48), 0, 96_000)]);
        assert!(a.status_text().unwrap().starts_with("Removed take.wav"));
        // Undone from elsewhere, the history goes back to the track.
        a.track = 0;
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!((a.track, at(&a).len()), (t, 2));

        // A clip past its entry's end plays nowhere, and the title says so.
        a.edit(Edit::SetPatternLength { pattern: 0, len: 8 });
        let title = frame(&a).row_text(1);
        assert!(title.contains("· Audio (1 unplayed, past their entry's end): take.wav"), "{title}");
        a.undo();
        // The mouse moves the cursor; the song plays from its entry.
        click(&mut a, Target::ClipCell(t, 20));
        assert_eq!(a.clip_cursor, (1, 24));
        while rx.pop().is_some() {}
        keys(&mut a, &[Key::Char(' ')]);
        assert_eq!(sent(&mut rx), [(u8::MAX, Some(1))]);
        keys(&mut a, &[Key::Char(' ')]);
        // Columns of a beat, the cursor on the one it was in.
        keys(&mut a, &[Key::Char('/'), Key::Char('/')]);
        assert_eq!(a.status_text(), Some("Clip view: columns of 1/4"));
        assert_eq!(a.clip_cursor(&a.clip_timeline()), (1, 24));
        // The grid shows an audio track's clips are in the clip view.
        keys(&mut a, &[Key::Char('\'')]);
        assert!(!a.clip_view);
        assert!(screen_text(&a).contains("2 clips · ' opens the clip view"), "{}", screen_text(&a));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// An app recording onto an audio track from a fed input at 44.1 kHz
    /// while an engine on this thread plays at 48 kHz: the output's
    /// callbacks every 10 ms (some noted late), the input's 3 ms after them,
    /// and the round trip 7.5 ms. `during` runs at callback 100. Returns
    /// the app and where the song started as heard (output frame).
    fn room_take(name: &str, during: impl FnOnce(&mut App)) -> (App, u64) {
        room_take_with(name, |_| {}, 100, during)
    }

    /// [`room_take`] with the project as `setup` leaves it, the app as
    /// `ready` does before the take begins.
    fn room_take_with(
        name: &str,
        ready: impl FnOnce(&mut App),
        when: u64,
        during: impl FnOnce(&mut App),
    ) -> (App, u64) {
        room_take_drifting(name, ready, when, during, 44_100.0)
    }

    /// [`room_take_with`], the input's clock in truth running at `rate`.
    fn room_take_drifting(
        name: &str,
        ready: impl FnOnce(&mut App),
        when: u64,
        during: impl FnOnce(&mut App),
        rate: f64,
    ) -> (App, u64) {
        room_take_limited(name, ready, when, during, rate, sample_mod::MAX_FRAMES as u64)
    }

    /// [`room_take_drifting`], the recorder full once it holds `limit`
    /// frames.
    fn room_take_limited(
        name: &str,
        ready: impl FnOnce(&mut App),
        when: u64,
        during: impl FnOnce(&mut App),
        rate: f64,
        limit: u64,
    ) -> (App, u64) {
        let mut p = Project::new();
        p.song = vec![0, 0];
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        // A clip the take plays over, its file missing.
        p.tracks[0].clips = vec![ClipData::new("gone.wav".into(), 1, 12, 1000)].into();
        let shared = Arc::new(Shared::new());
        let (tx, rx) = spsc::channel(COMMAND_QUEUE);
        let (mut clock_tx, clock_rx) = spsc::channel(CLOCK_QUEUE);
        let mut e = Engine::with_edits(48_000.0, &p.to_edits(), shared.clone(), Some(rx));
        let link = EngineLink::new(tx, shared.clone()).with_clock(clock_rx);
        let mut a = App::new(p, None, Some(link), 48_000, "t".into());
        a.recording.round_trip_us = 7_500;
        a.track = 0;
        ready(&mut a);
        let dir = crate::fsutil::test_dir::test_dir(&format!("room-{name}"));
        let (r, mut frames_tx, mut times_tx) = Recorder::fed(&dir.join("take.wav"), 44_100, 1);
        a.begin_song_take(r.limited(limit));
        let t0 = Instant::now();
        let at = |s: f64| t0 + Duration::from_secs_f64(s);
        let (mut delivered, mut during) = (0u64, Some(during));
        for k in 0..600u64 {
            let late = if k % 7 == 3 { 0.0009 } else { 0.0 };
            clock_tx.push((at(k as f64 * 0.01 + late), e.now())).unwrap();
            let mut out = vec![0.0; 2 * 480];
            e.process(&mut out);
            // The input's buffers that have ended by the end of this one.
            while 0.003 + (delivered + 441) as f64 / rate <= (k + 1) as f64 * 0.01 {
                for i in delivered..delivered + 441 {
                    frames_tx.push([i as f32 / 1e6, 0.0]).unwrap();
                }
                delivered += 441;
                let late = if delivered % 5 == 0 { 0.0011 } else { 0.0 };
                times_tx.push((at(0.003 + delivered as f64 / rate + late), delivered)).unwrap();
            }
            if k == 0 {
                a.tick();
                let sent = a.take.as_ref().and_then(|t| t.song.as_ref()).is_some_and(|s| s.sent);
                assert!(!sent, "the song waits for the input");
            }
            if k == when {
                if let Some(f) = during.take() {
                    f(&mut a);
                }
            }
            a.tick();
            if a.take.is_none() {
                break;
            }
        }
        let start = unpack_take(shared.take_start.load(Ordering::Acquire)).and_then(|r| r.1).unwrap_or(0);
        (a, start)
    }

    #[test]
    fn a_take_onto_an_audio_track_is_placed_where_the_song_started_as_heard() {
        let (mut a, start) = room_take("placed", |_| {});
        assert!(a.take.is_none(), "{:?}", a.status_text());
        // Output frame `start` left at start / 48 kHz s, came back 7.5 ms
        // later, 3 ms after the input's frame 0.
        let heard = |out: u64| (out as f64 / 48_000.0 + 0.0075 - 0.003) * 44_100.0;
        // In place of the clip it played over.
        let clips = a.project.tracks[0].clips.to_vec();
        assert_eq!(clips.len(), 1, "{:?}", a.status_text());
        assert!(a.status_text().is_some_and(|s| s.contains(", entry 1, in place of 1 clip(s) ·")));
        let c = &clips[0];
        assert_eq!((c.entry, c.pulse, c.start), (0, 0, heard(start).round() as u64));
        // Both entries, 4 s, as the input heard them.
        assert_eq!(c.len, heard(start + 192_000).round() as u64 - c.start);
        let status = a.status_text().unwrap_or_default();
        assert!(
            status.starts_with("Recorded take 1: take.wav · 4.00 s from ") && status.ends_with("· 7.5 ms round trip"),
            "{status}"
        );
        // The input was listened to until the song's end came back.
        assert!(a.clip_bank[&c.path].frames() as u64 >= c.start + c.len);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tracks[0].clips.len(), 1, "one undo step");
        assert_eq!(a.project.tracks[0].clips[0].path, "gone.wav");
    }

    #[test]
    fn a_take_that_fills_the_recorder_is_placed_as_far_as_it_went() {
        // Full after 1.5 s of the song's 4.
        let (a, start) = room_take_limited("full", |_| {}, 10_000, |_| {}, 44_100.0, 70_000);
        assert!(a.take.is_none(), "{:?}", a.status_text());
        let heard = |out: u64| (out as f64 / 48_000.0 + 0.0075 - 0.003) * 44_100.0;
        // The clip at 2.25 s is past where it stopped, and stays.
        let clips = a.project.tracks[0].clips.to_vec();
        let at: Vec<_> = clips.iter().map(|c| (c.at(), c.path.ends_with("take.wav"))).collect();
        assert_eq!(at, [((0, 0), true), ((1, 12), false)], "{:?}", a.status_text());
        let c = &clips[0];
        assert_eq!(c.start, heard(start).round() as u64);
        assert_eq!(c.start + c.len, 70_000);
        let status = a.status_text().unwrap_or_default();
        assert!(status.starts_with("Recorded take 1: take.wav · "), "{status}");
        assert!(status.contains("the take stopped at the longest a recording can be"), "{status}");
    }

    #[test]
    fn a_take_punched_into_the_loop_region_replaces_only_what_plays_there() {
        // Three entries of 2 s; the loop region the second: the song plays
        // from the first, and the take is placed on the second.
        let (a, start) = room_take_with(
            "punch",
            |a| {
                a.edit(Edit::InsertSongEntry { index: 2, pattern: 0 });
                a.edit(Edit::SetLoop(Some((1, 1))));
                // A clip from the song's start playing on past the punch.
                let long = Arc::new(crate::clip::ClipAudio::new(vec![vec![0.1; 300_000]], 48_000).unwrap());
                a.clip_bank.insert("long.wav".into(), long);
                a.project.tracks[0].clips = vec![ClipData::new("long.wav".into(), 0, 0, 300_000)].into();
            },
            100,
            |_| {},
        );
        let heard = |out: u64| (out as f64 / 48_000.0 + 0.0075 - 0.003) * 44_100.0;
        let clips = a.project.tracks[0].clips.to_vec();
        let at: Vec<_> =
            clips.iter().map(|c| (c.at(), c.path.rsplit(['/', '\\']).next().unwrap().to_string())).collect();
        assert_eq!(
            at,
            [((0, 0), "long.wav".into()), ((1, 0), "take.wav".into()), ((2, 0), "long.wav".into())],
            "{:?}",
            a.status_text()
        );
        // The take from where entry 2 came back, to where it ended, and on
        // into the crossfade with the clip after it (3 ms at 44.1 kHz).
        let take = &clips[1];
        assert_eq!(take.start, heard(start + 96_000).round() as u64);
        let len = heard(start + 192_000).round() as u64 - take.start;
        assert_eq!(take.len, len + 134);
        // The clip it played over plays on after it, from 4 s into its file,
        // crossfading in.
        assert_eq!((clips[2].start, clips[2].len, clips[2].fade_in), (192_000, 108_000, 144));
        // Kept as placed, for comping.
        assert_eq!(a.project.tracks[0].takes.as_ref(), std::slice::from_ref(take));
        assert_eq!(a.take_of(0, &Timeline::new(&a.project, 1), take), Some(0), "its own take");
        assert!(a.status_text().is_some_and(|s| s.starts_with("Recorded take 1: take.wav")));
        let mut a = a;
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tracks[0].clips.len(), 1);
        assert!(a.project.tracks[0].takes.is_empty(), "the take goes with its undo step");
    }

    #[test]
    fn a_punch_heard_by_a_fast_clock_still_ends_with_what_it_punched_into() {
        let punch = |a: &mut App| {
            a.edit(Edit::InsertSongEntry { index: 2, pattern: 0 });
            a.edit(Edit::SetLoop(Some((1, 1))));
        };
        // 500 ppm fast: 44 frames more than the entry's 2 s hold.
        let (a, _) = room_take_drifting("fast", punch, 10_000, |_| {}, 44_122.05);
        let takes = &a.project.tracks[0].takes;
        assert_eq!(takes.len(), 1, "{:?}", a.status_text());
        assert_eq!(takes[0].len, 88_200);
    }

    /// A punch over the second of three 2 s entries, with a clip from the
    /// song's start playing on past it (`long`) and `inside` within it,
    /// stopped by the user at callback `stop` (none: it runs to the end).
    fn punch_take(name: &str, inside: ClipData, stop: Option<u64>) -> App {
        let (a, _) = room_take_with(
            name,
            |a| {
                a.edit(Edit::InsertSongEntry { index: 2, pattern: 0 });
                a.edit(Edit::SetLoop(Some((1, 1))));
                let long = Arc::new(crate::clip::ClipAudio::new(vec![vec![0.1; 300_000]], 48_000).unwrap());
                a.clip_bank.insert("long.wav".into(), long);
                a.project.tracks[0].clips = vec![ClipData::new("long.wav".into(), 0, 0, 300_000), inside].into();
            },
            stop.unwrap_or(10_000),
            |a| a.toggle_recording(),
        );
        a
    }

    #[test]
    fn a_punch_brings_back_only_what_was_playing_where_it_ends() {
        // A short clip inside the punch had cut the long one off already.
        let short = crate::clip::ClipAudio::new(vec![vec![0.2; 1000]], 48_000).unwrap();
        let a = {
            let mut a = punch_take("cut-off", ClipData::new("short.wav".into(), 1, 12, 1000), None);
            a.clip_bank.insert("short.wav".into(), Arc::new(short));
            a
        };
        let names: Vec<_> = a.project.tracks[0]
            .clips
            .iter()
            .map(|c| (c.at(), c.path.rsplit(['/', '\\']).next().unwrap().to_string()))
            .collect();
        assert_eq!(names, [((0, 0), "long.wav".into()), ((1, 0), "take.wav".into())], "{:?}", a.status_text());
    }

    #[test]
    fn a_clip_from_inside_a_punch_plays_on_after_it() {
        let take = |name: &str, len: usize, stop: Option<u64>| {
            let (a, _) = room_take_with(
                name,
                |a| {
                    a.edit(Edit::InsertSongEntry { index: 2, pattern: 0 });
                    a.edit(Edit::SetLoop(Some((1, 1))));
                    let audio = Arc::new(crate::clip::ClipAudio::new(vec![vec![0.1; len]], 48_000).unwrap());
                    a.clip_bank.insert("in.wav".into(), audio);
                    // From 2.5 s, in a punch over 2 s to 4 s.
                    a.project.tracks[0].clips = vec![ClipData::new("in.wav".into(), 1, 24, len as u64)].into();
                },
                stop.unwrap_or(10_000),
                |a| a.toggle_recording(),
            );
            a
        };
        let placed = |a: &App| {
            let name = |c: &ClipData| c.path.rsplit(['/', '\\']).next().unwrap().to_string();
            a.project.tracks[0].clips.iter().map(|c| (c.at(), name(c), c.start)).collect::<Vec<_>>()
        };
        // To 6.5 s: what played after the punch still does.
        let a = take("inside-on", 192_000, None);
        let on = placed(&a);
        assert_eq!(on.len(), 2, "{:?}", a.status_text());
        assert_eq!((on[0].0, on[1].clone()), ((1, 0), ((2, 0), "in.wav".into(), 72_000)));
        assert_eq!(a.project.tracks[0].clips[1].len, 120_000);
        // To just past the punch: nothing worth a clip of its own.
        let a = take("inside-end", 72_200, None);
        assert_eq!(placed(&a).len(), 1, "{:?}", a.status_text());
        // Stopped at about 3 s, over one that ends inside: it gives way. Over
        // one that plays on past the punch: what did would be lost.
        let a = take("inside-stop", 48_000, Some(300));
        assert_eq!(placed(&a).iter().map(|c| c.0).collect::<Vec<_>>(), [(1, 0)], "{:?}", a.status_text());
        let a = take("inside-kept", 192_000, Some(300));
        assert_eq!(placed(&a), [((1, 24), "in.wav".into(), 0)]);
        let status = a.status_text().unwrap_or_default();
        assert!(status.starts_with("Take not placed: it stopped inside the punch while a clip plays on"), "{status}");
    }

    #[test]
    fn a_punch_stopped_early_is_kept_unplaced() {
        // In the pre-roll: before the punch-in.
        let a = punch_take("pre-roll", ClipData::new("gone.wav".into(), 1, 12, 1000), Some(100));
        let status = a.status_text().unwrap_or_default();
        assert!(status.contains("Take not placed: it stopped before the punch-in"), "{status}");
        // Inside the punch, while the long clip plays on past it (the clip
        // inside starts later).
        let a = punch_take("inside", ClipData::new("gone.wav".into(), 1, 84, 1000), Some(300));
        let status = a.status_text().unwrap_or_default();
        assert!(status.contains("Take not placed: it stopped inside the punch while a clip"), "{status}");
        assert!(a.project.tracks[0].takes.is_empty());
    }

    #[test]
    fn a_new_take_never_takes_a_name_the_project_or_its_history_still_gives() {
        let dir = std::env::temp_dir().join(format!("tinvo-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        let name = |n: u32| dir.join(format!("song-Audio-{n:02}.wav")).display().to_string();
        // Take 1's file is gone, but the project still names it.
        p.tracks[0].takes = vec![ClipData::new(name(1), 0, 0, 10)].into();
        let mut a = App::new(p, Some(dir.join("song.tvo")), None, 48_000, "t".into());
        a.track = 0;
        assert_eq!(a.take_path(), dir.join("song-Audio-02.wav"));
        // A clip on take 2's name, removed: undo would bring it back.
        a.set_clips(0, vec![ClipData::new(name(2), 0, 0, 10)], "place clip", None);
        a.set_clips(0, vec![], "remove clip", None);
        assert_eq!(a.take_path(), dir.join("song-Audio-03.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_from_a_later_entry_over_a_clip_playing_on_is_placed() {
        // No punch: a take from entry 2 while a clip from entry 1 plays on
        // past the song's end.
        let (a, _) = room_take_with(
            "later",
            |a| {
                let long = Arc::new(crate::clip::ClipAudio::new(vec![vec![0.1; 300_000]], 48_000).unwrap());
                a.clip_bank.insert("long.wav".into(), long);
                a.project.tracks[0].clips = vec![ClipData::new("long.wav".into(), 0, 0, 300_000)].into();
                a.clip_view = true;
                a.clip_cursor = (1, 0);
            },
            100,
            |_| {},
        );
        let at: Vec<_> = a.project.tracks[0].clips.iter().map(|c| c.at()).collect();
        assert_eq!(at, [(0, 0), (1, 0)], "{:?}", a.status_text());
    }

    #[test]
    fn a_punch_over_one_carried_on_crossfades_into_it_again() {
        // As an earlier punch leaves it: the clip from before carried on at
        // the next entry's start, fading in. Punched again, the take reaches
        // into it once more.
        let heard = |out: u64| (out as f64 / 48_000.0 + 0.0075 - 0.003) * 44_100.0;
        let (a, start) = room_take_with(
            "again",
            |a| {
                a.edit(Edit::InsertSongEntry { index: 2, pattern: 0 });
                a.edit(Edit::SetLoop(Some((1, 1))));
                let long = Arc::new(crate::clip::ClipAudio::new(vec![vec![0.1; 300_000]], 48_000).unwrap());
                a.clip_bank.insert("long.wav".into(), long);
                let carried =
                    ClipData { start: 192_000, fade_in: 144, ..ClipData::new("long.wav".into(), 2, 0, 108_000) };
                a.project.tracks[0].clips = vec![ClipData::new("long.wav".into(), 0, 0, 300_000), carried].into();
            },
            100,
            |_| {},
        );
        let clips = a.project.tracks[0].clips.to_vec();
        assert_eq!(clips.iter().map(|c| c.at()).collect::<Vec<_>>(), [(0, 0), (1, 0), (2, 0)], "{:?}", a.status_text());
        assert_eq!((clips[2].start, clips[2].fade_in), (192_000, 144), "kept as it was");
        let take = &clips[1];
        assert_eq!(take.len, heard(start + 192_000).round() as u64 - take.start + 134);
    }

    #[test]
    fn names_are_reserved_whatever_their_case() {
        let dir = std::env::temp_dir().join(format!("tinvo-names-case-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        p.tracks[0].takes = vec![ClipData::new(dir.join("SONG-Audio-01.wav").display().to_string(), 0, 0, 10)].into();
        let mut a = App::new(p, Some(dir.join("song.tvo")), None, 48_000, "t".into());
        a.track = 0;
        assert_eq!(a.take_path(), dir.join("song-Audio-02.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_punch_whose_loop_region_changes_is_kept_unplaced() {
        let (a, _) = room_take_with(
            "region",
            |a| {
                a.edit(Edit::SetLoop(Some((1, 1))));
            },
            100,
            |a| {
                a.edit(Edit::SetLoop(None));
                a.edit(Edit::SetLoop(Some((1, 1))));
            },
        );
        assert!(a.project.tracks[0].takes.is_empty());
        let status = a.status_text().unwrap_or_default();
        assert!(status.contains("Take not placed: the song changed in time while it played"), "{status}");
    }

    /// An app on a song of two 2 s entries with an audio track, takes `a`
    /// and `b` of 4 s at 48 kHz written to `dir` (b's 100 frames later in
    /// its file), and a clip of the whole of take a, in the clip view.
    fn comp_app(dir: &Path) -> App {
        std::fs::create_dir_all(dir).unwrap();
        let mut p = Project::new();
        p.song = vec![0, 0];
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        let mut takes = Vec::new();
        for (name, start) in [("a.wav", 0), ("b.wav", 100)] {
            let path = dir.join(name);
            let audio: Vec<f32> = (0..200_000).map(|i| (i as f32 * 0.001).sin() * 0.5).collect();
            wav::write_file(&path, &audio, 1, 48_000, SampleFormat::Float32).unwrap();
            takes.push(ClipData { start, ..ClipData::new(path.display().to_string(), 0, 0, 192_000) });
        }
        p.tracks[0].clips = vec![takes[0].clone()].into();
        p.tracks[0].takes = takes.into();
        let mut a = App::new(p, None, None, 48_000, "t".into());
        let (bank, _) = a.project.load_clips(&HashMap::new(), &Streamer::manual());
        a.clip_bank = bank;
        a.track = 0;
        keys(&mut a, &[Key::Char('\'')]);
        a
    }

    #[test]
    fn a_clip_split_and_its_parts_taken_from_other_takes_make_a_comp() {
        let dir = std::env::temp_dir().join(format!("tinvo-comp-{}", std::process::id()));
        let mut a = comp_app(&dir);
        let names = |a: &App| {
            a.project.tracks[0]
                .clips
                .iter()
                .map(|c| (c.at(), c.path.rsplit(['/', '\\']).next().unwrap().to_string(), c.start, c.len, c.fade_in))
                .collect::<Vec<_>>()
        };
        assert!(frame(&a).row_text(1).contains("· take 1 of 2"), "{}", frame(&a).row_text(1));
        // Split a beat in (24 pulses, 0.5 s).
        a.clip_cursor = (0, 24);
        keys(&mut a, &[Key::Char('|')]);
        // The first part plays on 3 ms into the second, which fades in as it
        // fades out there.
        assert_eq!(
            names(&a),
            [((0, 0), "a.wav".into(), 0, 24_146, 0), ((0, 24), "a.wav".into(), 24_000, 168_000, 144)]
        );
        // The second part from take b, the same span of the song; and back.
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(names(&a)[1], ((0, 24), "b.wav".into(), 24_100, 168_000, 144));
        assert!(a.status_text().is_some_and(|s| s.starts_with("Take 2 of 2: b.wav")), "{:?}", a.status_text());
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(names(&a)[1].1, "a.wav");
        keys(&mut a, &[Key::Char(':')]);
        assert_eq!(names(&a)[1].1, "b.wav");
        assert_eq!(names(&a)[0].1, "a.wav", "the first part stays");
        // The first part from take b keeps playing on into the second.
        a.clip_cursor = (0, 0);
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(names(&a)[0], ((0, 0), "b.wav".into(), 100, 24_146, 0));
        assert!(frame(&a).row_text(1).contains("· take 2 of 2"), "{}", frame(&a).row_text(1));
        keys(&mut a, &[Key::Char('u')]);
        // Each an undo step.
        keys(&mut a, &[Key::Char('u'), Key::Char('u'), Key::Char('u'), Key::Char('u')]);
        assert_eq!(names(&a), [((0, 0), "a.wav".into(), 0, 192_000, 0)]);
        // Not at the clip's start, nor in a fade.
        a.clip_cursor = (0, 0);
        keys(&mut a, &[Key::Char('|')]);
        assert_eq!(a.status_text(), Some("Split where the clip plays, after its start: move the cursor into it"));
        let mut clips = a.project.tracks[0].clips.to_vec();
        clips[0].fade_in = 48_000;
        a.project.tracks[0].clips = clips.into();
        a.clip_cursor = (0, 24);
        keys(&mut a, &[Key::Char('|')]);
        assert_eq!(a.status_text(), Some("Split outside the clip's fades: shorten them first"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_takes_that_hold_the_whole_span_are_taken() {
        let dir = std::env::temp_dir().join(format!("tinvo-comp-short-{}", std::process::id()));
        let mut a = comp_app(&dir);
        // Take b shorter than the clip: no other take holds it.
        let mut takes = a.project.tracks[0].takes.to_vec();
        takes[1].len = 1000;
        a.project.tracks[0].takes = takes.into();
        keys(&mut a, &[Key::Char(';')]);
        assert_eq!(a.status_text(), Some("No other take holds the whole of this clip"));
        // With no takes at all, it says how to make one.
        a.project.tracks[0].takes = Arc::new([]);
        keys(&mut a, &[Key::Char(';')]);
        assert!(a.status_text().is_some_and(|s| s.starts_with("This track has no takes")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_need_not_go_on_past_the_song_nor_past_a_crossfade() {
        let dir = std::env::temp_dir().join(format!("tinvo-comp-end-{}", std::process::id()));
        let mut a = comp_app(&dir);
        // A clip running on past the 4 s song; the takes end with it.
        let file = a.project.tracks[0].clips[0].path.clone();
        a.project.tracks[0].clips = vec![ClipData::new(file.clone(), 0, 0, 200_000)].into();
        keys(&mut a, &[Key::Char(';')]);
        assert!(a.status_text().is_some_and(|s| s.starts_with("Take 1 of 2")), "{:?}", a.status_text());
        // Cut off half a second in by another, a take is needed for that and
        // the 3 ms fade there, not for the rest of the clip.
        a.project.tracks[0].clips =
            vec![ClipData::new(file.clone(), 0, 0, 200_000), ClipData::new(file, 0, 24, 1000)].into();
        let mut takes = a.project.tracks[0].takes.to_vec();
        takes.truncate(1);
        for (len, taken) in [(24_100, false), (24_146, true)] {
            takes[0].len = len;
            a.project.tracks[0].takes = takes.clone().into();
            a.clip_cursor = (0, 0);
            keys(&mut a, &[Key::Char(';')]);
            assert_eq!(a.status_text().is_some_and(|s| s.starts_with("Take 1 of 1")), taken, "{:?}", a.status_text());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two seconds of a 225 Hz tone (39 cents above A) as the only clip, a
    /// beat into a song at 120 BPM, the clip view open on it.
    fn rework_app(name: &str) -> (App, PathBuf) {
        let dir = std::env::temp_dir().join(format!("tinvo-app-rework-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("vox.wav");
        let audio: Vec<f32> =
            (0..96_000).map(|i| (std::f64::consts::TAU * 225.0 * f64::from(i) / 48_000.0).sin() as f32 * 0.5).collect();
        wav::write_file(&path, &audio, 1, 48_000, SampleFormat::Float32).unwrap();
        let mut p = Project::new();
        p.song = vec![0, 0];
        p.tempo = 120.0;
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        let clip = ClipData {
            fade_in: 4800,
            fade_out: 9600,
            gain_db: -3.0,
            ..ClipData::new(path.display().to_string(), 0, 24, 96_000)
        };
        p.tracks[0].clips = vec![clip].into();
        let mut a = App::new(p, Some(dir.join("song.tvo")), None, 48_000, "t".into());
        let (bank, _) = a.project.load_clips(&HashMap::new(), &Streamer::manual());
        a.clip_bank = bank;
        a.track = 0;
        keys(&mut a, &[Key::Char('\'')]);
        a.clip_cursor = (0, 24);
        (a, dir)
    }

    /// Answers the prompt `key` opens with `text`.
    fn ask(a: &mut App, key: char, text: &str) {
        keys(a, &[Key::Char(key)]);
        let Mode::Prompt(kind, _) = a.mode.clone() else { panic!("no prompt: {:?}", a.status_text()) };
        a.mode = Mode::Prompt(kind, text.into());
        keys(a, &[Key::Enter]);
    }

    fn until_reworked(a: &mut App) {
        let start = Instant::now();
        while a.reworking.is_some() {
            assert!(start.elapsed() < Duration::from_secs(120), "it never ends");
            std::thread::sleep(Duration::from_millis(5));
            a.tick();
        }
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_clip_is_stretched_to_beats_as_one_undo_step() {
        let (mut a, dir) = rework_app("stretch");
        let original = std::fs::read(dir.join("vox.wav")).unwrap();
        let before = a.project.tracks[0].clips.clone();
        keys(&mut a, &[Key::Char('*')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::ClipStretch, "4".into()), "as long as it is");
        assert!(screen_text(&a).contains("Stretch clip to"), "{}", screen_text(&a));
        keys(&mut a, &[Key::Enter]);
        assert_eq!(a.status_text(), Some("Cannot do that: the clip is that long already"));
        ask(&mut a, '*', "6");
        assert_eq!(a.status_text(), Some("Working on the clip (* stops)"));
        assert!(frame(&a).row_text(0).contains("STRETCH "), "{}", frame(&a).row_text(0));
        until_reworked(&mut a);
        let c = a.project.tracks[0].clips[0].clone();
        assert!(c.path.ends_with("vox-stretched-01.wav"), "{}", c.path);
        assert_eq!((c.at(), c.start, c.len), ((0, 24), 0, 144_000));
        assert_eq!(wav::decode(&std::fs::read(&c.path).unwrap()).unwrap().samples.len(), 144_000);
        assert_eq!((c.fade_in, c.fade_out, c.gain_db), (7200, 14_400, -3.0));
        let status = a.status_text().unwrap();
        assert!(status.starts_with("Stretched to 6.00 beats: vox-stretched-01.wav · 3.00 s"), "{status}");
        assert_eq!(a.clip_bank[&c.path].frames(), 144_000);
        assert!(a.dirty);
        // A second time, beside the first; each taken back on its own.
        ask(&mut a, '*', "50%");
        until_reworked(&mut a);
        assert_eq!(a.project.tracks[0].clips[0].len, 72_000);
        assert_eq!(files_in(&dir), ["vox-stretched-01-stretched-01.wav", "vox-stretched-01.wav", "vox.wav"]);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(*a.project.tracks[0].clips, *std::slice::from_ref(&c));
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.project.tracks[0].clips, before);
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(*a.project.tracks[0].clips, [c]);
        assert_eq!(std::fs::read(dir.join("vox.wav")).unwrap(), original);
        // At 60 BPM of its own, a beat for each of its three seconds.
        ask(&mut a, '*', "60bpm");
        until_reworked(&mut a);
        assert_eq!(a.project.tracks[0].clips[0].len, 72_000, "{:?}", a.status_text());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_length_offered_taken_as_it_is_stretches_nothing() {
        let (mut a, dir) = rework_app("offered");
        // 3.9996 beats, offered as 4; 0.1004, as 0.1, 0.4 % less.
        for (len, offered) in [(95_990, "4"), (2410, "0.1")] {
            a.project.tracks[0].clips = vec![ClipData { len, ..a.project.tracks[0].clips[0].clone() }].into();
            keys(&mut a, &[Key::Char('*')]);
            assert_eq!(a.mode, Mode::Prompt(PromptKind::ClipStretch, offered.into()));
            keys(&mut a, &[Key::Enter]);
            assert!(a.reworking.is_none(), "{len}");
            assert_eq!(a.status_text(), Some("Cannot do that: the clip is that long already"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_clip_is_transposed_and_tuned_at_its_length() {
        let (mut a, dir) = rework_app("tune");
        let hz = |a: &App| {
            let c = &a.project.tracks[0].clips[0];
            let bytes = std::fs::read(&c.path).unwrap();
            let x = wav::decode(&bytes).unwrap().samples;
            let p = crate::warp::pitch::follow(&x, 48_000, &crate::warp::Progress::new().whole()).unwrap();
            p.hz[p.hz.len() / 2]
        };
        assert!((hz(&a) - 225.0).abs() < 0.5);
        ask(&mut a, '#', "A minor");
        until_reworked(&mut a);
        assert!((hz(&a) - 220.0).abs() < 0.7, "{}", hz(&a));
        let status = a.status_text().unwrap();
        assert!(status.starts_with("Tuned to A minor 100% 50ms: vox-tuned-01.wav"), "{status}");
        keys(&mut a, &[Key::Char('#')]);
        assert_eq!(a.mode, Mode::Prompt(PromptKind::ClipTune, "A minor 100% 50ms".into()), "offered again");
        keys(&mut a, &[Key::Esc]);
        for (text, want) in [("+12", 440.0), ("-5 voice", 329.63)] {
            ask(&mut a, '+', text);
            until_reworked(&mut a);
            assert!((hz(&a) - want).abs() < 2.0, "{text}: {}", hz(&a));
            assert_eq!(a.project.tracks[0].clips[0].len, 96_000);
        }
        assert!(a.status_text().unwrap().starts_with("Transposed by -5 semitones:"), "{:?}", a.status_text());
        // A clip longer than its file keeps its fades at its own length.
        let mut long = a.project.tracks[0].clips[0].clone();
        (long.len, long.fade_in) = (192_000, 4800);
        a.project.tracks[0].clips = vec![long].into();
        ask(&mut a, '+', "2");
        until_reworked(&mut a);
        let c = &a.project.tracks[0].clips[0];
        assert_eq!((c.len, c.fade_in), (96_000, 4800));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_rework_stops_and_gives_way_to_what_happened_to_its_clip() {
        let (mut a, dir) = rework_app("meanwhile");
        // Stopped with the key that started it.
        ask(&mut a, '*', "400%");
        keys(&mut a, &[Key::Char('*')]);
        assert_eq!(a.mode, Mode::Normal);
        until_reworked(&mut a);
        assert_eq!(a.status_text(), Some("Stopped: the clip was not stretched"));
        // Its clip removed, or its track.
        ask(&mut a, '*', "150%");
        keys(&mut a, &[Key::Delete]);
        until_reworked(&mut a);
        assert_eq!(a.status_text(), Some("The clip was not stretched: it was changed or removed meanwhile"));
        keys(&mut a, &[Key::Char('u')]);
        ask(&mut a, '*', "150%");
        a.edit(Edit::RemoveTrack(0));
        until_reworked(&mut a);
        assert_eq!(a.status_text(), Some("The clip was not stretched: its track is gone"));
        assert_eq!(files_in(&dir), ["vox.wav"], "nothing is left behind");
        keys(&mut a, &[Key::Char('u')]);
        a.track = 0;
        // Moved, turned down and behind a new track: there, as it is now.
        ask(&mut a, '*', "150%");
        keys(&mut a, &[Key::Char('.'), Key::Char('-')]);
        a.edit(Edit::InsertTrack { index: 0, kind: InstrumentKind::Synth });
        until_reworked(&mut a);
        let c = &a.project.tracks[1].clips[0];
        assert_eq!((c.at(), c.len, c.gain_db), ((0, 30), 144_000, -4.0), "{:?}", a.status_text());
        // Two alike: the one it was asked for, wherever it goes.
        let (mut b, dir3) = rework_app("alike");
        let first = b.project.tracks[0].clips[0].clone();
        b.project.tracks[0].clips = vec![first.clone(), ClipData { entry: 1, ..first }].into();
        let stretched = |b: &App| {
            let clips = &b.project.tracks[0].clips;
            clips.iter().map(|c| (c.at(), c.path.ends_with("vox.wav"))).collect::<Vec<_>>()
        };
        b.clip_cursor = (1, 24);
        ask(&mut b, '*', "150%");
        assert!(b.edit(Edit::InsertSongEntry { index: 0, pattern: 0 }));
        until_reworked(&mut b);
        assert_eq!(stretched(&b), [((1, 24), true), ((2, 24), false)], "{:?}", b.status_text());
        keys(&mut b, &[Key::Char('u')]);
        b.clip_cursor = (2, 24);
        ask(&mut b, '*', "150%");
        keys(&mut b, &[Key::Char('.')]);
        until_reworked(&mut b);
        assert_eq!(stretched(&b), [((1, 24), true), ((2, 30), false)], "{:?}", b.status_text());
        keys(&mut b, &[Key::Char('u')]);
        b.clip_cursor = (2, 30);
        ask(&mut b, '*', "150%");
        keys(&mut b, &[Key::Delete]);
        until_reworked(&mut b);
        assert_eq!(stretched(&b), [((1, 24), true)], "the other is not it");
        assert_eq!(b.status_text(), Some("The clip was not stretched: it was changed or removed meanwhile"));
        // Gone with its entry, the one after it comes to its place.
        keys(&mut b, &[Key::Char('u')]);
        b.clip_cursor = (1, 24);
        b.project.tracks[0].clips =
            b.project.tracks[0].clips.iter().map(|c| ClipData { pulse: 24, ..c.clone() }).collect();
        ask(&mut b, '*', "150%");
        assert!(b.edit(Edit::RemoveSongEntry(1)));
        until_reworked(&mut b);
        assert_eq!(stretched(&b), [((1, 24), true)], "{:?}", b.status_text());
        // Done, but stopped before it was placed; or done while asked whether
        // to quit.
        let done = |b: &App| {
            while !b.reworking.as_ref().unwrap().job.is_finished() {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        ask(&mut b, '*', "150%");
        done(&b);
        keys(&mut b, &[Key::Char('*')]);
        b.tick();
        assert_eq!(b.status_text(), Some("Stopped: the clip was not stretched"));
        let files = files_in(&dir3);
        ask(&mut b, '*', "150%");
        done(&b);
        b.mode = Mode::Confirm(Confirm::Quit);
        b.tick();
        b.quit_confirmed = true;
        b.mode = Mode::Normal;
        b.tick();
        drop(b);
        assert_eq!(files_in(&dir3), files);
        let _ = std::fs::remove_dir_all(&dir3);
        // What cannot be done says why, without a prompt or after it.
        a.track = 1;
        a.clip_cursor = (1, 90);
        keys(&mut a, &[Key::Char('#')]);
        assert_eq!(a.status_text(), Some("Cannot do that: there is no clip under the cursor"));
        a.clip_cursor = (0, 30);
        ask(&mut a, '+', "x");
        assert_eq!(a.status_text(), Some("Cannot do that: x is no number of semitones"));
        a.clip_bank.clear();
        keys(&mut a, &[Key::Char('+')]);
        assert_eq!(a.status_text(), Some("Cannot do that: the clip's file is missing"));
        // A session that ends first leaves nothing either.
        let (mut a, dir2) = rework_app("ends");
        ask(&mut a, '*', "400%");
        drop(a);
        assert_eq!(files_in(&dir2), ["vox.wav"]);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn undoing_a_clip_s_move_takes_the_cursor_back_with_it() {
        let dir = std::env::temp_dir().join(format!("tinvo-move-undo-{}", std::process::id()));
        let mut a = comp_app(&dir);
        let file = a.project.tracks[0].clips[0].path.clone();
        a.project.tracks[0].clips = vec![ClipData::new(file, 0, 24, 2400)].into();
        a.clip_cursor = (0, 24);
        keys(&mut a, &[Key::Char('.'), Key::Char('u')]);
        assert_eq!((a.project.tracks[0].clips[0].at(), a.clip_cursor), ((0, 24), (0, 24)));
        keys(&mut a, &[Key::Char('.')]);
        assert_eq!(a.project.tracks[0].clips[0].at(), (0, 30), "{:?}", a.status_text());
        keys(&mut a, &[Key::Char('u'), Key::Char('U')]);
        assert_eq!(a.clip_cursor, (0, 30));
        // A removal undone: back to the clip; done again: to where it was.
        keys(&mut a, &[Key::Delete]);
        a.clip_cursor = (1, 0);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(a.clip_cursor, (0, 30));
        a.clip_cursor = (1, 0);
        keys(&mut a, &[Key::Char('U')]);
        assert_eq!(a.clip_cursor, (0, 30));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_click_selects_the_clip_its_cell_draws() {
        let dir = std::env::temp_dir().join(format!("tinvo-clip-click-{}", std::process::id()));
        let mut a = comp_app(&dir);
        let file = a.project.tracks[0].clips[0].path.clone();
        // The second starts inside the column (6 pulses) the first sounds
        // at the start of.
        a.project.tracks[0].clips =
            vec![ClipData::new(file.clone(), 0, 0, 96_000), ClipData::new(file, 0, 9, 1000)].into();
        a.clip_cursor = (0, 6);
        keys(&mut a, &[Key::PageUp]);
        assert_eq!(a.clip_pick, Some((0, (0, 0))));
        click(&mut a, Target::ClipCell(0, 1));
        keys(&mut a, &[Key::Delete]);
        let left: Vec<_> = a.project.tracks[0].clips.iter().map(ClipData::at).collect();
        assert_eq!(left, [(0, 0)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn space_stops_a_take_the_song_has_not_been_heard_to_start_for() {
        let dir = std::env::temp_dir().join(format!("tinvo-room-space-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for sent in [false, true] {
            let mut a = App::new(Project::new(), None, None, 48_000, "t".into());
            a.project.song = vec![0];
            a.edit(Edit::AddTrack(InstrumentKind::Audio));
            a.track = 0;
            let (tx, mut rx) = spsc::channel(COMMAND_QUEUE);
            a.link = Some(EngineLink::new(tx, Arc::new(Shared::new())));
            let path = dir.join(format!("space-{sent}.wav"));
            let (r, mut frames_tx, mut times_tx) = Recorder::fed(&path, 48_000, 1);
            a.begin_song_take(r);
            frames_tx.push([0.5, 0.0]).unwrap();
            if sent {
                times_tx.push((Instant::now(), 1)).unwrap();
                a.tick();
            }
            while rx.pop().is_some() {}
            keys(&mut a, &[Key::Char(' ')]);
            let cmds: Vec<Command> = std::iter::from_fn(|| rx.pop()).collect();
            assert!(!cmds.iter().any(|c| matches!(c, Command::Play | Command::PlaySong { .. })));
            if sent {
                assert!(cmds.iter().any(|c| matches!(c, Command::StopAudioTake(1))));
            } else {
                assert!(a.take.is_none());
                assert_eq!(a.status_text(), Some("Stopped before the song started: nothing recorded"));
            }
            assert!(!a.playing);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_over_a_song_changed_in_time_is_kept_but_not_placed() {
        let (a, _) = room_take("changed", |a| {
            a.edit(Edit::SetTempo(100.0));
        });
        assert_eq!(a.project.tracks[0].clips.len(), 1);
        let status = a.status_text().unwrap_or_default();
        assert!(status.contains("Take not placed: the song changed in time while it played"), "{status}");
    }

    #[test]
    fn a_take_over_a_tempo_changed_and_changed_back_is_not_placed() {
        // Changed and changed back between two ticks.
        let (a, _) = room_take("undone", |a| {
            a.edit(Edit::SetTempo(60.0));
            keys(a, &[Key::Char('u')]);
        });
        assert_eq!(a.project.tempo, 120.0);
        let status = a.status_text().unwrap_or_default();
        assert!(status.contains("Take not placed: the song changed in time while it played"), "{status}");
    }

    #[test]
    fn a_take_whose_entry_goes_before_the_input_hears_ends_cleanly() {
        let mut a = App::new(Project::new(), None, None, 48_000, "t".into());
        a.project.song = vec![0];
        a.edit(Edit::AddTrack(InstrumentKind::Audio));
        a.track = 0;
        let dir = std::env::temp_dir().join(format!("tinvo-room-gone-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gone.wav");
        let (r, mut frames_tx, mut times_tx) = Recorder::fed(&path, 48_000, 1);
        a.begin_song_take(r);
        a.project.song.clear();
        frames_tx.push([0.5, 0.0]).unwrap();
        times_tx.push((Instant::now(), 1)).unwrap();
        let (tx, _rx) = spsc::channel(COMMAND_QUEUE);
        a.link = Some(EngineLink::new(tx, Arc::new(Shared::new())));
        a.tick();
        assert!(a.take.is_none());
        assert_eq!(
            a.status_text(),
            Some("the song no longer has that entry; Stopped before the song started: nothing recorded")
        );
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_whose_output_goes_away_is_kept_unplaced() {
        let mut a = App::new(Project::new(), None, None, 48_000, "t".into());
        a.project.song = vec![0];
        a.edit(Edit::AddTrack(InstrumentKind::Audio));
        a.track = 0;
        let dir = std::env::temp_dir().join(format!("tinvo-room-lost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lost.wav");
        let (r, mut frames_tx, mut times_tx) = Recorder::fed(&path, 48_000, 1);
        let (tx, mut rx) = spsc::channel(COMMAND_QUEUE);
        a.link = Some(EngineLink::new(tx, Arc::new(Shared::new())));
        a.begin_song_take(r);
        frames_tx.push([0.5, 0.0]).unwrap();
        times_tx.push((Instant::now(), 1)).unwrap();
        a.tick();
        let sent: Vec<Command> = std::iter::from_fn(|| rx.pop()).collect();
        assert!(sent.iter().any(|c| matches!(c, Command::RecordAudio { entry: 0, count_in: None, .. })));
        // Whether the song started is not known: the file stays.
        a.link = None;
        a.tick();
        assert!(a.take.is_none());
        let status = a.status_text().unwrap_or_default();
        assert!(status.starts_with("the audio output went away; Take not placed; 0.0 s recorded to "), "{status}");
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_take_ending_on_an_entry_s_start_leaves_the_clip_there() {
        // At 112 BPM a 10-step entry is 59 062.5 frames at 44.1 kHz, which
        // the engine rounds to 59 063; the clip on the next entry's start is
        // past the take, the one on its last step within it.
        let mut p = Project::new();
        p.song = vec![0, 0];
        p.tempo = 112.0;
        p.apply(Edit::SetPatternLength { pattern: 0, len: 10 }).unwrap();
        let tl = Timeline::new(&p, 1);
        let (rate, secs) = (44_100.0, 59_063.0 / 44_100.0);
        let c = |entry, pulse| ClipData::new("a".into(), entry, pulse, 10);
        assert!(!in_take(&tl, 0, secs, rate, &c(1, 0)));
        assert!(in_take(&tl, 0, secs, rate, &c(0, 0)) && in_take(&tl, 0, secs, rate, &c(0, 59)));
        // Past its entry's end it plays nowhere: not within.
        assert!(!in_take(&tl, 0, secs, rate, &c(0, 70)));
        assert!(in_take(&tl, 0, 2.0 * secs, rate, &c(1, 0)) && !in_take(&tl, 1, secs, rate, &c(0, 0)));
        // A take of a few frames still covers the clip it started on, and one
        // ending two frames past a clip's start covers that clip.
        assert!(in_take(&tl, 0, 5.0 / rate, rate, &c(0, 0)));
        let one = tl.seconds(0, 1.0);
        assert!(in_take(&tl, 0, one + 2.0 / rate, rate, &c(0, 1)));
        assert!(!in_take(&tl, 0, one, rate, &c(0, 1)));
        // At 128 BPM, pulse 74 is frame 69 375 at 48 kHz, the last of a take
        // of 69 376.
        p.tempo = 128.0;
        let tl = Timeline::new(&p, 1);
        assert!(in_take(&tl, 0, 69_376.0 / 48_000.0, 48_000.0, &c(1, 14)));
        assert!(!in_take(&tl, 0, 69_375.0 / 48_000.0, 48_000.0, &c(1, 14)));
        // At 86 BPM pulse 81 rounds down to frame 113 023.
        p.tempo = 86.0;
        let tl = Timeline::new(&p, 1);
        assert!(in_take(&tl, 0, 113_024.0 / 48_000.0, 48_000.0, &c(1, 21)));
        assert!(!in_take(&tl, 0, 113_023.0 / 48_000.0, 48_000.0, &c(1, 21)));
    }

    #[test]
    fn the_input_is_waited_for_as_long_as_the_output_holds_a_take_s_end_back() {
        let now = Instant::now();
        // Three seconds of a plugin's delay still to come back, at 48 kHz.
        assert_eq!(tail_deadline(now, 1_144_000.0, 1_000_000, 48_000), now + Duration::from_secs(3) + TAKE_TAIL);
        assert_eq!(tail_deadline(now, 10.0, 1_000_000, 48_000), now + TAKE_TAIL, "already heard");
    }

    #[test]
    fn a_take_stopped_before_the_input_hears_keeps_nothing() {
        let mut a = App::new(Project::new(), None, None, 48_000, "t".into());
        a.edit(Edit::AddTrack(InstrumentKind::Audio));
        a.track = 0;
        a.toggle_recording();
        assert_eq!(a.status_text(), Some("Recording onto an audio track plays the song: there is no audio output"));
        let dir = std::env::temp_dir().join(format!("tinvo-room-early-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("early.wav");
        let (r, mut frames_tx, _times) = Recorder::fed(&path, 48_000, 1);
        a.begin_song_take(r);
        frames_tx.push([0.5, 0.0]).unwrap();
        a.toggle_recording();
        assert!(a.take.is_none());
        assert_eq!(a.status_text(), Some("Stopped before the song started: nothing recorded"));
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_clip_file_streams_and_its_dropouts_are_reported() {
        let dir = std::env::temp_dir().join(format!("tinvo-stream-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let long = dir.join("long.wav");
        let frames = (crate::stream::STREAM_VALUES / 2 + 1) as usize;
        wav::write_file(&long, &vec![0.25; 2 * frames], 2, 48_000, SampleFormat::Pcm16).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.streamer = Arc::new(Streamer::manual());
        a.edit(Edit::AddTrack(InstrumentKind::Audio));
        keys(&mut a, &[Key::Char('\'')]);
        a.mode = Mode::Prompt(PromptKind::PlaceClip, long.display().to_string());
        keys(&mut a, &[Key::Enter]);
        let key = a.project.tracks[0].clips[0].path.clone();
        assert!(a.clip_bank[&key].stream().is_some(), "{:?}", a.status_text());
        assert!(
            a.status_text().is_some_and(|s| s.starts_with("Placed long.wav (streamed) · 43.69 s")),
            "{:?}",
            a.status_text()
        );
        // The clip's start and the file's overview count against the budget.
        let overview = frames.div_ceil(crate::clip::OVERVIEW_FRAMES);
        assert_eq!(a.clips_used(), crate::stream::head_cost(2) + overview);
        // A dropout, then a file that fails, are said.
        let port = a.streamer.port();
        port.dropout();
        a.tick();
        assert_eq!(a.status_text(), Some("A streamed clip dropped out: the disk read too slowly (1 so far)"));
        a.tick();
        std::fs::OpenOptions::new().write(true).open(&long).unwrap().set_len(1000).unwrap();
        let source = Arc::clone(a.clip_bank[&key].stream().unwrap());
        assert!(source.head(4800).is_err());
        a.tick();
        assert!(
            a.status_text().is_some_and(|s| s.starts_with("Cannot read a streamed clip: ")),
            "{:?}",
            a.status_text()
        );
        drop(source);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn clip_keys_stay_on_the_clip_they_change() {
        let dir = std::env::temp_dir().join(format!("tinvo-clipkeys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("one.wav"), dir.join("two.wav"));
        wav::write_file(&one, &[0.5; 48_000], 1, 48_000, SampleFormat::Float32).unwrap();
        wav::write_file(&two, &[0.5; 24_000], 1, 48_000, SampleFormat::Float32).unwrap();
        let mut p = Project::new();
        p.song = vec![0];
        let mut a = App::new(p, None, None, 48_000, "test".into());
        a.edit(Edit::AddTrack(InstrumentKind::Audio));
        keys(&mut a, &[Key::Char('\'')]);
        let place = |a: &mut App, at: (u16, u16), path: &Path| {
            a.clip_cursor = at;
            a.mode = Mode::Prompt(PromptKind::PlaceClip, path.display().to_string());
            keys(a, &[Key::Enter]);
        };
        // A second of A from the start, cut off a beat in by B.
        place(&mut a, (0, 0), &one);
        place(&mut a, (0, 24), &two);
        let clips = |a: &App| a.project.tracks[0].clips.iter().map(|c| (c.at(), c.len, c.gain_db)).collect::<Vec<_>>();
        assert_eq!(clips(&a), [((0, 0), 48_000, 0.0), ((0, 24), 24_000, 0.0)]);
        // A file only the replaced clip plays is not counted against the
        // budget; one another clip still plays is.
        let (one_key, two_key) = (a.project.tracks[0].clips[0].path.clone(), a.project.tracks[0].clips[1].path.clone());
        let only_a = a.project.tracks[0].clips[..1].to_vec();
        assert_eq!(a.project_cost(0, &only_a, &a.clip_bank), 48_000);
        let mut without = a.clip_bank.clone();
        without.remove(&one_key);
        assert_eq!(a.project_cost(0, &a.project.tracks[0].clips, &without), 24_000);
        assert_eq!(a.project_cost(0, &[], &a.clip_bank), 0);
        assert!(a.clip_bank.contains_key(&two_key));
        // End trims on A stay on A, though its end lies under B.
        let steps = a.undo.len();
        a.clip_cursor = (0, 0);
        keys(&mut a, &[Key::Char('{'), Key::Char('{')]);
        assert_eq!(clips(&a), [((0, 0), 36_000, 0.0), ((0, 24), 24_000, 0.0)]);
        assert_eq!((a.undo.len(), a.clip_cursor), (steps + 1, (0, 18)));
        // A quick change to another clip is a step of its own.
        keys(&mut a, &[Key::Char('-'), Key::PageDown, Key::Char('-')]);
        assert_eq!(clips(&a), [((0, 0), 36_000, -1.0), ((0, 24), 24_000, -1.0)]);
        assert_eq!(a.undo.len(), steps + 3);
        // In columns of a whole note both start in one column: each is
        // reached and changed on its own.
        keys(&mut a, &[Key::Char('/'), Key::Char('/'), Key::Char('/'), Key::Char('/')]);
        assert_eq!(a.status_text(), Some("Clip view: columns of 1/1"));
        keys(&mut a, &[Key::Char('=')]);
        assert_eq!(clips(&a), [((0, 0), 36_000, -1.0), ((0, 24), 24_000, 0.0)]);
        keys(&mut a, &[Key::PageUp, Key::Char('='), Key::Char('=')]);
        assert_eq!(clips(&a), [((0, 0), 36_000, 1.0), ((0, 24), 24_000, 0.0)]);
        assert!(frame(&a).row_text(1).contains("one.wav · 750 ms"), "{}", frame(&a).row_text(1));
        keys(&mut a, &[Key::PageDown, Key::Delete]);
        assert_eq!(clips(&a), [((0, 0), 36_000, 1.0)]);
        // Undone, a pick is forgotten: what the column shows is what the
        // keys act on, not the clip that now starts where the pick did.
        a.clip_unit = 0;
        place(&mut a, (0, 3), &two);
        a.clip_unit = 1;
        place(&mut a, (0, 0), &two);
        keys(&mut a, &[Key::Char('u')]);
        assert_eq!(clips(&a), [((0, 0), 36_000, 1.0), ((0, 3), 24_000, 0.0)]);
        keys(&mut a, &[Key::Delete]);
        assert_eq!(clips(&a), [((0, 0), 36_000, 1.0)]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_song_view_takes_clicks_and_the_wheel() {
        let mut a = app();
        keys(&mut a, &[Key::Char('S'), Key::Enter, Key::Enter, Key::Enter]);
        assert!(a.project.song.len() >= 3);
        click(&mut a, Target::Entry(0));
        assert_eq!(a.song_cursor, 0);
        let pattern = a.project.song[1];
        let at = spot(&a, Target::Entry(1));
        mouse(&mut a, MouseKind::ScrollUp, at);
        assert_eq!((a.song_cursor, a.project.song[1]), (1, pattern + 1));
        // The panel stays as the keys leave it in this view.
        let i = a.page_params()[2];
        let v = a.param_value(i);
        let at = spot(&a, Target::Param(i));
        mouse(&mut a, MouseKind::ScrollUp, at);
        mouse(&mut a, MouseKind::Press(Button::Right), at);
        assert_eq!((a.param_value(i), a.focus), (v, Focus::Grid));
    }

    #[test]
    fn lists_and_the_key_list_take_the_mouse() {
        let mut a = app();
        let device = |id: &str, is_default| Device { id: id.into(), name: id.to_uppercase(), is_default };
        a.open_device_picker(vec![device("a", true), device("b", false)], vec![device("mic", true)]);
        click(&mut a, Target::Item(2));
        assert_eq!(a.take_audio_request(), Some(StreamConfig { device: Some("b".into()), low_latency: false }));
        assert_eq!(a.mode, Mode::Normal);
        a.open_device_picker(vec![device("a", true)], vec![device("mic", true)]);
        click(&mut a, Target::Tab(true));
        assert!(matches!(&a.mode, Mode::Devices(p) if p.input_page));
        click(&mut a, Target::Item(1));
        assert_eq!(a.input_device.as_deref(), Some("mic"));
        a.open_midi_picker(vec![midi::Port { id: "k".into(), name: "Keys".into() }]);
        click(&mut a, Target::Item(1));
        assert_eq!(a.take_midi_request(), Some(Some("k".into())));
        // The key list scrolls with the wheel and closes on a click.
        a.mode = Mode::Help(0);
        frame(&a);
        mouse(&mut a, MouseKind::ScrollDown, (5, 5));
        assert_eq!(a.mode, Mode::Help(3));
        mouse(&mut a, MouseKind::Press(Button::Left), (5, 5));
        assert_eq!(a.mode, Mode::Normal);
        // Questions and prompts answer only to keys.
        let at = spot(&a, Target::Step(0, 1));
        let steps = a.project.tracks[0].steps[0];
        a.mode = Mode::Prompt(PromptKind::Rename, "x".into());
        mouse(&mut a, MouseKind::Press(Button::Left), at);
        a.mode = Mode::Confirm(Confirm::Quit);
        mouse(&mut a, MouseKind::Press(Button::Left), at);
        assert_eq!(a.project.tracks[0].steps[0], steps);
        assert_eq!(a.mode, Mode::Confirm(Confirm::Quit));
    }

    #[test]
    fn undoing_a_song_entry_s_removal_gives_the_engine_its_clips_back() {
        let (tx, mut rx) = spsc::channel(256);
        let mut p = Project::new();
        p.apply(Edit::InsertSongEntry { index: 0, pattern: 0 }).unwrap();
        p.apply(Edit::InsertSongEntry { index: 1, pattern: 0 }).unwrap();
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        let t = p.tracks.len() - 1;
        p.tracks[t].clips = vec![ClipData::new("a.wav".into(), 1, 0, 10)].into();
        let mut a = App::new(p, None, Some(EngineLink::new(tx, Arc::new(Shared::new()))), 48_000, "t".into());
        assert!(a.edit(Edit::RemoveSongEntry(1)));
        assert!(a.project.tracks[t].clips.is_empty());
        while rx.pop().is_some() {}
        a.undo();
        assert_eq!(a.project.tracks[t].clips[0].entry, 1);
        let sent: Vec<Command> = std::iter::from_fn(|| rx.pop()).collect();
        assert!(
            sent.iter().any(|c| matches!(c, Command::SetClips { track, clips: Some(l) }
                if usize::from(*track) == t && l.clips().len() == 1)),
            "the clips go back to the engine"
        );
        a.redo();
        assert!(a.project.tracks[t].clips.is_empty());
    }

    #[test]
    fn an_audio_track_is_drawn_and_takes_no_notes() {
        let mut p = Project::new();
        p.apply(Edit::InsertSongEntry { index: 0, pattern: 0 }).unwrap();
        p.apply(Edit::AddTrack(InstrumentKind::Audio)).unwrap();
        let t = p.tracks.len() - 1;
        p.tracks[t].clips = vec![ClipData::new("a.wav".into(), 0, 0, 10)].into();
        let mut a = App::new(p, None, None, 48_000, "t".into());
        a.track = t;
        let mut s = Screen::new(120, 40);
        a.draw(&mut s);
        keys(&mut a, &[Key::Enter, Key::Char('z'), Key::Char('x')]);
        a.draw(&mut s);
        keys(&mut a, &[Key::Char('v')]);
        assert_eq!((a.roll, a.status_text()), (false, Some("The piano roll is for melodic tracks")));
        // Opened on a melodic track, it does not show on an audio one.
        a.roll = true;
        assert!(!a.roll_active());
        assert!(a.project.tracks[t].steps.iter().flatten().all(Option::is_none));
    }
}
