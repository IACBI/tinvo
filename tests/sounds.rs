//! Plays every sound that comes with TINVO through the real engine and
//! measures what it plays: level, tuning, start, end and what is left when
//! the note is over. `cargo test --test sounds -- --nocapture` prints the
//! levels and the tuning.
//!
//! Each sound is a project of one track at 0 dB, as a new track is, so what
//! is measured is what a track with that sound adds to the master.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use tinvo::dsp::fft::power_spectrum;
use tinvo::dsp::loudness::LiveLoudness;
use tinvo::dsp::{gain_to_db, midi_to_hz};
use tinvo::engine::{Command, Engine, Shared, Step};
use tinvo::instrument::InstrumentKind;
use tinvo::project::Project;
use tinvo::sounds::{FACTORY, Factory};

const RATE: usize = 48_000;

/// What a group's sounds are for, and what is asked of them.
struct Use {
    /// The lowest, a middle and the highest note they are meant for: drums
    /// and effects have the one.
    notes: [u8; 3],
    /// How long a note is held, in seconds.
    hold: f32,
    /// The loudest 400 ms of the middle note at velocity 100, in LUFS.
    loudness: std::ops::Range<f64>,
    /// Seconds after the note's end (a drum's start) by which it is below
    /// -60 dBFS.
    over: f32,
}

/// The loudness of anything that plays notes. Eight tracks around the middle
/// of it, all sounding at once, come to about -13 LUFS: loud, and short of a
/// finished master, so faders start near 0 dB and there is room above.
const PITCHED: std::ops::Range<f64> = -26.0..-18.0;

fn usage(f: &Factory) -> Use {
    let pitched = |notes, hold, over| Use { notes, hold, loudness: PITCHED, over };
    // A hit far shorter than 400 ms reads lower than it sounds: a hat's
    // range is lower for that.
    let drum = |loudness, over| Use { notes: [60; 3], hold: 0.1, loudness, over };
    match (f.group, f.name) {
        ("Bass", _) => pitched([28, 36, 48], 0.5, 0.15),
        ("Keys", _) => pitched([40, 60, 79], 0.5, 0.3),
        ("Bells and mallets", _) => pitched([60, 72, 91], 0.5, 2.0),
        ("Plucks", _) => pitched([48, 60, 79], 0.5, 1.2),
        ("Pads", _) => pitched([48, 60, 76], 2.5, 1.6),
        ("Strings and brass", _) => pitched([48, 60, 79], 1.0, 1.2),
        ("Leads", _) => pitched([57, 69, 86], 0.5, 1.5),
        ("Effects", "Long riser") => pitched([60; 3], 4.0, 1.5),
        ("Effects", _) => pitched([60; 3], 0.5, 2.0),
        ("Kicks", _) => drum(-21.0..-17.0, 1.2),
        ("Snares", _) => drum(-26.0..-20.0, 1.2),
        ("Hi-hats", _) => drum(-32.0..-22.0, 1.2),
        ("Claps", _) => drum(-28.0..-24.0, 1.2),
        (g, _) => panic!("nothing is said of {g}"),
    }
}

fn is_pitched(f: &Factory) -> bool {
    !matches!(f.group, "Effects" | "Kicks" | "Snares" | "Hi-hats" | "Claps")
}

fn is_drum(p: &Project) -> bool {
    p.tracks[0].kind.is_drum()
}

/// `seconds` of `p`'s track playing `step` for the first `hold` of them, in
/// stereo.
fn play(p: &Project, step: Step, hold: f32, seconds: f32) -> Vec<f32> {
    let mut e = Engine::with_edits(RATE as f32, &p.to_edits(), Arc::new(Shared::new()), None);
    e.handle(Command::Audition { track: 0, step, frames: (hold * RATE as f32) as u32 });
    let mut out = vec![0.0; (seconds * RATE as f32) as usize * 2];
    for b in out.chunks_mut(1024) {
        e.process(b);
    }
    out
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len().max(1) as f64
}

fn db(power: f64) -> f64 {
    10.0 * power.max(1e-30).log10()
}

