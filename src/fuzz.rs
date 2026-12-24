//! Dependency-free fuzzing of what TINVO reads and keeps.
//!
//! Five targets, each with invariants checked on every input:
//!
//! - `project`: `.tvo` text. A file is either rejected with an error that
//!   points at one of its lines, or accepted; an accepted project saves to
//!   text that loads back equal and saves again identically, is rebuilt
//!   exactly by its own edits (the path the engine is created through), and
//!   renders without a non-finite sample.
//! - `wav`: WAV files. The header reader and the decoder agree; decoded
//!   audio lies inside the file and, for integer formats, inside `[-1, 1)`
//!   (`[-1, 1]` for 32-bit, whose largest values round to 1.0 in `f32`);
//!   reading block by block gives the same samples; re-encoding as float
//!   gives them back; the sampler's loader mixes them down exactly; and the
//!   sample renders without a non-finite sample, through a plain and a
//!   heavily processed track.
//! - `edits`: the input is a script of edits, names and sample paths applied
//!   to a new project. Every edit must be undone exactly by its inverse (or
//!   both must fail, leaving the project unchanged), and the final project
//!   must survive the same save round trip and rendering as above.
//! - `midi`: Standard MIDI Files. A file is either rejected with an error
//!   or read into a valid project (tracks and song entries within their
//!   limits) that saves and loads back equal; its own export reads back,
//!   and exporting that again gives the same project with nothing dropped;
//!   and it renders without a non-finite sample.
//! - `sfz`: SFZ instruments, includes and defines too. One is either
//!   refused with an error or read, the same each time, into at most
//!   [`MAX_ZONES`](crate::instrument::zone::MAX_ZONES) regions that each
//!   can play; their zones save into a project that loads back equal, and
//!   play without a non-finite sample.
//!
//! [`run`] mutates inputs from a corpus that starts as the seeds. It is not
//! coverage-guided: that needs compiler instrumentation and a fuzzing
//! runtime (libFuzzer through `cargo fuzz` needs a nightly toolchain and
//! crates), which this std-only build does without. Instead, an input joins
//! the corpus when its outcome is new: an error message not seen before
//! (numbers and quoted text left out), or acceptance with a combination of
//! features not seen before. Mutations that know the formats (lines, tokens
//! and parameter names for projects; chunk sizes and format fields for WAV
//! files) keep most inputs close to valid, where most of the code is.

use crate::clip::{self, ClipData};
use crate::dsp::noise::Rng;
use crate::dsp::wavetable::{Mip, Wavetable};
use crate::engine::{
    ChainId, Command, Division, Edit, Engine, LaneTarget, MAX_PATTERNS, MAX_SONG, MAX_STEPS, MAX_TRACKS, Meter, Part,
    Shared, Step,
};
use crate::group::{GROUP_PARAMS, MAX_GROUPS, group_param};
use crate::insert::{EffectKind, MAX_INSERT_PARAMS, MAX_SLOTS};
use crate::instrument::zone::{Mode, Placement, Trigger};
use crate::instrument::{InstrumentKind, SampleMap};
use crate::mix::{MIX_PARAMS, mp, send};
use crate::project::{self, GroupData, LaneData, Project, SlotData, TrackData, sanitize_group_name, sanitize_name};
use crate::render::Source;
use crate::sample;
use crate::scale::{CHROMATIC, Scale};
use crate::smf;
use crate::strip::{sp, track_param, track_param_count};
use crate::wav::{self, SampleFormat};
use std::collections::{BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest project or WAV input tried.
const MAX_INPUT: usize = 1 << 16;
/// Longest edit script tried; each edit clones the project twice.
const MAX_SCRIPT: usize = 1024;
/// Edits applied from one script at most.
const MAX_EDITS: usize = 64;
/// Inputs kept to mutate further.
const MAX_CORPUS: usize = 4096;
/// Frames rendered per check (half a second at 48 kHz).
const RENDER_FRAMES: usize = 24_000;

/// What is fuzzed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Project,
    Wav,
    Edits,
    Midi,
    Sfz,
}

/// How a checked input ended, when no invariant broke.
#[derive(Clone, Debug)]
struct Outcome {
    accepted: bool,
    /// What the input exercised; one not seen before keeps the input in
    /// the corpus.
    features: Vec<u64>,
}

impl Target {
    pub const ALL: [Self; 5] = [Self::Project, Self::Wav, Self::Edits, Self::Midi, Self::Sfz];

    pub fn id(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Wav => "wav",
            Self::Edits => "edits",
            Self::Midi => "midi",
            Self::Sfz => "sfz",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    /// The most bytes `--check` reads, as the reader of the target's files
    /// does: past it, the file is refused before it is read.
    pub fn file_limit(self) -> u64 {
        match self {
            Self::Midi => smf::MAX_FILE_BYTES,
            Self::Sfz => crate::sfz::MAX_SFZ_BYTES as u64,
            Self::Project | Self::Wav | Self::Edits => crate::project::MAX_FILE_BYTES,
        }
    }

    fn max_len(self) -> usize {
        if self == Self::Edits { MAX_SCRIPT } else { MAX_INPUT }
    }

    /// The inputs a run starts from.
    pub fn seeds(self) -> Vec<Vec<u8>> {
        match self {
            Self::Project => project_seeds(),
            Self::Wav => wav_seeds(),
            Self::Edits => edit_seeds(),
            Self::Midi => midi_seeds(),
            Self::Sfz => sfz_seeds(),
        }
    }

    fn check(self, input: &[u8], render: bool) -> Result<Outcome, String> {
        match self {
            Self::Project => check_project(input, render),
            Self::Wav => check_wav(input, render),
            Self::Edits => check_edits(input, render),
            Self::Midi => check_midi(input, render),
            Self::Sfz => check_sfz(input, render),
        }
    }

    fn mutate(self, rng: &mut Rng, input: &mut Vec<u8>, corpus: &[Vec<u8>]) {
        match self {
            Self::Project => mutate_project(rng, input, corpus),
            Self::Wav => mutate_wav(rng, input, corpus),
            Self::Edits | Self::Midi => mutate_bytes(rng, input, corpus),
            Self::Sfz => mutate_sfz(rng, input, corpus),
        }
    }
}

/// Checks one input against `target`'s invariants: `Ok(true)` if it was
/// accepted, `Ok(false)` if it was rightly rejected, `Err` with what broke
/// (a panic included). `render` also plays accepted inputs.
pub fn check(target: Target, input: &[u8], render: bool) -> Result<bool, String> {
    check_caught(target, input, render).map(|o| o.accepted)
}

fn check_caught(target: Target, input: &[u8], render: bool) -> Result<Outcome, String> {
    caught(|| target.check(input, render))
}

/// What `check`, run by `f`, found, with a panic as a failure.
fn caught(f: impl FnOnce() -> Result<Outcome, String>) -> Result<Outcome, String> {
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "(no message)".into());
            Err(format!("panic: {message}"))
        }
    }
}

/// What `tinvo fuzz TARGET --check FILE` found of a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    /// The reader takes it, and every invariant holds.
    Accepted,
    /// The reader refuses it; why, when that is not in what it holds (its
    /// size, its path).
    Rejected(Option<String>),
    /// The sample loader takes it, but it is larger than the checks read
    /// (why), so they did not run.
    AcceptedUnchecked(String),
}

/// Checks the file at `path` as the editor's reader for `target` reads it:
/// no more of it than that reader would, a project only where it could be
/// loaded from, and an SFZ file with its includes from its own folder.
/// `as_fuzzed` checks it as a fuzz run did instead: an SFZ file's includes
/// are the ones the fuzzer makes up, so a saved failure that names them
/// fails again wherever it is.
pub fn check_path(target: Target, path: &Path, as_fuzzed: bool) -> Result<Verdict, String> {
    check_path_within(target, path, target.file_limit(), as_fuzzed)
}

/// The command that checks again an input a fuzz run saved to `file`.
pub fn replay_command(target: Target, file: &str) -> String {
    let as_fuzzed = if target == Target::Sfz { " --as-fuzzed" } else { "" };
    format!("tinvo fuzz {} --check {file}{as_fuzzed}", target.id())
}

fn check_path_within(target: Target, path: &Path, limit: u64, as_fuzzed: bool) -> Result<Verdict, String> {
    if target == Target::Project {
        if let Err(e) = crate::project::unicode_path(path) {
            return Ok(Verdict::Rejected(Some(e.into())));
        }
    }
    let input = match crate::fsutil::read_bytes(path, limit) {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            // The sample loader seeks past chunks it does not read, so a
            // file over the limit can still load: it decides.
            if target == Target::Wav {
                return Ok(match sample::load(path) {
                    Ok(_) => Verdict::AcceptedUnchecked(e.to_string()),
                    Err(e) => Verdict::Rejected(Some(e)),
                });
            }
            return Ok(Verdict::Rejected(Some(e.to_string())));
        }
        read => read.map_err(|e| e.to_string())?,
    };
    let outcome = match target {
        Target::Sfz if !as_fuzzed => {
            let dir = path.parent().unwrap_or(Path::new(""));
            caught(|| check_sfz_from(&input, true, Some(dir)))?
        }
        _ => check_caught(target, &input, true)?,
    };
    Ok(if outcome.accepted { Verdict::Accepted } else { Verdict::Rejected(None) })
}

/// How long a run goes on.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub seed: u64,
    /// Inputs to check at most.
    pub runs: u64,
    /// Time to run at most.
    pub time: Option<Duration>,
    /// One accepted input in this many is also rendered (0: never).
    pub render_every: u64,
}

/// What a finished run (or one in progress) did.
#[derive(Clone, Copy, Debug, Default)]
pub struct Report {
    pub runs: u64,
    pub accepted: u64,
    pub rendered: u64,
    pub corpus: usize,
    pub elapsed: Duration,
    /// The longest a single input took.
    pub slowest: Duration,
}

/// An input that broke an invariant, reduced as far as it still does.
#[derive(Clone, Debug)]
pub struct Failure {
    pub input: Vec<u8>,
    pub message: String,
    /// Inputs checked before it was found.
    pub runs: u64,
}

/// Fuzzes `target` until `opts` says stop or an invariant breaks.
/// `progress` is called about once a second.
pub fn run(target: Target, opts: &Options, progress: &mut dyn FnMut(&Report)) -> Result<Report, Failure> {
    let start = Instant::now();
    let mut rng = Rng::new(opts.seed);
    let seeds = target.seeds();
    let mut corpus: Vec<Vec<u8>> = Vec::new();
    // Indices of the corpus inputs that were accepted. Most mutations of a
    // valid input are rejected, so valid parents keep the deeper checks busy.
    let mut valid: Vec<usize> = Vec::new();
    let mut seen = HashSet::new();
    let mut report = Report::default();
    let mut last_progress = start;
    while report.runs < opts.runs && opts.time.is_none_or(|t| start.elapsed() < t) {
        let n = report.runs as usize;
        let input = match seeds.get(n) {
            Some(seed) => seed.clone(),
            None => {
                let parent = if !valid.is_empty() && !one_in(&mut rng, 4) {
                    valid[below(&mut rng, valid.len())]
                } else {
                    below(&mut rng, corpus.len())
                };
                let mut input = corpus[parent].clone();
                for _ in 0..1 + below(&mut rng, 4) {
                    target.mutate(&mut rng, &mut input, &corpus);
                }
                input.truncate(target.max_len());
                input
            }
        };
        let render = opts.render_every > 0 && report.accepted % opts.render_every == 0;
        let t0 = Instant::now();
        let result = check_caught(target, &input, render);
        report.slowest = report.slowest.max(t0.elapsed());
        report.runs += 1;
        match result {
            Ok(outcome) => {
                if outcome.accepted {
                    report.accepted += 1;
                    report.rendered += u64::from(render);
                }
                // Every feature is recorded, so `any` must not stop early.
                let new = outcome.features.iter().fold(false, |new, &f| seen.insert(f) | new);
                if n < seeds.len() || (new && corpus.len() < MAX_CORPUS) {
                    if outcome.accepted {
                        valid.push(corpus.len());
                    }
                    corpus.push(input);
                }
            }
            Err(message) => {
                let fails = |b: &[u8]| check_caught(target, b, render).err();
                let (input, message) = minimize(input, message, fails);
                return Err(Failure { input, message, runs: report.runs });
            }
        }
        if last_progress.elapsed() >= Duration::from_secs(1) {
            last_progress = Instant::now();
            report.corpus = corpus.len();
            report.elapsed = start.elapsed();
            progress(&report);
        }
    }
    report.corpus = corpus.len();
    report.elapsed = start.elapsed();
    Ok(report)
}

/// Removes ever smaller pieces of a failing input while it still fails
/// (`fails` returns the failure), within a fixed number of tries.
fn minimize(mut input: Vec<u8>, mut message: String, fails: impl Fn(&[u8]) -> Option<String>) -> (Vec<u8>, String) {
    let mut tries = 4000u32;
    let mut chunk = input.len().div_ceil(2).max(1);
    loop {
        let mut i = 0;
        while i < input.len() && tries > 0 {
            tries -= 1;
            let mut shorter = input.clone();
            shorter.drain(i..(i + chunk).min(input.len()));
            match fails(&shorter) {
                Some(m) => {
                    input = shorter;
                    message = m;
                }
                None => i += chunk,
            }
        }
        if chunk == 1 || tries == 0 {
            return (input, message);
        }
        chunk = chunk.div_ceil(2);
    }
}

fn below(rng: &mut Rng, n: usize) -> usize {
    (rng.next_u64() % n.max(1) as u64) as usize
}

fn one_in(rng: &mut Rng, n: usize) -> bool {
    below(rng, n) == 0
}

fn hash_of<T: Hash>(value: T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// An error message without its numbers and quoted text, so that the same
/// error about different values counts once. Messages quote one value at
/// most, and the value may itself hold quotes, so everything from the first
/// quote to the last goes.
fn message_shape(message: &str) -> String {
    let unquoted = match (message.find('\''), message.rfind('\'')) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &message[..=a], &message[b..]),
        _ => message.to_string(),
    };
    unquoted.chars().filter(|c| !c.is_ascii_digit()).collect()
}

fn same_bits(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// Byte values worth trying: boundaries of the integer widths and of
/// TINVO's own limits.
const INTERESTING: [u32; 30] = [
    0,
    1,
    2,
    3,
    4,
    7,
    8,
    15,
    16,
    17,
    31,
    32,
    63,
    64,
    65,
    127,
    128,
    255,
    256,
    1023,
    4096,
    32_767,
    32_768,
    65_535,
    65_536,
    0x7fff_ffff,
    0x8000_0000,
    0xffff_fff0,
    0xffff_fffe,
    0xffff_ffff,
];

/// Format-blind mutations.
fn mutate_bytes(rng: &mut Rng, b: &mut Vec<u8>, corpus: &[Vec<u8>]) {
    let len = b.len();
    match below(rng, 8) {
        0 if len > 0 => {
            let i = below(rng, len);
            b[i] ^= 1 << below(rng, 8);
        }
        1 if len > 0 => {
            let i = below(rng, len);
            b[i] = rng.next_u64() as u8;
        }
        2 if len > 0 => {
            let v = INTERESTING[below(rng, INTERESTING.len())].to_le_bytes();
            let width = [1, 2, 4][below(rng, 3)];
            let i = below(rng, len);
            for (k, &byte) in v[..width].iter().enumerate() {
                if let Some(x) = b.get_mut(i + k) {
                    *x = byte;
                }
            }
        }
        3 if len > 0 => {
            let i = below(rng, len);
            let n = 1 + below(rng, (len - i).min(64));
            b.drain(i..i + n);
        }
        4 => {
            let i = below(rng, len + 1);
            let insert: Vec<u8> = (0..1 + below(rng, 16)).map(|_| rng.next_u64() as u8).collect();
            b.splice(i..i, insert);
        }
        5 if len > 0 => {
            let i = below(rng, len);
            let part = b[i..i + 1 + below(rng, (len - i).min(256))].to_vec();
            let at = below(rng, len + 1);
            b.splice(at..at, part);
        }
        6 if !corpus.is_empty() => {
            let other = &corpus[below(rng, corpus.len())];
            if !other.is_empty() {
                b.truncate(below(rng, len + 1));
                b.extend_from_slice(&other[below(rng, other.len())..]);
            }
        }
        7 if len > 0 => b.truncate(below(rng, len)),
        _ => {}
    }
}

// ---------------------------------------------------------------- projects

const PROJECT_KEYS: [&str; 33] = [
    "scale",
    "control",
    "tinvo",
    "master_insert",
    "master_insert_param",
    "insert",
    "insert_param",
    "tempo",
    "swing",
    "pattern_length",
    "master_gain_db",
    "song",
    "loop",
    "marker",
    "mix",
    "track",
    "group",
    "name",
    "sample",
    "gain_db",
    "pan",
    "mute",
    "solo",
    "pattern",
    "lane",
    "parts",
    "point",
    "param",
    "step",
    "clip",
    "take",
    "end",
    "#",
];

const ODD_TOKENS: [&str; 47] = [
    "minor",
    "F#",
    "off",
    "0",
    "-0",
    "1",
    "-1",
    "+1",
    "2",
    "4",
    "5",
    "9",
    "10",
    "12",
    "13",
    "-13",
    "15",
    "16",
    "63",
    "64",
    "65",
    "127",
    "128",
    "255",
    "256",
    "257",
    "65535",
    "4294967296",
    "0.5",
    "1e38",
    "3.5e38",
    "1e-45",
    "inf",
    "-inf",
    "NaN",
    "0x10",
    "",
    "A",
    "P",
    "Q",
    "true",
    "false",
    "-",
    "3,7,10",
    "7,3",
    "0,4",
    "1,2,3,4",
];

/// Characters that are easy to get wrong around line-based text.
const ODD_CHARS: [&str; 10] = ["\u{a0}", "\u{2028}", "\u{85}", "\t", "\u{0}", "\u{b}", "é", "#", "🎹", "\u{feff}"];

fn token(rng: &mut Rng) -> String {
    match below(rng, 8) {
        7 => {
            // An effect, one of its parameters, or a lane on one.
            let kind = EffectKind::ALL[below(rng, EffectKind::ALL.len())];
            let id = kind.params()[below(rng, kind.params().len())].id;
            match below(rng, 4) {
                0 => kind.id().to_string(),
                1 => id.to_string(),
                2 => format!("insert{}.{id}", below(rng, MAX_SLOTS + 1)),
                _ => format!("{}.insert{}.{id}", ["master", "group1", "group2"][below(rng, 3)], below(rng, MAX_SLOTS)),
            }
        }
        0 => ODD_TOKENS[below(rng, ODD_TOKENS.len())].to_string(),
        1 => {
            let kind = InstrumentKind::ALL[below(rng, InstrumentKind::ALL.len())];
            let count = track_param_count(kind);
            track_param(kind, below(rng, count)).map_or("drive", |s| s.id).to_string()
        }
        2 => MIX_PARAMS[below(rng, MIX_PARAMS.len())].id.to_string(),
        3 => InstrumentKind::ALL[below(rng, InstrumentKind::ALL.len())].id().to_string(),
        4 => f32::from_bits(rng.next_u64() as u32).to_string(),
        5 => (rng.next_u64() % 300).to_string(),
        _ => ODD_CHARS[below(rng, ODD_CHARS.len())].to_string(),
    }
}

fn mutate_project(rng: &mut Rng, b: &mut Vec<u8>, corpus: &[Vec<u8>]) {
    if one_in(rng, 4) {
        mutate_bytes(rng, b, corpus);
        return;
    }
    let text = String::from_utf8_lossy(b).into_owned();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let n = lines.len();
    match below(rng, 7) {
        0 if n > 0 => {
            lines.remove(below(rng, n));
        }
        1 if n > 0 => {
            let line = lines[below(rng, n)].clone();
            lines.insert(below(rng, n + 1), line);
        }
        2 if n > 1 => lines.swap(below(rng, n), below(rng, n)),
        3 => {
            let mut line = PROJECT_KEYS[below(rng, PROJECT_KEYS.len())].to_string();
            for _ in 0..below(rng, 9) {
                line.push(' ');
                line.push_str(&token(rng));
            }
            lines.insert(below(rng, n + 1), line);
        }
        4 if n > 0 => {
            let i = below(rng, n);
            let mut tokens: Vec<String> = lines[i].split(' ').map(str::to_owned).collect();
            let k = below(rng, tokens.len());
            tokens[k] = token(rng);
            lines[i] = tokens.join(" ");
        }
        5 if !corpus.is_empty() => {
            let other = String::from_utf8_lossy(&corpus[below(rng, corpus.len())]).into_owned();
            let theirs: Vec<&str> = other.lines().collect();
            if !theirs.is_empty() {
                lines.insert(below(rng, n + 1), theirs[below(rng, theirs.len())].to_owned());
            }
        }
        6 if n > 0 => {
            let i = below(rng, n);
            lines[i].push(' ');
            lines[i].push_str(&token(rng));
        }
        _ => {}
    }
    let end = if one_in(rng, 16) { "\r\n" } else { "\n" };
    let mut text = lines.join(end);
    text.push_str(end);
    *b = text.into_bytes();
}

fn project_seeds() -> Vec<Vec<u8>> {
    let mut rich = Project::demo();
    rich.song = vec![0, 1, 2, 1, 15];
    rich.loop_region = Some((1, 2));
    rich.tempo_points[1] = Some(100.0);
    rich.tempo_points[3] = Some(140.5);
    rich.tempo_ramp = true;
    rich.set_marker(0, "intro").expect("an entry");
    rich.set_marker(3, "drop é").expect("an entry");
    rich.tracks[0].parts[1] = Part::Pattern(15);
    rich.tracks[0].parts[4] = Part::Rest;
    rich.tracks[2].parts[0] = Part::Pattern(1);
    rich.pattern_lens[1] = 7;
    rich.pattern_lens[15] = 64;
    rich.divisions[1] = Division::EighthTriplet;
    rich.divisions[15] = Division::ThirtySecond;
    rich.meters[1] = Meter::new(6, 8).expect("a valid meter");
    rich.swing = 62.5;
    rich.mix[mp::LIMITER] = MIX_PARAMS[mp::LIMITER].max;
    rich.mix[mp::REVERB_DECAY] = MIX_PARAMS[mp::REVERB_DECAY].max;
    {
        let t = &mut rich.tracks[0];
        let spec = LaneTarget::Track(2).spec(t.kind).expect("an instrument parameter");
        t.lanes[0] = LaneData::new(Some(LaneTarget::Track(2)), true);
        t.lanes[0].points[0][0] = Some(spec.min);
        t.lanes[0].points[1][6] = Some(spec.max);
        let n = t.kind.params().len();
        t.params[n + sp::DRIVE] = 6.0;
        t.params[n + sp::COUNT + send::REVERB] = -6.0;
        t.steps[1][3] = Some(Step { chord: [3, 7, 10], offset: -12, chance: 40, ratchet: 3, ..Step::new(48, 90, 2) });
    }
    {
        let t = &mut rich.tracks[1];
        let target = LaneTarget::Mix(mp::REVERB_DECAY as u8);
        t.lanes[3] = LaneData::new(Some(target), false);
        t.lanes[3].points[2][5] = Some(MIX_PARAMS[mp::REVERB_DECAY].min);
    }
    {
        let mut drums = GroupData::new("Drums é".into());
        drums.gain_db = -4.5;
        drums.pan = 0.3;
        drums.params[sp::COMP_RATIO] = 6.0;
        drums.params[sp::COUNT + send::REVERB] = -9.0;
        rich.groups = vec![drums, GroupData::new("Muted".into())];
        rich.groups[1].mute = true;
        rich.tracks[0].group = Some(0);
        rich.tracks[1].group = Some(0);
        rich.tracks[3].group = Some(1);
        let t = &mut rich.tracks[2];
        t.lanes[1] = LaneData::new(Some(LaneTarget::Group { group: 0, index: 1 }), true);
        t.lanes[1].points[0][2] = Some(-1.0);
        t.lanes[1].points[0][9] = Some(1.0);
    }
    {
        // An effect in each kind of chain, one off its defaults, and lanes on them.
        rich.master_chain[7] = Some(SlotData::new(EffectKind::Reverb));
        let mut delay = SlotData::new(EffectKind::Delay);
        delay.params[2] = 0.8;
        rich.groups[0].chain[0] = Some(delay);
        rich.tracks[4].chain[3] = Some(SlotData::new(EffectKind::Drive));
        rich.tracks[4].chain[5] = Some(SlotData::new(EffectKind::Chorus));
        let t = &mut rich.tracks[4];
        t.lanes[0] = LaneData::new(Some(LaneTarget::Slot { slot: 3, kind: EffectKind::Drive, index: 1 }), true);
        t.lanes[0].points[0][4] = Some(12.0);
        let target = LaneTarget::GroupSlot { group: 0, slot: 0, kind: EffectKind::Delay, index: 5 };
        t.lanes[1] = LaneData::new(Some(target), false);
        t.lanes[1].points[0][0] = Some(0.9);
        let target = LaneTarget::MasterSlot { slot: 7, kind: EffectKind::Reverb, index: 0 };
        rich.tracks[5].lanes[2] = LaneData::new(Some(target), false);
    }
    let mut sampler = TrackData::new(InstrumentKind::Sampler);
    sampler.name = "Loop é".into();
    sampler.sample = Some("drums/loop one.wav".into());
    let layer = Placement { keys: (36, 48), vels: (64, 127), root: Some(40), seq: (2, 3), ..Placement::WHOLE };
    let tail = Placement { trigger: Trigger::Release, gain_db: -9.5, start: 100, end: Some(9000), ..layer };
    sampler.zones = vec![
        project::ZoneData { place: layer, path: "kit/hard 2.wav".into() },
        project::ZoneData { place: tail, path: "/abs/tail.wav".into() },
    ]
    .into();
    sampler.steps[15][63] = Some(Step::new(127, 127, 64));
    rich.tracks.push(sampler);
    let mut table = TrackData::new(InstrumentKind::Synth);
    table.sample = Some("tables/sweep one.wav".into());
    table.params[0] = 4.0;
    rich.tracks.push(table);
    let mut audio = TrackData::new(InstrumentKind::Audio);
    audio.name = "Vocal é".into();
    let mut late = ClipData::new("takes/vocal two.wav".into(), 3, 95, 96_000);
    (late.start, late.gain_db, late.fade_in, late.fade_out) = (480, -3.5, 64, 2_000);
    audio.clips =
        vec![ClipData::new("/abs/pad.wav".into(), 0, 0, 1 << 20), ClipData::new("takes/a.wav".into(), 0, 12, 10), late]
            .into();
    rich.tracks.push(audio);
    let mut texts = vec![Project::new().to_text(), Project::demo().to_text(), rich.to_text()];
    texts.extend(
        [
            "tinvo 1\ntempo 120\npattern_length 12\nmaster_gain_db -3\n\ntrack kick\nname Kick\ngain_db 0\npan 0\nmute false\nsolo false\nstep 0 36 100 1\nstep 8 36 80 1\nend\n",
            "tinvo 2\ntempo 98.5\nswing 60\n\ntrack synth\nstep 4 60 90 2 50 3\nend\n",
            "tinvo 3\ntempo 120\n# a comment\n\ntrack synth\nstep 0 60 100 1 100 1 -4 4,7\nend\n",
            "tinvo 4\ntempo 140\n\ntrack sampler\nsample ../samples/kick.wav\nend\n",
            "tinvo 5\nsong A B A\nloop 1 2\npattern_length B 32\n\ntrack snare\npattern B\nstep 31 38 127 1 100 2 0 -\nend\n",
            "tinvo 6\ntempo 120\n\ntrack synth\nlane 0 volume ramp\npoint 0 0 -60\npattern C\npoint 0 15 6\nend\n",
            "tinvo 8\ntempo 120\nmix reverb_decay 2.4\n\ntrack clap\nparam send_reverb -12\nend\n",
            "tinvo 10\nmarker 0 a\nmarker 2 b c\nsong A B C\n",
            "tinvo 11\nsong A B A\npattern_length C 3\n\ntrack kick\nparts . C -\nstep 1 36 100 1 100 1 0 -\nend\n",
            // Plugins by a few ids, so a long run keeps finding ids it has
            // seen: the ids a run takes are never given back.
            "tinvo 21\nsong A B\n\ntrack audio\nclip 0 0 0 48000 0 0 0 a.wav\nclip 1 6 100 9 -6 1 2 b c.wav\nend\n",
            "tinvo 22\nsong A B\nloop 1 1\n\ntrack audio\nclip 1 0 10 100 0 0 0 t.wav\ntake 1 0 10 100 t.wav\ntake 1 0 0 90 u v.wav\nend\n",
            "tinvo 23\nmaster_insert 1 eq\n\ngroup G\ninsert 2 drive\nend\n\ncontrol 1 20 reverb_decay\ncontrol 1 21 master.insert1.bypass\ncontrol 2 20 group1.volume\ncontrol 16 119 group1.insert2.bypass\n\ntrack synth\ninsert 0 chorus\ncontrol 1 74 cutoff\ncontrol 1 7 volume\ncontrol 1 71 insert0.bypass\nlane 0 cutoff ramp\nend\n",
            "tinvo 24\ntempo 97\nswing 61\n\ntrack synth\nparam arp_mode 5\nparam arp_rate 5\nparam arp_octaves 3\nparam arp_gate 0.05\ncontrol 1 74 arp_gate\nlane 0 arp_mode ramp\nstep 0 60 100 64 100 1 7 4,7,11\nstep 3 48 90 3 50 1 -12 12\npoint 0 0 1\npoint 0 9 5\nend\n",
            "tinvo 24\nscale F# dorian\n\ntrack synth\nstep 0 60 100 1 100 1 0 1,4,10\nend\n",
            "tinvo 16\nmaster_insert 0 plugin org.tinvo.fuzz.fx\n\ngroup G\ninsert 7 plugin org.tinvo.fuzz.fx\nend\n\ntrack plugin org.tinvo.fuzz.synth\ngroup 1\nparam send_reverb -12\ninsert 1 plugin org.tinvo.fuzz.fx\ninsert_param 1 bypass 1\nstep 0 60 100 1 100 1 0 -\nend\n",
        ]
        .map(String::from),
    );
    texts.into_iter().map(String::into_bytes).collect()
}

/// The first word of each line, with the parameter, instrument or version
/// it names where it names one: what an accepted project is made of.
fn project_features(text: &str) -> Vec<u64> {
    let mut features = BTreeSet::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else { continue };
        let key = if key.starts_with('#') { "#" } else { key };
        let (detail, version) = match key {
            "param" | "mix" | "track" => (words.next().unwrap_or(""), None),
            "lane" => (words.nth(1).unwrap_or(""), None),
            // As a number: `+9` and `009` are the same version.
            "tinvo" => ("", words.next().and_then(|v| v.parse::<u32>().ok())),
            _ => ("", None),
        };
        features.insert(hash_of(("ok", key, detail, version)));
    }
    features.into_iter().collect()
}