/// The loudest 400 ms, in LUFS (EBU R 128's momentary loudness).
fn loudest(x: &[f32]) -> f64 {
    let mut m = LiveLoudness::new(RATE as f32);
    x.chunks(RATE / 10 * 2).fold(-99.0, |top, b| {
        m.push(b);
        m.momentary().map_or(top, |l| top.max(l))
    })
}

/// How a note's pitch is heard.
struct Tuning {
    /// How far its harmonics lie from the played note's, each weighted by
    /// its power, in cents.
    cents: f64,
    /// The share of the power that is at harmonics of the played note.
    harmonic: f64,
    /// Of that, the share at odd ones: with none, it is heard an octave up.
    odd: f64,
}

fn tuning(p: &Project, note: u8) -> Tuning {
    // The note starts in the middle of the window, where it weighs most, so
    // one that dies away is measured as it is heard: 5.5 s in all for a
    // resolution under half of what 50 cents are at the lowest note.
    const N: usize = 1 << 18;
    let seconds = (N / 2) as f32 / RATE as f32;
    let out = play(p, Step::new(note, 100, 1), seconds, seconds + 0.1);
    let mut x = vec![0.0; N / 2];
    x.extend(out.chunks_exact(2).map(|f| f[0] + f[1]).take(N / 2));
    let spectrum = power_spectrum(&x);
    let bin = RATE as f64 / N as f64;
    let f0 = f64::from(midi_to_hz(f32::from(note)));
    let edge = 2f64.powf(50.0 / 1200.0);
    let (mut cents, mut harmonics, mut odd) = (0.0, 0.0, 0.0);
    for h in 1..=16 {
        let f = f0 * f64::from(h);
        let (first, last) = ((f / edge / bin).ceil() as usize, ((f * edge / bin) as usize).min(N / 2));
        for (k, power) in spectrum.iter().enumerate().take(last + 1).skip(first) {
            cents += power * 1200.0 * (k as f64 * bin / f).log2();
            harmonics += power;
            odd += if h % 2 == 1 { *power } else { 0.0 };
        }
    }
    let all: f64 = spectrum[(20.0 / bin) as usize..].iter().sum();
    Tuning { cents: cents / harmonics, harmonic: harmonics / all, odd: odd / harmonics }
}