fn check_project(input: &[u8], render: bool) -> Result<Outcome, String> {
    // A project file is UTF-8 text, or it is refused before it is parsed.
    let Ok(text) = std::str::from_utf8(input) else {
        return Ok(Outcome { accepted: false, features: vec![hash_of(("error", "not UTF-8"))] });
    };
    match Project::from_text(text) {
        Err(e) => {
            let lines = text.lines().count().max(1);
            if e.line == 0 || e.line > lines {
                return Err(format!("an error on line {} of {lines}: {e}", e.line));
            }
            // Only known keys: the first word of a broken line can be anything.
            let key = text.lines().nth(e.line - 1).and_then(|l| l.split_whitespace().next()).unwrap_or("");
            let key = PROJECT_KEYS.iter().find(|&&k| k == key).copied().unwrap_or("?");
            Ok(Outcome { accepted: false, features: vec![hash_of(("error", message_shape(&e.message), key))] })
        }
        Ok(p) => {
            check_project_invariants(&p, render)?;
            Ok(Outcome { accepted: true, features: project_features(text) })
        }
    }
}

/// What every project TINVO holds must satisfy.
fn check_project_invariants(p: &Project, render: bool) -> Result<(), String> {
    check_markers(p)?;
    check_parts(p)?;
    check_clips(p)?;
    check_controls(p)?;
    check_scale(p)?;
    let saved = p.to_text();
    let back = Project::from_text(&saved).map_err(|e| format!("the saved project does not load: {e}\n{saved}"))?;
    if back != *p {
        return Err(format!("the saved project loads differently\n{saved}"));
    }
    if back.to_text() != saved {
        return Err(format!("saving the loaded project gives different text\n{saved}"));
    }
    let mut rebuilt = Project::new();
    for edit in p.to_edits() {
        rebuilt.apply(edit).map_err(|e| format!("the project's own edit {edit:?} is rejected: {e}"))?;
    }
    if without_meta(&rebuilt) != without_meta(p) {
        return Err(format!("the project's edits rebuild a different project\n{saved}"));
    }
    if render {
        render_check(p, &[])?;
    }
    Ok(())
}

/// Clips sit on audio tracks, on song entries, in song order, each one
/// valid.
fn check_clips(p: &Project) -> Result<(), String> {
    for (i, t) in p.tracks.iter().enumerate() {
        if !t.clips.is_empty() && t.kind != InstrumentKind::Audio {
            return Err(format!("track {i}, a {} track, has clips", t.kind.id()));
        }
        if let Some(e) = clip::list_problem(&t.clips) {
            return Err(format!("track {i}'s clips: {e}"));
        }
        if let Some(c) = t.clips.iter().find(|c| usize::from(c.entry) >= p.song.len()) {
            return Err(format!("track {i} has a clip {c:?} past the song's {} entries", p.song.len()));
        }
        if !t.takes.is_empty() && t.kind != InstrumentKind::Audio {
            return Err(format!("track {i}, a {} track, has takes", t.kind.id()));
        }
        if t.takes.len() > clip::MAX_TAKES {
            return Err(format!("track {i} keeps {} takes", t.takes.len()));
        }
        if let Some(c) = t.takes.iter().find(|c| usize::from(c.entry) >= p.song.len() || c.problem().is_some()) {
            return Err(format!("track {i} has a take {c:?} no project may hold"));
        }
    }
    Ok(())
}

/// Past the song's end every track follows.
fn check_parts(p: &Project) -> Result<(), String> {
    for (i, t) in p.tracks.iter().enumerate() {
        if let Some(e) = t.parts[p.song.len()..].iter().position(|&x| x != Part::Follow) {
            return Err(format!("track {i} has a part on entry {} of a song of {}", p.song.len() + e, p.song.len()));
        }
    }
    Ok(())
}

/// Markers sit on song entries, in song order, one per entry, with
/// distinct, clean, non-empty names.
fn check_markers(p: &Project) -> Result<(), String> {
    for pair in p.markers.windows(2) {
        if pair[0].entry >= pair[1].entry {
            return Err(format!("markers out of order: {:?}", p.markers));
        }
    }
    for (i, m) in p.markers.iter().enumerate() {
        if usize::from(m.entry) >= p.song.len() {
            return Err(format!("marker {m:?} is past the song's {} entries", p.song.len()));
        }
        if m.name.is_empty() || m.name.trim() != m.name || m.name.chars().any(char::is_control) {
            return Err(format!("marker {m:?} has an unclean name"));
        }
        if p.markers[..i].iter().any(|o| o.name == m.name) {
            return Err(format!("two markers are named {:?}", m.name));
        }
    }
    Ok(())
}

/// Every controller moves one parameter there is, and every parameter has at
/// most one.
fn check_controls(p: &Project) -> Result<(), String> {
    for (i, c) in p.controls.iter().enumerate() {
        p.check_control(c).map_err(|e| format!("{c:?}: {e}"))?;
        if i > 0 && (p.controls[i - 1].channel, p.controls[i - 1].controller) >= (c.channel, c.controller) {
            return Err(format!("controllers out of order: {:?}", p.controls));
        }
        if p.controls[..i].iter().any(|o| (o.track, o.target) == (c.track, c.target)) {
            return Err(format!("two controllers move {:?}", c.target));
        }
    }
    Ok(())
}

/// Moved along the project's scale, or into it, a step stays a valid one,
/// and its notes are the scale's.
fn check_scale(p: &Project) -> Result<(), String> {
    let Some(k) = p.scale else { return Ok(()) };
    for step in p.tracks.iter().flat_map(|t| t.steps.iter().flatten().flatten()) {
        let fail = |what: &str, to: Step| Err(format!("{step:?} {what} {} is {to:?}", k.name()));
        let to = k.fitted(*step);
        if to.sanitized() != to || k.outside(&to) != 0 || (k.outside(step) == 0 && to != *step) {
            return fail("fitted to", to);
        }
        for up in [false, true] {
            let to = k.moved(*step, up);
            let right_way = if up { to.note > step.note } else { to.top() < step.top() };
            let moved = right_way && k.outside(&to) == 0 && to.note_count() == step.note_count();
            if to.sanitized() != to || (to != *step && !moved) {
                return fail("moved along", to);
            }
        }
    }
    Ok(())
}

/// The project without what edits do not carry: track names, samples,
/// clips, markers, controllers and the scale.
fn without_meta(p: &Project) -> Project {
    let mut p = p.clone();
    for t in &mut p.tracks {
        t.name.clear();
        t.sample = None;
        t.zones = Arc::new([]);
        t.clips = Arc::new([]);
        t.takes = Arc::new([]);
    }
    for g in &mut p.groups {
        g.name.clear();
    }
    p.markers.clear();
    p.controls.clear();
    p.scale = None;
    p
}

fn midi_seeds() -> Vec<Vec<u8>> {
    let demo = Project::demo();
    let export = |source, loops| smf::write(&demo, source, loops).expect("the demo exports");
    let mut seeds = vec![export(Source::Song, 1), export(Source::Pattern(0), 2)];
    // Format 0 with running status, a velocity-0 release, system exclusive,
    // a tempo, a time signature, a marker and drums.
    #[rustfmt::skip]
    let events: &[u8] = &[
        0x00, 0xFF, 0x51, 0x03, 0x09, 0x27, 0xC0, 0x00, 0xFF, 0x58, 0x04, 6, 3, 12, 8,
        0x00, 0xF0, 0x02, 0x7E, 0xF7, 0x00, 0xFF, 0x06, 0x01, b'A',
        0x00, 0x90, 60, 100, 0x00, 64, 90, 0x60, 60, 0, 0x00, 64, 0,
        0x00, 0x99, 36, 110, 0x30, 36, 0, 0x81, 0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20,
        0x00, 0xB0, 64, 127, 0x00, 0xE0, 0, 64, 0x00, 0xC0, 5,
        0x00, 0xFF, 0x2F, 0x00,
    ];
    let mut f = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec();
    f.extend_from_slice(&(events.len() as u32).to_be_bytes());
    f.extend_from_slice(events);
    seeds.push(f);
    // Format 1, 24 tracks of one note each, nine of them on one key: more
    // tracks than an export has channels for, which takes passes to settle.
    let mut f = b"MThd\0\0\0\x06\0\x01\0\x18\0\x60".to_vec();
    for t in 0..24u8 {
        let key = if t < 15 { 60 + t } else { 60 };
        let events = [0x00, 0x90, key, 100, 0x60, 0x80, key, 0, 0x00, 0xFF, 0x2F, 0x00];
        f.extend_from_slice(b"MTrk");
        f.extend_from_slice(&(events.len() as u32).to_be_bytes());
        f.extend_from_slice(&events);
    }
    seeds.push(f);
    seeds
}

/// An accepted MIDI file must read into a valid project, and its export
/// read again must be a fixed point: exporting that and reading it gives
/// the same project.
fn check_midi(input: &[u8], render: bool) -> Result<Outcome, String> {
    let imp = match smf::read(input) {
        Ok(i) => i,
        Err(e) => {
            return Ok(Outcome { accepted: false, features: vec![hash_of(("error", message_shape(&e)))] });
        }
    };
    let p = &imp.project;
    if p.tracks.is_empty() || p.tracks.len() > MAX_TRACKS || p.song.is_empty() || p.song.len() > MAX_SONG {
        return Err(format!("{} tracks and {} song entries read", p.tracks.len(), p.song.len()));
    }
    match Project::from_text(&p.to_text()) {
        Ok(back) if back == *p => {}
        Ok(_) => return Err(format!("the project read does not save and load back equal:\n{}", p.to_text())),
        Err(e) => return Err(format!("the project read does not load back: {e}\n{}", p.to_text())),
    }
    let again = |p: &Project| smf::read(&smf::write(p, Source::Song, 1)?);
    // The import itself is the fixed point, not only a later reading.
    let second = again(p).map_err(|e| format!("its own export does not read back: {e}\n{}", p.to_text()))?;
    if second.project != *p || second.dropped != 0 {
        return Err(format!(
            "exporting and reading again changes the project:\n{}\nbecomes\n{}",
            p.to_text(),
            second.project.to_text()
        ));
    }
    if render {
        render_check(p, &vec![None; p.tracks.len()])?;
    }
    let features = vec![
        hash_of(("format", input.get(9).copied())),
        hash_of(("tracks", p.tracks.len().min(4))),
        hash_of(("drums", p.tracks.iter().any(|t| t.kind.is_drum()))),
        hash_of(("entries", p.song.len().min(3))),
        hash_of(("tempo points", p.has_tempo_points())),
        hash_of(("markers", p.markers.len().min(2))),
        hash_of(("meter", p.meters[0])),
        hash_of(("dropped", imp.dropped.min(2), imp.cut)),
    ];
    Ok(Outcome { accepted: true, features })
}

/// Zones over `sample` drawn from `seed`: parts of it, some past its end,
/// layered, taking turns in order or at random, sounding on release, and
/// looping in their own ways.
fn fuzz_zones(sample: Arc<sample::Sample>, seed: u64) -> SampleMap {
    let mut rng = Rng::new(seed | 1);
    let frames = sample.frames() as u32;
    SampleMap::new((0..8).map(|_| {
        let mut word = || rng.next_u64() as u32;
        let (a, b) = ((word() % 128) as u8, (word() % 128) as u8);
        let start = word() % frames.saturating_mul(2).max(1);
        let len = word() % 4;
        let place = Placement {
            keys: (a.min(b), a.max(b)),
            vels: (0, 127),
            root: (word() % 2 == 0).then_some((word() % 128) as u8),
            seq: (1 + (len % 2) as u8, 2),
            trigger: if word() % 3 == 0 { Trigger::Release } else { Trigger::Attack },
            tune: (word() % 9600) as f32 - 4800.0,
            gain_db: -((word() % 96) as f32),
            start,
            end: (len > 0).then(|| start + 1 + word() % frames.max(1)),
            rand: match word() % 3 {
                0 => (0.0, 1.0),
                1 => (0.0, 0.5),
                _ => (0.5, 1.0),
            },
            mode: {
                let (s, e) = (word() % frames.saturating_mul(2).max(1), word() % frames.saturating_mul(2).max(1));
                let points = (s < e && word() % 2 == 0).then_some((s, e));
                match word() % 5 {
                    0 => Mode::Track,
                    1 => Mode::NoLoop,
                    2 => Mode::OneShot,
                    3 => Mode::Continuous(points),
                    _ => Mode::Sustain(points),
                }
            },
        };
        (place, Arc::clone(&sample))
    }))
}