/// Calls `check` for every sound, on every core, and fails with all that it
/// says is wrong.
fn for_each_sound(check: impl Fn(&Factory, &Project) -> Vec<String> + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get().min(4)) {
            s.spawn(|| {
                while let Some(f) = FACTORY.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let said = check(f, &f.load().unwrap());
                    wrong.lock().unwrap().extend(said.into_iter().map(|w| format!("{}: {w}", f.name)));
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What is wrong, unless it is `ok`.
fn unless(ok: bool, text: String) -> Option<String> {
    (!ok).then_some(text)
}

#[test]
fn every_sound_is_one_track_made_of_what_tinvo_has() {
    let mut names = BTreeSet::new();
    let mut ended = BTreeSet::new();
    let mut last = "";
    for f in FACTORY {
        assert!(names.insert(f.name.to_lowercase()), "{} twice", f.name);
        assert!(f.group == last || ended.insert(f.group), "{} is in two places", f.group);
        last = f.group;
        let p = f.load().unwrap();
        let t = &p.tracks[0];
        assert_eq!((p.tracks.len(), t.name.as_str()), (1, f.name));
        assert!(!matches!(t.kind, InstrumentKind::Sampler | InstrumentKind::Audio | InstrumentKind::Plugin(_)));
        assert_eq!((t.sample_paths().count(), p.plugin_places().len()), (0, 0), "{}", f.name);
        // Nothing in the file that putting it on a track would leave out.
        assert_eq!(p.sound(0).unwrap(), p, "{}", f.name);
        assert_eq!(Project::from_text(&p.to_text()).unwrap(), p, "{}", f.name);
    }
    // As many files as sounds: none is left out of the program.
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("sounds");
    let files: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap())
        .map(|f| f.unwrap().path().file_stem().unwrap().to_string_lossy().to_lowercase())
        .collect();
    assert_eq!(files.iter().cloned().collect::<BTreeSet<_>>(), names);
    assert_eq!(files.len(), FACTORY.len());
    // Every kind of drum has at least two.
    for kind in InstrumentKind::ALL.into_iter().filter(|k| k.is_drum()) {
        let n = FACTORY.iter().filter(|f| f.load().unwrap().tracks[0].kind == kind).count();
        assert!(n >= 2, "{n} of {kind:?}");
    }
}

#[test]
fn levels_suit_a_track_at_0_db_and_each_other() {
    let levels = std::sync::Mutex::new(BTreeMap::<(&str, bool), Vec<f64>>::new());
    for_each_sound(|f, p| {
        let u = usage(f);
        let x = play(p, Step::new(u.notes[1], 100, 1), u.hold, u.hold + 1.0);
        let l = loudest(&x);
        // A closed hat is over long before an open one, and reads lower.
        let open = p.tracks[0].kind == InstrumentKind::HatOpen;
        levels.lock().unwrap().entry((f.group, open)).or_default().push(l);
        // As hard as it goes: four notes at once, or a drum's one.
        let chord = if is_pitched(f) { [4, 7, 12] } else { [0; 3] };
        let hard = play(p, Step { chord, ..Step::new(u.notes[1], 127, 1) }, u.hold.max(1.5), u.hold.max(1.5));
        let top = gain_to_db(peak(&hard));
        println!("{:<18} {:<16} {l:6.1} LUFS  {:6.1} dBFS, {top:5.1} at most", f.group, f.name, gain_to_db(peak(&x)));
        // The channels summed, as on a phone, lose little.
        let mono: Vec<f32> = x.chunks_exact(2).flat_map(|c| [0.5 * (c[0] + c[1]); 2]).collect();
        let mono = loudest(&mono) - l;
        let mut wrong = vec![
            unless(hard.iter().chain(&x).all(|v| v.is_finite()), "not finite".into()),
            unless(u.loudness.contains(&l), format!("{l:.1} LUFS, not in {:?}", u.loudness)),
            unless(top < -1.0, format!("peaks at {top:.1} dBFS")),
            unless(mono > -1.5, format!("{mono:.1} dB in mono")),
        ];
        // Heard over all of its range.
        for n in [u.notes[0], u.notes[2]] {
            let at = loudest(&play(p, Step::new(n, 100, 1), u.hold, u.hold + 0.5));
            wrong.push(unless((at - l).abs() < 8.0, format!("{at:.1} LUFS at note {n}, {l:.1} in the middle")));
        }
        wrong.into_iter().flatten().collect()
    });
    for ((group, _), l) in levels.into_inner().unwrap() {
        let (low, high) = l.iter().fold((0.0f64, -99.0f64), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(high - low < 5.0, "{group}: from {low:.1} to {high:.1} LUFS");
    }
}

#[test]
fn pitched_sounds_are_in_tune_over_their_range() {
    for_each_sound(|f, p| {
        if !is_pitched(f) {
            return Vec::new();
        }
        let at = usage(f).notes.map(|n| (n, tuning(p, n)));
        let cents = at.each_ref().map(|(n, t)| format!("{:+.1} at {n}", t.cents));
        println!("{:<18} {:<16} cents: {}", f.group, f.name, cents.join(", "));
        let wrong = at.iter().flat_map(|(n, t)| {
            [
                unless(t.cents.abs() < 5.0, format!("{:+.1} cents off at note {n}", t.cents)),
                // Bells have some that are not, which is what makes them bells.
                unless(t.harmonic > 0.7, format!("{:.2} of it in tune with note {n}", t.harmonic)),
                unless(t.odd > 0.25, format!("an octave above note {n}: {:.2} odd", t.odd)),
            ]
        });
        wrong.flatten().collect()
    });
}

#[test]
fn notes_start_and_end_clean_and_leave_nothing_behind() {
    for_each_sound(|f, p| {
        let u = usage(f);
        let x = play(p, Step::new(u.notes[1], 100, 1), u.hold, u.hold + 6.0);
        let left: Vec<f32> = x.iter().step_by(2).copied().collect();
        let mean = left.iter().map(|&v| f64::from(v)).sum::<f64>() / left.len() as f64;
        let dc = db(mean * mean) - db(power(&left));
        let off = (u.hold * RATE as f32) as usize;
        let from = if is_drum(p) { 0 } else { off };
        let last = x.chunks_exact(2).rposition(|c| peak(c) > 1e-3).unwrap_or(0);
        let over = last.saturating_sub(from) as f32 / RATE as f32;
        let end = peak(&x[x.len() - RATE * 2..]);
        let mut wrong = vec![
            unless(dc < -40.0, format!("DC {dc:.0} dB below it")),
            unless(over < u.over, format!("still there {over:.2} s after")),
            unless(end < 3.2e-5, format!("never silent: {end}")),
        ];
        // The largest change from one sample to the next: a click is one
        // larger than any the sound itself has. A drum's start is its click.
        let jump = |x: &[f32]| x.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        if !is_drum(p) {
            let ms = RATE / 1000;
            let start = left[0].abs().max(jump(&left[..ms / 2]));
            let sound = jump(&left[ms / 2..off]);
            wrong.push(unless(start < 0.7 * sound, format!("starts with a jump of {start}, {sound} in it")));
            let held = jump(&left[off - (100 * ms).min(off)..off]);
            let end = jump(&left[off..off + 10 * ms]);
            wrong.push(unless(end < 1.1 * held, format!("ends with a jump of {end}, {held} before")));
            // What fades in does.
            if u.hold >= 1.0 {
                let first = peak(&x[..2 * 5 * ms]) / peak(&x);
                wrong.push(unless(first < 0.35, format!("{first:.2} of its peak within 5 ms")));
            }
        }
        wrong.into_iter().flatten().collect()
    });
}

#[test]
fn a_held_note_stays_steady_where_it_is_meant_to() {
    // Two oscillators a few cents apart cancel once a beat, and two waves of
    // opposite sign always: both leave a hole where the note should be.
    for_each_sound(|f, p| {
        if !matches!(f.group, "Bass" | "Pads" | "Strings and brass" | "Leads") && f.name != "Drawbar organ" {
            return Vec::new();
        }
        let wrong = usage(f).notes.map(|n| {
            let x = play(p, Step::new(n, 100, 1), 6.0, 6.0);
            let level = x[RATE * 2..].chunks_exact(RATE / 5 * 2).map(|c| db(power(c)));
            let (low, high) = level.fold((0.0f64, -200.0f64), |(a, b), v| (a.min(v), b.max(v)));
            unless(high - low < 10.0, format!("note {n} moves by {:.1} dB", high - low))
        });
        wrong.into_iter().flatten().collect()
    });
}

/// The first second of a note by tenths and by octaves, in dB below the
/// loudest of them, 60 at the most.
fn shape(p: &Project, note: u8) -> Vec<f64> {
    const N: usize = 8192;
    let x = play(p, Step::new(note, 100, 1), 0.5, 1.2);
    let left: Vec<f32> = x.iter().step_by(2).copied().collect();
    let mut all = Vec::new();
    for t in 0..10 {
        let s = power_spectrum(&left[t * RATE / 10..][..N]);
        // Nine octaves from 31 Hz up.
        all.extend((0..9).map(|o| db(s[(N * 31 / RATE) << o..(N * 62 / RATE) << o].iter().sum())));
    }
    let top = all.iter().copied().fold(f64::MIN, f64::max);
    all.iter().map(|v| (v - top).max(-60.0)).collect()
}

#[test]
fn no_two_sounds_of_a_group_are_alike() {
    let shapes: Vec<_> = FACTORY.iter().map(|f| (f, shape(&f.load().unwrap(), usage(f).notes[1]))).collect();
    let mut closest = (f64::MAX, "", "");
    for (i, (a, x)) in shapes.iter().enumerate() {
        for (b, y) in shapes[i + 1..].iter().filter(|(b, _)| b.group == a.group) {
            // Where neither is heard they do not differ.
            let heard: Vec<f64> =
                x.iter().zip(y).filter(|(x, y)| x.max(**y) > -50.0).map(|(x, y)| (x - y).abs()).collect();
            let apart = heard.iter().sum::<f64>() / heard.len() as f64;
            if apart < closest.0 {
                closest = (apart, a.name, b.name);
            }
        }
    }
    println!("closest: {closest:?}");
    assert!(closest.0 > 4.5, "{closest:?}");
}