/// Plays `p` from its start and checks every output sample is finite.
fn render_check(p: &Project, samples: &[Option<Arc<SampleMap>>]) -> Result<(), String> {
    const BLOCK: usize = 1000;
    let mut engine = Engine::with_edits(48_000.0, &p.to_edits(), Arc::new(Shared::new()), None);
    for (track, s) in samples.iter().enumerate() {
        engine.set_samples(track, s.clone());
    }
    engine.handle(if p.song.is_empty() { Command::Play } else { Command::PlaySong { entry: 0 } });
    let mut buf = vec![0.0f32; 2 * BLOCK];
    for block in 0..RENDER_FRAMES / BLOCK {
        engine.process(&mut buf);
        if let Some(i) = buf.iter().position(|x| !x.is_finite()) {
            return Err(format!("the engine output {} at frame {}\n{}", buf[i], block * BLOCK + i / 2, p.to_text()));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------- WAV

const TAG_PCM: u16 = 1;
const TAG_FLOAT: u16 = 3;
const TAG_EXTENSIBLE: u16 = 0xfffe;

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut c = id.to_vec();
    c.extend_from_slice(&(body.len() as u32).to_le_bytes());
    c.extend_from_slice(body);
    if body.len() % 2 == 1 {
        c.push(0);
    }
    c
}

fn riff(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut f = b"RIFF".to_vec();
    f.extend_from_slice(&(4 + body.len() as u32).to_le_bytes());
    f.extend_from_slice(b"WAVE");
    f.extend_from_slice(&body);
    f
}

fn fmt_chunk(tag: u16, channels: u16, rate: u32, bits: u16, extensible: bool) -> Vec<u8> {
    let align = channels * bits.div_ceil(8);
    let mut b = Vec::new();
    b.extend_from_slice(&(if extensible { TAG_EXTENSIBLE } else { tag }).to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    b.extend_from_slice(&align.to_le_bytes());
    b.extend_from_slice(&bits.to_le_bytes());
    if extensible {
        b.extend_from_slice(&22u16.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes());
        // KSDATAFORMAT_SUBTYPE_PCM / _IEEE_FLOAT: the tag, then a fixed GUID tail.
        b.extend_from_slice(&tag.to_le_bytes());
        b.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71]);
    }
    chunk(b"fmt ", &b)
}

fn wav_seeds() -> Vec<Vec<u8>> {
    let sig: Vec<f32> = (0..64).map(|i| (i as f32 * 0.37).sin() * 0.9).collect();
    let mut seeds = Vec::new();
    for (channels, rate, format) in
        [(1, 44_100, SampleFormat::Pcm16), (2, 48_000, SampleFormat::Pcm24), (2, 96_000, SampleFormat::Float32)]
    {
        seeds.push(wav::encode(&sig, channels, rate, format, 1).expect("encodable").0);
    }
    let pcm8: Vec<u8> = sig.iter().map(|&x| (x * 127.0 + 128.0) as u8).collect();
    seeds.push(riff(&[fmt_chunk(TAG_PCM, 1, 8000, 8, false), chunk(b"data", &pcm8)]));
    let pcm32: Vec<u8> = sig.iter().flat_map(|&x| ((f64::from(x) * 2e9) as i32).to_le_bytes()).collect();
    seeds.push(riff(&[fmt_chunk(TAG_PCM, 2, 22_050, 32, false), chunk(b"data", &pcm32)]));
    let f64s: Vec<u8> = [0.5f64, -0.25, 1e300, -1e-300, 2.0, f64::NAN].iter().flat_map(|x| x.to_le_bytes()).collect();
    seeds.push(riff(&[fmt_chunk(TAG_FLOAT, 1, 32_000, 64, false), chunk(b"data", &f64s)]));
    // Finite but absurd float samples, which a broken or hostile file can hold.
    let wild: Vec<u8> = [1e30f32, -1e30, f32::MAX, f32::MIN, f32::NAN, f32::INFINITY, 1.5, -0.0, 1e-40]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    seeds.push(riff(&[fmt_chunk(TAG_FLOAT, 1, 48_000, 32, false), chunk(b"data", &wild)]));
    let pcm24: Vec<u8> = [0x7f_ffffi32, -0x80_0000, 0, 1].iter().flat_map(|x| x.to_le_bytes()[..3].to_vec()).collect();
    seeds.push(riff(&[fmt_chunk(TAG_PCM, 2, 44_100, 24, true), chunk(b"data", &pcm24)]));
    // An odd-length chunk with its pad byte, before the format; a mono
    // 24-bit file with an odd-length data chunk; data before fmt.
    seeds.push(riff(&[chunk(b"LIST", b"INFOx"), fmt_chunk(TAG_PCM, 1, 44_100, 24, false), chunk(b"data", &[1, 2, 3])]));
    seeds.push(riff(&[chunk(b"data", &pcm8), fmt_chunk(TAG_PCM, 2, 11_025, 8, false)]));
    let mut zero_size = riff(&[fmt_chunk(TAG_FLOAT, 2, 48_000, 32, true), chunk(b"data", &wild[..32])]);
    zero_size[4..8].copy_from_slice(&0u32.to_le_bytes());
    seeds.push(zero_size);
    seeds
}

/// Where each chunk starts, read like the parser does.
fn chunk_offsets(b: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut pos = 12usize;
    while pos + 8 <= b.len() && out.len() < 64 {
        out.push(pos);
        let len = u32::from_le_bytes([b[pos + 4], b[pos + 5], b[pos + 6], b[pos + 7]]) as usize;
        pos = pos.saturating_add(8).saturating_add(len).saturating_add(len & 1);
    }
    out
}

fn put(b: &mut [u8], at: usize, value: &[u8]) {
    for (k, &v) in value.iter().enumerate() {
        if let Some(x) = b.get_mut(at + k) {
            *x = v;
        }
    }
}

fn sfz_seeds() -> Vec<Vec<u8>> {
    [
        "<control> default_path=Piano/ note_offset=0\n<global> ampeg_release=0.3\n<group> lovel=1 hivel=64 seq_length=2\n<region> sample=C4 soft.wav key=60 seq_position=1\n<region> sample=C4 soft 2.wav key=c4 seq_position=2\n<group> lovel=65\n<region> sample=C4 loud.wav lokey=58 hikey=61 pitch_keycenter=60 tune=-10 transpose=1\n",
        "<region> sample=a.wav loop_mode=loop_sustain loop_start=100 loop_end=199 offset=10 end=999\n<region> sample=b.wav loopmode=one_shot trigger=release lorand=0.5 hirand=1\n<region> sample=c.wav loop_mode=loop_continuous amplitude=50 volume=-6\n<region> sample=d.wav loop_mode=no_loop pitch_keycenter=sample\n",
        "// comment\n#define $KEY 48 /* block\ncomment */\n<global> sw_lokey=24 sw_hikey=25 sw_default=25\n<group> sw_last=24 <region> sample=legato.wav lokey=$KEY\n<group> sw_last=25 <region> sample=staccato.wav\n#include \"inc.sfz\"\n<curve> v000=0\n<region> sample=*sine\n<region> sample=e.wav cutoff=500 trigger=first\n",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect()
}

/// Opcodes, headers and values the SFZ mutator inserts.
const SFZ_TOKENS: [&str; 40] = [
    "<region>",
    "<group>",
    "<global>",
    "<master>",
    "<control>",
    "<curve>",
    "sample=x y.wav",
    "sample=*saw",
    "key=c#4",
    "lokey=-1",
    "hikey=127",
    "hikey=g9",
    "pitch_keycenter=sample",
    "lovel=0",
    "hivel=127",
    "seq_length=100",
    "seq_position=101",
    "lorand=0.999",
    "hirand=0",
    "trigger=release",
    "trigger=legato",
    "tune=99999",
    "transpose=-48",
    "volume=-1e9",
    "amplitude=0",
    "offset=4294967295",
    "end=-1",
    "end=0",
    "loop_mode=loop_sustain",
    "loop_mode=one_shot",
    "loop_start=5",
    "loop_end=4",
    "ampeg_sustain=1e30",
    "default_path=..\\",
    "note_offset=127",
    "octave_offset=-11",
    "#define $X key=",
    "$X60",
    "#include \"inc.sfz\"",
    "#include \"self.sfz\"",
];

fn mutate_sfz(rng: &mut Rng, b: &mut Vec<u8>, corpus: &[Vec<u8>]) {
    if one_in(rng, 2) {
        mutate_bytes(rng, b, corpus);
        return;
    }
    let token = SFZ_TOKENS[below(rng, SFZ_TOKENS.len())];
    let sep = [" ", "\n", ""][below(rng, 3)];
    let i = below(rng, b.len() + 1);
    b.splice(i..i, format!("{sep}{token} ").into_bytes());
}

/// `sfz`: the reader's result holds, repeats, saves and plays.
fn check_sfz(input: &[u8], render: bool) -> Result<Outcome, String> {
    check_sfz_from(input, render, None)
}

/// [`check_sfz`], with includes read from folder `dir` as the editor
/// reads them, or else from two made up for fuzzing.
fn check_sfz_from(input: &[u8], render: bool, dir: Option<&Path>) -> Result<Outcome, String> {
    let text = crate::sfz::decode(input.to_vec());
    // Each file is read once, so both readings below see the same includes
    // even if one changes on disk between them.
    let files = std::cell::RefCell::new(std::collections::HashMap::new());
    let include = |name: &str| {
        if let Some(read) = files.borrow().get(name) {
            return Clone::clone(read);
        }
        let read = match (dir, name) {
            (Some(dir), _) => crate::sfz::read_include(dir, name),
            (None, "inc.sfz") => Ok("<region> sample=inc.wav key=60 loop_mode=loop_continuous".to_string()),
            (None, "self.sfz") => Ok(text.to_string()),
            _ => Err("no such file".to_string()),
        };
        files.borrow_mut().insert(name.to_string(), read.clone());
        read
    };
    let read = crate::sfz::parse(&text, include);
    if read != crate::sfz::parse(&text, include) {
        return Err("the same text read twice differs".into());
    }
    let inst = match read {
        Err(e) if e.is_empty() => return Err("an empty error".into()),
        Err(e) => return Ok(Outcome { accepted: false, features: vec![hash_of(("sfz error", message_shape(&e)))] }),
        Ok(i) => i,
    };
    if inst.regions.is_empty() || inst.regions.len() > crate::instrument::zone::MAX_ZONES {
        return Err(format!("{} regions", inst.regions.len()));
    }
    let file = crate::sfz::FileInfo { frames: 4000, loop_points: Some((1000, 3000)), unity_note: Some(50) };
    // What is saved and played: each region as it settles against the file.
    let mut places = Vec::with_capacity(inst.regions.len());
    for r in &inst.regions {
        r.place.check().map_err(|e| format!("a region that cannot play: {e}"))?;
        match r.resolve(&file) {
            Ok(place) => {
                place.check().map_err(|e| format!("a resolved region that cannot play: {e}"))?;
                places.push(place);
            }
            Err(_) if u64::from(r.place.start) >= file.frames => {}
            Err(e) => return Err(format!("a region inside its file not resolved: {e}")),
        }
        if r.path.is_empty() || r.path.len() > sample::MAX_PATH_BYTES {
            return Err(format!("a path of {} bytes", r.path.len()));
        }
    }
    if inst.notes.iter().any(|n| n.is_empty() || n.contains('\n')) {
        return Err(format!("a note not on one line: {:?}", inst.notes));
    }
    let mut p = Project::new();
    p.apply(Edit::AddTrack(InstrumentKind::Sampler)).map_err(|e| e.to_string())?;
    p.tracks[0].zones = places.iter().map(|&place| project::ZoneData { place, path: "a.wav".into() }).collect();
    let back = Project::from_text(&p.to_text()).map_err(|e| format!("its zones do not load back: {e}"))?;
    if back != p {
        return Err("its zones load back different".into());
    }
    if render {
        let s = Arc::new(
            sample::Sample::from_mono(&[0.25; 4000], 48_000).map_err(|e| e.to_string())?.with_loop(Some((1000, 3000))),
        );
        let map = Arc::new(SampleMap::new(places.iter().map(|&p| (p, Arc::clone(&s)))));
        let mut sampler = crate::instrument::Sampler::new(48_000.0);
        drop(sampler.set_samples(Some(Arc::clone(&map))));
        let mut buf = vec![0.0f32; 512];
        for p in places.iter().take(32) {
            let id = sampler.note_on(p.keys.0, p.vels.1);
            sampler.render(&mut buf);
            sampler.note_off(id);
            sampler.render(&mut buf);
        }
        if buf.iter().any(|x| !x.is_finite()) {
            return Err("a non-finite sample".into());
        }
    }
    let modes: Vec<u64> = inst
        .regions
        .iter()
        .zip(&places)
        .map(|(r, p)| {
            hash_of((
                format!("{:?}", r.place.mode).len(),
                format!("{:?}", p.mode).len(),
                r.place.trigger == Trigger::Release,
            ))
        })
        .collect();
    let mut features = vec![hash_of(("sfz", inst.regions.len().min(4), inst.notes.len().min(4)))];
    features.extend(modes);
    features.extend(inst.notes.iter().map(|n| hash_of(("note", message_shape(n.split(':').next().unwrap_or(n))))));
    Ok(Outcome { accepted: true, features })
}

fn mutate_wav(rng: &mut Rng, b: &mut Vec<u8>, corpus: &[Vec<u8>]) {
    if one_in(rng, 3) {
        mutate_bytes(rng, b, corpus);
        return;
    }
    let chunks = chunk_offsets(b);
    let interesting = INTERESTING[below(rng, INTERESTING.len())];
    match below(rng, 5) {
        0 if !chunks.is_empty() => {
            let at = chunks[below(rng, chunks.len())];
            let len = u32::from_le_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]);
            let file = b.len() as u32;
            let v =
                [interesting, len.wrapping_add(1), len.wrapping_sub(1), len.wrapping_mul(2), file, 0][below(rng, 6)];
            put(b, at + 4, &v.to_le_bytes());
        }
        1 => {
            let Some(&at) = chunks.iter().find(|&&at| &b[at..at + 4] == b"fmt ") else { return };
            let body = at + 8;
            // tag, channels, rate, byte rate, block align, bits, cbSize,
            // valid bits, sub-format tag; with their widths.
            let (offset, width) =
                [(0, 2), (2, 2), (4, 4), (8, 4), (12, 2), (14, 2), (16, 2), (18, 2), (24, 2)][below(rng, 9)];
            let v = match below(rng, 3) {
                0 => [TAG_PCM, TAG_FLOAT, TAG_EXTENSIBLE, 2, 0][below(rng, 5)].into(),
                1 => [8u32, 16, 24, 32, 64, 12, 0][below(rng, 7)],
                _ => interesting,
            };
            put(b, body + offset, &v.to_le_bytes()[..width]);
        }
        2 => {
            let ids: [&[u8; 4]; 6] = [b"LIST", b"fact", b"JUNK", b"fmt ", b"data", b"bext"];
            let body: Vec<u8> = (0..below(rng, 40)).map(|_| rng.next_u64() as u8).collect();
            let c = chunk(ids[below(rng, ids.len())], &body);
            let at = chunks.get(below(rng, chunks.len() + 1)).copied().unwrap_or(b.len().min(12));
            b.splice(at..at, c);
        }
        3 if chunks.len() > 1 => {
            let i = below(rng, chunks.len());
            let end = chunks.get(i + 1).copied().unwrap_or(b.len()).min(b.len());
            b.drain(chunks[i]..end);
        }
        4 => put(b, 4, &interesting.to_le_bytes()),
        _ => {}
    }
}

/// The wavetable `audio` makes: as many frames as it says it will hold,
/// and no read of it, at any pitch or position, past full scale.
fn check_table(audio: &[f32]) -> Result<(), String> {
    let table = Wavetable::from_audio(audio);
    let frames = table.as_ref().map_or(0, Wavetable::frames);
    if frames != Wavetable::frames_from(audio.len()) {
        return Err(format!("a table of {frames} frames from {} samples", audio.len()));
    }
    let Some(t) = table else { return Ok(()) };
    for inc in [0.0, 1e-4, 0.003, 0.05, 0.2, 0.45] {
        let mip = Mip::for_inc(inc);
        for k in 0..97 {
            let (phase, pos) = (f64::from(k) / 97.0, (k % 13) as f32 / 12.0);
            let y = t.read(phase, pos, &mip);
            if y.is_nan() || y.abs() > 1.0 {
                return Err(format!("the table reads {y} at phase {phase}, position {pos}, step {inc}"));
            }
        }
    }
    Ok(())
}

/// A sampler track that plays the sample at the extremes of pitch.
fn sampler_project(heavy: bool, choices: u64) -> Project {
    extremes_project(InstrumentKind::Sampler, heavy, choices)
}

/// A synth track whose oscillators both play its file's wavetable, at the
/// extremes of pitch.
fn table_project(heavy: bool, choices: u64) -> Project {
    let mut p = extremes_project(InstrumentKind::Synth, heavy, choices);
    let specs = InstrumentKind::Synth.params();
    for (id, value) in [("osc1_wave", 4.0), ("osc2_wave", 4.0), ("wavetable", 4.0)] {
        let index = specs.iter().position(|s| s.id == id).expect("a synth parameter") as u8;
        p.apply(Edit::SetParam { track: 0, index, value }).expect("a synth parameter");
    }
    p
}

/// A `kind` track playing notes at the extremes of pitch; `heavy`, with
/// its parameters at extremes chosen by `choices`, and the strip and buses
/// driven hard.
fn extremes_project(kind: InstrumentKind, heavy: bool, choices: u64) -> Project {
    let mut p = Project::new();
    let set = |p: &mut Project, edit: Edit| {
        p.apply(edit).unwrap_or_else(|e| panic!("{edit:?}: {e}"));
    };
    set(&mut p, Edit::AddTrack(kind));
    for (i, (note, ratchet)) in [(60, 1), (0, 1), (127, 1), (72, 4), (36, 3)].into_iter().enumerate() {
        let step = Step { ratchet, ..Step::new(note, 127, 2) };
        set(&mut p, Edit::SetStep { track: 0, pattern: 0, step: 3 * i as u8, value: Some(step) });
    }
    if heavy {
        let n = kind.params().len();
        // Every instrument parameter at its minimum, maximum or default.
        for i in 0..n {
            let spec = &kind.params()[i];
            let value = [spec.min, spec.max, spec.default][((choices >> (2 * i % 64)) % 3) as usize];
            set(&mut p, Edit::SetParam { track: 0, index: i as u8, value });
        }
        let strip = |i: usize| track_param(kind, n + i).expect("a strip parameter");
        for (i, value) in [
            (sp::COMP_THRESHOLD, strip(sp::COMP_THRESHOLD).min),
            (sp::COMP_RATIO, strip(sp::COMP_RATIO).max),
            (sp::COMP_MAKEUP, strip(sp::COMP_MAKEUP).max),
            (sp::DRIVE, strip(sp::DRIVE).max),
            (sp::LOW_GAIN, strip(sp::LOW_GAIN).max),
            (sp::COUNT + send::DELAY, 0.0),
            (sp::COUNT + send::REVERB, 0.0),
            (sp::COUNT + send::CHORUS, 0.0),
        ] {
            set(&mut p, Edit::SetParam { track: 0, index: (n + i) as u8, value });
        }
        for (i, value) in [
            (mp::DELAY_FEEDBACK, MIX_PARAMS[mp::DELAY_FEEDBACK].max),
            (mp::REVERB_DECAY, MIX_PARAMS[mp::REVERB_DECAY].max),
            (mp::LIMITER, MIX_PARAMS[mp::LIMITER].max),
        ] {
            set(&mut p, Edit::SetMixParam { index: i as u8, value });
        }
    }
    p
}

fn check_wav(input: &[u8], render: bool) -> Result<Outcome, String> {
    let header = wav::read_info(&mut Cursor::new(input));
    let (info, d) = match (header, wav::decode(input)) {
        (Err(a), Err(b)) => {
            if a != b {
                return Err(format!("the header reader says '{a}', the decoder '{b}'"));
            }
            return Ok(Outcome { accepted: false, features: vec![hash_of(("error", message_shape(&a.to_string())))] });
        }
        (Ok(info), Ok(d)) => (info, d),
        (Ok(info), Err(e)) => return Err(format!("the header {info:?} reads, but the audio does not: {e}")),
        (Err(e), Ok(_)) => return Err(format!("the decoder accepts a file whose header fails: {e}")),
    };
    let ch = usize::from(info.channels);
    if (d.sample_rate, d.channels, d.bits, d.is_float) != (info.sample_rate, info.channels, info.bits, info.is_float) {
        return Err(format!("the decoder and the header reader disagree on the format: {info:?}"));
    }
    if d.samples.len() as u64 != info.frames * ch as u64 {
        return Err(format!("{} samples decoded from {info:?}", d.samples.len()));
    }
    let end = info.data_offset + info.frames * u64::from(info.bits.div_ceil(8)) * ch as u64;
    if end > input.len() as u64 {
        return Err(format!("the audio of {info:?} ends at byte {end}, past the file's {}", input.len()));
    }
    if !info.is_float {
        // Found by `tinvo fuzz wav`: 32-bit samples near full scale round
        // up to exactly 1.0, since `f32` has 24 bits of precision.
        let top = if info.bits == 32 { 1.0 } else { 1.0 - f32::EPSILON / 2.0 };
        if let Some(x) = d.samples.iter().find(|x| !(-1.0..=top).contains(*x)) {
            return Err(format!("integer audio decoded to {x}"));
        }
    }
    let mut streamed = Vec::new();
    wav::read_samples(&mut Cursor::new(input), &info, |b| streamed.extend_from_slice(b))
        .map_err(|e| format!("reading block by block fails: {e}"))?;
    if !same_bits(&streamed, &d.samples) {
        return Err("reading block by block gives different samples".into());
    }
    // Wider frames than a float file can describe are refused, rightly.
    if let Ok((bytes, _)) = wav::encode(&d.samples, info.channels, info.sample_rate, SampleFormat::Float32, 0) {
        let back = wav::decode(&bytes).map_err(|e| format!("the re-encoded file does not decode: {e}"))?;
        let finite: Vec<f32> = d.samples.iter().map(|&x| if x.is_finite() { x } else { 0.0 }).collect();
        if (back.channels, back.sample_rate) != (info.channels, info.sample_rate) || !same_bits(&back.samples, &finite)
        {
            return Err("re-encoding as float does not give the samples back".into());
        }
    }
    let loaded = match sample::read(&mut Cursor::new(input)) {
        Ok(_) if info.frames == 0 => return Err("the sample loader accepts a file without audio".into()),
        Ok(s) => {
            let gain = 1.0 / ch as f32;
            let mono: Vec<f32> =
                d.samples.chunks_exact(ch).map(|f| sample::clean(f.iter().sum::<f32>() * gain)).collect();
            if (s.sample_rate, s.source_channels) != (info.sample_rate, info.channels) || !same_bits(s.audio(), &mono) {
                return Err("the sample loader's mixdown differs from the decoded audio".into());
            }
            Some(Arc::new(s))
        }
        Err(_)
            if info.frames == 0
                || info.frames > sample::MAX_FRAMES as u64
                || info.frames.saturating_mul(u64::from(info.channels)) > sample::MAX_VALUES =>
        {
            None
        }
        Err(e) => return Err(format!("the sample loader refuses a file that decodes: {e}")),
    };
    if let Some(s) = &loaded {
        check_slices(s, hash_of(input))?;
        check_table(s.audio())?;
    }
    // Accepted only where the sample loader takes it, as the editor would.
    let accepted = loaded.is_some();
    if render {
        if let Some(s) = loaded {
            let single = Arc::new(SampleMap::single(s.clone()));
            render_check(&sampler_project(false, 0), &[Some(single.clone())])?;
            render_check(&sampler_project(true, hash_of(input)), &[Some(single)])?;
            render_check(
                &sampler_project(true, hash_of(input)),
                &[Some(Arc::new(fuzz_zones(s.clone(), hash_of(input))))],
            )?;
            {
                let map = Some(Arc::new(SampleMap::wavetable(s.wavetable())));
                render_check(&table_project(false, 0), std::slice::from_ref(&map))?;
                render_check(&table_project(true, hash_of(input)), &[map])?;
            }
        }
    }
    let chunks = chunk_offsets(input);
    let mut features = vec![
        hash_of(("format", info.bits, info.is_float)),
        hash_of(("channels", ch.min(3))),
        hash_of(("frames", info.frames.min(2))),
        hash_of(("chunks", chunks.len().min(4))),
    ];
    for &at in &chunks {
        let id = &input[at..at + 4];
        let known = [&b"fmt "[..], b"data", b"fact", b"LIST"].contains(&id);
        features.push(hash_of(("chunk", if known { id } else { b"?" })));
    }
    Ok(Outcome { accepted, features })
}

/// The slicer on a sample, both ways, over a part of it the input picks:
/// the same each time, starting at the part's start and on in order inside
/// it, at most so many, and each slice a zone that can play.
fn check_slices(s: &sample::Sample, seed: u64) -> Result<(), String> {
    use crate::slice::{How, MAX_SLICES};
    let frames = s.frames();
    let from = if seed % 4 == 0 { (seed >> 8) as usize % frames } else { 0 };
    let to = if seed % 3 == 0 { from + (seed >> 24) as usize % (frames - from) + 1 } else { frames };
    let ways = [How::Transients(((seed >> 40) % 101) as u8), How::Parts(2 + (seed >> 48) as usize % (MAX_SLICES - 1))];
    for how in ways {
        let starts = match crate::slice::starts(s.audio(), s.sample_rate, from, to, how) {
            Ok(v) => v,
            Err(_) if matches!(how, How::Parts(n) if to - from < n) => continue,
            Err(e) => return Err(format!("{how:?} of frames {from} to {to} fails: {e}")),
        };
        if crate::slice::starts(s.audio(), s.sample_rate, from, to, how).as_ref() != Ok(&starts) {
            return Err(format!("{how:?} slices differently twice"));
        }
        if starts.first() != Some(&from)
            || starts.len() > MAX_SLICES
            || starts.windows(2).any(|w| w[0] >= w[1])
            || starts.last().is_some_and(|&l| l >= to)
            || matches!(how, How::Parts(n) if starts.len() != n)
            || matches!(how, How::Transients(_) if starts.len() > 1
                && (starts.windows(2).any(|w| w[1] - w[0] < crate::slice::min_gap(s.sample_rate))
                    || to - starts[starts.len() - 1] < crate::slice::min_gap(s.sample_rate)))
        {
            return Err(format!("{how:?} of frames {from} to {to} gives {starts:?}"));
        }
        for p in crate::slice::placements(&starts, to) {
            p.check().map_err(|e| format!("a slice that cannot play: {e}"))?;
        }
    }
    Ok(())
}

// ------------------------------------------------------------------ edits

/// Reads an edit script; past its end every byte is zero.
struct Script<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Script<'_> {
    fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    fn done(&self) -> bool {
        self.at >= self.bytes.len()
    }

    fn below(&mut self, n: usize) -> usize {
        usize::from(self.byte()) % n
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes([self.byte(), self.byte()])
    }

    fn f32(&mut self) -> f32 {
        const ODD: [f32; 16] = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            0.5,
            f32::MIN_POSITIVE,
            1e-45,
            f32::MAX,
            f32::MIN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
            20.0,
            300.0,
            -60.0,
            1e9,
        ];
        match self.below(4) {
            0 => ODD[self.below(ODD.len())],
            1 => f32::from_le_bytes([self.byte(), self.byte(), self.byte(), self.byte()]),
            _ => (f32::from(self.byte()) - 128.0) * 0.75,
        }
    }

    /// A value for a parameter: mostly in its range, sometimes anything.
    fn value(&mut self, spec: Option<&crate::instrument::ParamSpec>) -> f32 {
        let Some(s) = spec else { return self.f32() };
        match self.below(5) {
            0 => self.f32(),
            1 => s.min,
            2 => s.max,
            3 => s.default,
            _ => s.min + (s.max - s.min) * f32::from(self.byte()) / 255.0,
        }
    }

    fn text(&mut self) -> String {
        const PALETTE: [&str; 16] =
            [" ", "\t", "\n", "\r", "\u{0}", "\u{a0}", "\u{2028}", "\u{85}", "é", "🎹", "#", "/", "\\", ".", "a", "Z"];
        (0..self.below(40)).map(|_| PALETTE[self.below(PALETTE.len())]).collect()
    }

    fn kind(&mut self) -> InstrumentKind {
        InstrumentKind::ALL[self.below(InstrumentKind::ALL.len())]
    }

    fn step(&mut self) -> Option<Step> {
        if self.below(5) == 0 {
            return None;
        }
        Some(Step {
            note: self.byte(),
            velocity: self.byte(),
            length: self.byte(),
            chance: self.byte(),
            ratchet: self.byte() % 10,
            offset: self.byte() as i8,
            chord: [self.byte() % 40, self.byte() % 40, self.byte() % 40],
        })
    }
}

/// What a script does next.
enum Action {
    Edit(Edit),
    Name(usize, String),
    GroupName(usize, String),
    Sample(usize, String),
    Marker(u16, String),
    Scale(Option<Scale>),
}

fn next_action(s: &mut Script, p: &Project) -> Action {
    let track = s.below(MAX_TRACKS + 2) as u8;
    let pattern = s.below(MAX_PATTERNS + 1) as u8;
    let step = s.below(MAX_STEPS + 2) as u8;
    let entry = s.u16() % (MAX_SONG as u16 + 2);
    let group = s.below(MAX_GROUPS + 1) as u8;
    let kind_of = |t: u8| p.tracks.get(usize::from(t)).map(|t| t.kind);
    let edit = match s.below(29) {
        28 => return Action::Scale(Scale::new(s.byte() % 13, s.byte() % (CHROMATIC + 1))),
        26 | 27 => {
            let chain = match s.below(4) {
                0 => ChainId::Master,
                1 => ChainId::Group(group),
                _ => ChainId::Track(track),
            };
            let slot = s.below(MAX_SLOTS + 1) as u8;
            let held = p.chain(chain).ok().and_then(|c| c.get(usize::from(slot)).cloned().flatten());
            let kind = EffectKind::ALL[s.below(EffectKind::ALL.len())];
            let index = s.below(MAX_INSERT_PARAMS + 1) as u8;
            match s.below(5) {
                0 | 1 => Edit::SetSlot { chain, slot, kind: (s.below(4) != 0).then_some(kind) },
                2 => Edit::SwapSlots { chain, a: slot, b: s.below(MAX_SLOTS + 1) as u8 },
                3 => {
                    // Mostly the kind the slot holds, so lanes take.
                    let kind = held.filter(|_| s.below(4) != 0).map_or(kind, |d| d.kind);
                    let target = match chain {
                        ChainId::Master => LaneTarget::MasterSlot { slot, kind, index },
                        ChainId::Group(group) => LaneTarget::GroupSlot { group, slot, kind, index },
                        ChainId::Track(_) => LaneTarget::Slot { slot, kind, index },
                    };
                    Edit::SetLane { track, lane: s.below(6) as u8, target: Some(target), ramp: s.byte() & 1 == 1 }
                }
                _ => {
                    let spec = held.and_then(|d| d.kind.params().get(usize::from(index)));
                    Edit::SetSlotParam { chain, slot, index, value: s.value(spec) }
                }
            }
        }
        0 => Edit::SetTempo(s.f32()),
        1 if s.byte() & 1 == 0 => Edit::SetPatternLength { pattern, len: s.below(MAX_STEPS + 2) as u8 },
        1 if s.byte() & 1 == 0 => {
            Edit::SetPatternDivision { pattern, division: Division::ALL[s.below(Division::ALL.len())] }
        }
        1 => {
            let meter = Meter::new(s.byte() % 18, 1 << s.below(6)).unwrap_or_default();
            Edit::SetPatternMeter { pattern, meter }
        }
        2 => Edit::SetMasterGain(s.f32()),
        3 => Edit::SetSwing(s.f32()),
        4 => Edit::AddTrack(s.kind()),
        5 => Edit::InsertTrack { index: s.below(MAX_TRACKS + 2) as u8, kind: s.kind() },
        6 => Edit::RemoveTrack(track),
        7..=9 => Edit::SetStep { track, pattern, step, value: s.step() },
        10 => Edit::InsertSongEntry { index: entry, pattern },
        11 => Edit::RemoveSongEntry(entry),
        12 => Edit::SetSongEntry { index: entry, pattern },
        13 if s.byte() < 64 => {
            if s.byte() & 1 == 0 {
                Edit::SetTempoRamp(s.byte() & 1 == 1)
            } else {
                Edit::SetTempoPoint { index: entry, bpm: (s.byte() & 3 != 0).then(|| s.f32()) }
            }
        }
        13 => Edit::SetLoop(if s.below(4) == 0 { None } else { Some((entry, s.u16() % (MAX_SONG as u16 + 2))) }),
        14 => {
            let target = match s.below(5) {
                0 => None,
                1 => Some(LaneTarget::Mix(s.below(MIX_PARAMS.len() + 1) as u8)),
                2 => Some(LaneTarget::Group { group, index: s.below(GROUP_PARAMS + 3) as u8 }),
                // Volume and pan, the track's parameters, and one past them.
                _ => Some(LaneTarget::Track(s.below(kind_of(track).map_or(48, |k| track_param_count(k) + 3)) as u8)),
            };
            Edit::SetLane { track, lane: s.below(6) as u8, target, ramp: s.byte() & 1 == 1 }
        }
        15 => {
            let lane = s.below(6) as u8;
            let spec = kind_of(track)
                .zip(p.tracks.get(usize::from(track)).and_then(|t| t.lanes.get(usize::from(lane))?.target))
                .and_then(|(k, x)| x.spec(k));
            let value = if s.below(4) == 0 { None } else { Some(s.value(spec)) };
            Edit::SetPoint { track, lane, pattern, step, value }
        }
        16 => {
            let index = s.below(kind_of(track).map_or(48, |k| track_param_count(k) + 1)) as u8;
            let spec = kind_of(track).and_then(|k| track_param(k, usize::from(index)));
            Edit::SetParam { track, index, value: s.value(spec) }
        }
        17 => match s.below(6) {
            0 => Edit::SetGain { track, db: s.f32() },
            1 => Edit::SetPan { track, pan: s.f32() },
            2 => Edit::SetMute { track, mute: s.byte() & 1 == 1 },
            3 => Edit::SetChannel { track, channel: Some(s.byte()).filter(|&c| c < 20) },
            4 => Edit::SetMidiOut { track, on: s.byte() & 1 == 1 },
            _ => Edit::SetSolo { track, solo: s.byte() & 1 == 1 },
        },
        18 => {
            let index = s.below(MIX_PARAMS.len() + 2) as u8;
            Edit::SetMixParam { index, value: s.value(MIX_PARAMS.get(usize::from(index))) }
        }
        19 | 20 => {
            let part = match s.below(4) {
                0 => Part::Follow,
                1 => Part::Rest,
                _ => Part::Pattern(pattern),
            };
            // Mostly entries in the song, so parts pile up and edits move them.
            Edit::SetPart { track, index: entry % (p.song.len() as u16 + 1), part }
        }
        21 => {
            let t = usize::from(track);
            return match s.below(3) {
                0 => Action::Name(t, s.text()),
                1 => Action::GroupName(usize::from(group), s.text()),
                _ => Action::Sample(t, s.text()),
            };
        }
        22 | 23 => match s.below(8) {
            0 => Edit::InsertGroup(s.below(MAX_GROUPS + 2) as u8),
            1 => Edit::RemoveGroup(group),
            2 => Edit::SetGroupGain { group, db: s.f32() },
            3 => Edit::SetGroupPan { group, pan: s.f32() },
            4 => Edit::SetGroupMute { group, mute: s.byte() & 1 == 1 },
            5 => {
                let index = s.below(GROUP_PARAMS + 2) as u8;
                Edit::SetGroupParam { group, index, value: s.value(group_param(usize::from(index))) }
            }
            // Mostly onto a group, so groups fill up.
            _ => Edit::SetTrackGroup { track, group: (s.below(4) != 0).then_some(group) },
        },
        // Mostly entries in the song, so markers pile up and edits move them.
        _ => return Action::Marker(entry % (p.song.len() as u16 + 1), s.text()),
    };
    Action::Edit(edit)
}

fn edit_seeds() -> Vec<Vec<u8>> {
    let mut rng = Rng::new(0x5eed);
    let mut seeds: Vec<Vec<u8>> = (0..8).map(|n| (0..32 << (n % 4)).map(|_| rng.next_u64() as u8).collect()).collect();
    // One of each instrument, then a run of steps, lanes and points on them.
    let mut tracks = Vec::new();
    for k in 0..InstrumentKind::ALL.len() as u8 {
        tracks.extend_from_slice(&[0, 0, 0, 0, 0, 4, k]);
    }
    for i in 0..48u8 {
        tracks.extend_from_slice(&[i % 7, i % 3, i, 0, 0, [7, 14, 15, 16][usize::from(i % 4)], 1, 60 + i, 100, 2]);
    }
    seeds.push(tracks);
    seeds
}

fn check_edits(input: &[u8], render: bool) -> Result<Outcome, String> {
    let mut s = Script { bytes: input, at: 0 };
    let mut p = Project::new();
    let mut features = BTreeSet::new();
    for _ in 0..MAX_EDITS {
        if s.done() {
            break;
        }
        match next_action(&mut s, &p) {
            Action::Edit(edit) => {
                let before = p.clone();
                let inverse = before.inverse(&edit);
                let applied = p.apply(edit);
                let kind = std::mem::discriminant(&edit);
                features.insert(hash_of((kind, applied.is_ok(), p.tracks.len().min(MAX_TRACKS), p.groups.len())));
                match (inverse, applied) {
                    (Ok(inverse), Ok(_)) => {
                        let mut undone = p.clone();
                        for e in &inverse {
                            undone.apply(*e).map_err(|err| format!("undoing {edit:?} with {e:?} fails: {err}"))?;
                        }
                        if without_meta(&undone) != without_meta(&before) {
                            return Err(format!("undoing {edit:?} with {inverse:?} does not restore the project"));
                        }
                        // Only removing a song entry may lose a marker; the
                        // others move or keep every one.
                        let lost = before.markers.len() - p.markers.len();
                        if lost > usize::from(matches!(edit, Edit::RemoveSongEntry(_))) {
                            return Err(format!("{edit:?} lost {lost} markers"));
                        }
                        check_markers(&p)?;
                        check_parts(&p)?;
                        check_controls(&p)?;
                    }
                    (Err(_), Err(_)) => {
                        if p != before {
                            return Err(format!("the rejected edit {edit:?} changed the project"));
                        }
                    }
                    (inverse, applied) => {
                        return Err(format!(
                            "for {edit:?} the inverse gives {inverse:?} but applying gives {applied:?}"
                        ));
                    }
                }
            }
            // The editor stores names and paths only through these rules.
            Action::Name(t, name) => {
                if let Some(t) = p.tracks.get_mut(t) {
                    t.name = sanitize_name(&name);
                }
            }
            Action::GroupName(g, name) => {
                if let Some(g) = p.groups.get_mut(g) {
                    g.name = sanitize_group_name(&name);
                }
            }
            Action::Sample(t, path) => {
                // A synth's file is its wavetable: no zones.
                if let Some(t) = p.tracks.get_mut(t).filter(|t| t.kind == InstrumentKind::Synth) {
                    if !path.is_empty() && sample::unstorable(&path).is_none() {
                        t.sample = Some(path.clone());
                    }
                }
                if let Some(t) = p.tracks.get_mut(t).filter(|t| t.kind == InstrumentKind::Sampler) {
                    if !path.is_empty() && sample::unstorable(&path).is_none() {
                        // A zone of the same file, placed by the path's length.
                        let n = path.len();
                        let place = Placement {
                            keys: (0, (n % 128) as u8),
                            root: (n % 3 > 0).then_some((n % 128) as u8),
                            seq: (1, 1 + (n % 4) as u8),
                            trigger: if n % 2 == 0 { Trigger::Attack } else { Trigger::Release },
                            tune: n as f32 * 0.5,
                            end: (n % 5 > 0).then_some(n as u32),
                            ..Placement::WHOLE
                        };
                        t.zones = vec![project::ZoneData { place, path: path.clone() }].into();
                        t.sample = Some(path);
                    }
                }
            }
            Action::Marker(entry, name) => {
                let before = p.clone();
                let set = p.set_marker(entry, &name);
                features.insert(hash_of(("marker", set.is_ok(), p.markers.len().min(8))));
                if set.is_err() && p != before {
                    return Err(format!("the refused marker {name:?} on {entry} changed the project"));
                }
                check_markers(&p)?;
            }
            Action::Scale(scale) => {
                p.scale = scale;
                features.insert(hash_of(("scale", scale.is_some())));
            }
        }
    }
    check_project_invariants(&p, render)?;
    Ok(Outcome { accepted: true, features: features.into_iter().collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_seed_is_accepted() {
        for target in Target::ALL {
            for (i, seed) in target.seeds().iter().enumerate() {
                assert_eq!(check(target, seed, true), Ok(true), "{} seed {i}", target.id());
            }
        }
    }

    #[test]
    fn a_check_refuses_what_the_readers_refuse() {
        // A project that is not UTF-8 text does not load, whatever it says.
        let mut p = Project::new();
        p.apply(Edit::AddTrack(crate::instrument::InstrumentKind::Synth)).unwrap();
        p.tracks[0].name = "café".into();
        let text = p.to_text().into_bytes();
        assert_eq!(check(Target::Project, &text, false), Ok(true));
        let at = text.windows(2).position(|w| w == "é".as_bytes()).unwrap();
        let latin1 = [&text[..at], b"\xe9", &text[at + 2..]].concat();
        assert_eq!(check(Target::Project, &latin1, false), Ok(false));
        // An SFZ file reads its bytes as the editor does: Latin-1 where they
        // are not UTF-8.
        assert_eq!(crate::sfz::decode(b"sample=caf\xe9.wav".to_vec()), "sample=café.wav");
        assert_eq!(crate::sfz::decode("\u{feff}sample=café.wav".into()), "sample=café.wav");
        // And `--check` reads no more of a file than its reader would.
        assert_eq!(Target::Midi.file_limit(), smf::MAX_FILE_BYTES);
        assert_eq!(Target::Sfz.file_limit(), crate::sfz::MAX_SFZ_BYTES as u64);
        assert_eq!(Target::Project.file_limit(), crate::project::MAX_FILE_BYTES);
    }

    #[test]
    fn check_path_reads_a_file_as_its_reader_does() {
        let dir = std::env::temp_dir().join(format!("tinvo-fuzz-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A MIDI file larger than the MIDI reader takes is refused unread.
        let midi = dir.join("padded.mid");
        let mut bytes = midi_seeds()[0].clone();
        bytes.extend_from_slice(b"XFIL");
        let pad = smf::MAX_FILE_BYTES as u32;
        bytes.extend_from_slice(&pad.to_be_bytes());
        bytes.resize(bytes.len() + pad as usize, 0);
        std::fs::write(&midi, &bytes).unwrap();
        assert!(
            matches!(check_path(Target::Midi, &midi, false), Ok(Verdict::Rejected(Some(e))) if e.contains("16 MiB"))
        );
        // An SFZ file's includes come from its folder.
        let sfz = dir.join("kit.sfz");
        std::fs::write(&sfz, "#include \"parts.sfz\"\n").unwrap();
        assert_eq!(check_path(Target::Sfz, &sfz, false), Ok(Verdict::Rejected(None)), "no parts.sfz beside it");
        std::fs::write(dir.join("parts.sfz"), "<region> sample=kick.wav key=36\n").unwrap();
        assert_eq!(check_path(Target::Sfz, &sfz, false), Ok(Verdict::Accepted));
        // Its text reads as Latin-1 where it is not UTF-8, as the editor
        // reads it: the include it names is found.
        std::fs::write(dir.join("café.sfz"), "<region> sample=snare.wav key=38\n").unwrap();
        std::fs::write(&sfz, b"#include \"caf\xe9.sfz\"\n").unwrap();
        assert_eq!(check_path(Target::Sfz, &sfz, false), Ok(Verdict::Accepted));
        // A project that is not UTF-8 text.
        let project = dir.join("latin1.tvo");
        std::fs::write(&project, b"tinvo 20\ntrack synth\nname caf\xe9\nend\n").unwrap();
        assert_eq!(check_path(Target::Project, &project, false), Ok(Verdict::Rejected(None)));
        // A WAV file over the limit is the sample loader's to judge.
        let wav = dir.join("long.wav");
        let (encoded, _) = wav::encode(&[0.25; 64], 1, 48_000, SampleFormat::Float32, 0).unwrap();
        std::fs::write(&wav, &encoded).unwrap();
        assert_eq!(check_path_within(Target::Wav, &wav, 1 << 20, false), Ok(Verdict::Accepted));
        assert!(matches!(check_path_within(Target::Wav, &wav, 100, false), Ok(Verdict::AcceptedUnchecked(_))));
        // Over the limit by a chunk the loader skips: it still loads.
        let fmt_end = 20 + u32::from_le_bytes(encoded[16..20].try_into().unwrap()) as usize;
        let mut padded = encoded[..fmt_end].to_vec();
        padded.extend_from_slice(b"JUNK");
        padded.extend_from_slice(&4096u32.to_le_bytes());
        padded.resize(padded.len() + 4096, 0);
        padded.extend_from_slice(&encoded[fmt_end..]);
        let riff = (padded.len() - 8) as u32;
        padded[4..8].copy_from_slice(&riff.to_le_bytes());
        std::fs::write(&wav, &padded).unwrap();
        assert_eq!(check_path_within(Target::Wav, &wav, 1 << 20, false), Ok(Verdict::Accepted));
        assert!(matches!(check_path_within(Target::Wav, &wav, 1024, false), Ok(Verdict::AcceptedUnchecked(_))));
        std::fs::write(&wav, &encoded[..40]).unwrap();
        assert!(matches!(check_path_within(Target::Wav, &wav, 10, false), Ok(Verdict::Rejected(Some(_)))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_saved_sfz_failure_is_checked_again_as_it_was_fuzzed() {
        let dir = std::env::temp_dir().join(format!("tinvo-fuzz-replay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A fuzz input naming the include the fuzzer makes up, saved where
        // there is no such file.
        let saved = dir.join("fuzz-sfz-1.input");
        std::fs::write(&saved, "#include \"inc.sfz\"\n").unwrap();
        assert_eq!(check_path(Target::Sfz, &saved, false), Ok(Verdict::Rejected(None)));
        assert_eq!(check_path(Target::Sfz, &saved, true), Ok(Verdict::Accepted));
        assert_eq!(replay_command(Target::Sfz, "f.input"), "tinvo fuzz sfz --check f.input --as-fuzzed");
        assert_eq!(replay_command(Target::Midi, "f.input"), "tinvo fuzz midi --check f.input");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_wav_the_sample_loader_refuses_is_not_accepted() {
        let mut empty = b"RIFF".to_vec();
        empty.extend_from_slice(&36u32.to_le_bytes());
        empty.extend_from_slice(b"WAVEfmt ");
        empty.extend_from_slice(&16u32.to_le_bytes());
        for v in [1u16, 1] {
            empty.extend_from_slice(&v.to_le_bytes());
        }
        empty.extend_from_slice(&48_000u32.to_le_bytes());
        empty.extend_from_slice(&96_000u32.to_le_bytes());
        for v in [2u16, 16] {
            empty.extend_from_slice(&v.to_le_bytes());
        }
        empty.extend_from_slice(b"data");
        empty.extend_from_slice(&0u32.to_le_bytes());
        assert!(sample::read(&mut Cursor::new(&empty)).is_err());
        assert_eq!(check(Target::Wav, &empty, false), Ok(false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_project_in_a_folder_not_named_in_unicode_is_refused() {
        use std::os::unix::ffi::OsStrExt;
        let mut name = format!("tinvo-fuzz-{}-", std::process::id()).into_bytes();
        name.push(0xff);
        let dir = std::env::temp_dir().join(std::ffi::OsStr::from_bytes(&name));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("song.tvo");
        std::fs::write(&project, Project::new().to_text()).unwrap();
        assert!(matches!(check_path(Target::Project, &project, false), Ok(Verdict::Rejected(Some(_)))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_project_whose_path_is_not_unicode_is_refused_unread() {
        use std::os::windows::ffi::OsStringExt;
        // An unpaired surrogate: a name Windows allows and Unicode does not.
        let name = std::ffi::OsString::from_wide(&[0x73, 0xD800, 0x2E, 0x74, 0x76, 0x6F]);
        let path = std::env::temp_dir().join(name);
        assert!(matches!(check_path(Target::Project, &path, false), Ok(Verdict::Rejected(Some(_)))));
    }

    #[test]
    fn targets_are_named() {
        for target in Target::ALL {
            assert_eq!(Target::from_id(target.id()), Some(target));
        }
        assert_eq!(Target::from_id("mp3"), None);
    }

    #[test]
    fn minimizing_keeps_only_what_fails() {
        let fails = |b: &[u8]| b.contains(&b'X').then(|| "has X".to_string());
        let (input, message) = minimize(b"lots of text with an X inside".to_vec(), "has X".into(), fails);
        assert_eq!((input.as_slice(), message.as_str()), (&b"X"[..], "has X"));
    }

    #[test]
    fn error_shapes_ignore_values() {
        assert_eq!(message_shape("invalid number 'abc' on 12"), message_shape("invalid number '7' on 3"));
        assert_ne!(message_shape("tempo must be 20..=300"), message_shape("swing must be 50..=75"));
        assert_eq!(message_shape("unknown key 'a'b'c'"), message_shape("unknown key 'x'"));
    }

    #[test]
    fn mutations_stay_within_the_input_limit() {
        let mut rng = Rng::new(9);
        for target in Target::ALL {
            let seeds = target.seeds();
            let mut input = seeds[0].clone();
            for _ in 0..2000 {
                target.mutate(&mut rng, &mut input, &seeds);
                input.truncate(target.max_len());
            }
            assert!(input.len() <= target.max_len());
        }
    }

    #[test]
    fn a_short_run_of_every_target_finds_nothing() {
        // Long runs are `tinvo fuzz <target>`; this keeps the invariants
        // and the mutators exercised on every test run.
        for (target, runs) in [
            (Target::Project, 3000),
            (Target::Wav, 3000),
            (Target::Edits, 300),
            (Target::Midi, 300),
            (Target::Sfz, 3000),
        ] {
            let opts = Options { seed: 7, runs, time: None, render_every: 100 };
            match run(target, &opts, &mut |_| {}) {
                Ok(report) => assert!(report.accepted > 0 && report.corpus > target.seeds().len(), "{report:?}"),
                Err(f) => panic!("{}: {}\n{:?}", target.id(), f.message, String::from_utf8_lossy(&f.input)),
            }
        }
    }
}
