//! The arpeggiator: a held chord as a run of single notes.
//!
//! Which note comes when is worked out here, in musical time and without
//! state of its own beyond a [`Run`]'s, so that the engine and the MIDI
//! file writer play the same notes by construction.
//!
//! A step's run is counted from the step's start, so its first note always
//! sounds where the step does, whatever the rate. Its notes follow the
//! pattern's swing as the steps themselves do ([`Transport::point_after`]);
//! triplets run straight from the step. A changed rate goes on from the
//! next point of its own grid, counted from the same start.

use crate::engine::Step;
use crate::engine::transport::{Division, Transport};
use crate::instrument::{InstrumentKind, ParamSpec, Unit};

/// Parameter indices.
pub mod ap {
    pub const MODE: usize = 0;
    pub const RATE: usize = 1;
    pub const OCTAVES: usize = 2;
    pub const GATE: usize = 3;
    pub const COUNT: usize = 4;
}

/// The arpeggiator's parameters: off by default.
pub static PARAMS: [ParamSpec; ap::COUNT] = [
    ParamSpec::stepped("arp_mode", "Arp mode", &["off", "up", "down", "up-down", "as played", "random"], 0.0),
    ParamSpec::stepped("arp_rate", "Arp rate", &["1/4", "1/8", "1/8T", "1/16", "1/16T", "1/32"], 3.0),
    ParamSpec::stepped("arp_octaves", "Arp octaves", &["1", "2", "3", "4"], 0.0),
    ParamSpec::linear("arp_gate", "Arp gate", 0.05, 1.0, 0.5, 0.05, Unit::Percent),
];

/// Whether tracks of `kind` have one: those whose notes are held. A drum
/// has no length to fill (ratchets repeat it), and an audio track no notes.
pub fn plays(kind: InstrumentKind) -> bool {
    kind.plays_notes() && !kind.is_drum()
}

/// How far ahead of a note, in frames, its settings are read from a ramp:
/// a value the ramp reaches on the note itself counts as reached, however
/// the frames of the ramp's ends were rounded.
pub const LANE_LEAD: u64 = 2;

/// The least room before the end of its step a note starts in, in 16ths (a
/// tick of a 16th step): straight triplets over swung steps can fall a few
/// frames short of it.
const LEAST: f64 = 1.0 / 24.0;

/// The order the notes come in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Up,
    Down,
    /// Up, then down without playing the ends twice.
    UpDown,
    /// As the keys were pressed; a step's chord from its lowest note.
    AsPlayed,
    Random,
}

/// The time from one note to the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rate {
    pulses: u32,
    triplet: bool,
}

impl Rate {
    /// In the order of the parameter's names.
    const ALL: [Rate; 6] = [
        Rate { pulses: 24, triplet: false },
        Rate { pulses: 12, triplet: false },
        Rate { pulses: 8, triplet: true },
        Rate { pulses: 6, triplet: false },
        Rate { pulses: 4, triplet: true },
        Rate { pulses: 3, triplet: false },
    ];

    /// In clock pulses.
    pub fn pulses(self) -> u64 {
        u64::from(self.pulses)
    }

    /// Whether it runs straight whatever the swing.
    pub fn is_triplet(self) -> bool {
        self.triplet
    }
}

/// The parameters' values, for the arpeggiator to play by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub mode: Mode,
    pub rate: Rate,
    pub octaves: u8,
    /// How long a note lasts, as a fraction of the way to the next.
    pub gate: f64,
}

impl Settings {
    /// From the values of [`PARAMS`].
    pub fn new(values: [f32; ap::COUNT]) -> Self {
        let choice = |i: usize| PARAMS[i].clamp(values[i]) as usize;
        let mode = match choice(ap::MODE) {
            0 => Mode::Off,
            1 => Mode::Up,
            2 => Mode::Down,
            3 => Mode::UpDown,
            4 => Mode::AsPlayed,
            _ => Mode::Random,
        };
        Self {
            mode,
            rate: Rate::ALL[choice(ap::RATE).min(Rate::ALL.len() - 1)],
            octaves: choice(ap::OCTAVES) as u8 + 1,
            gate: f64::from(PARAMS[ap::GATE].clamp(values[ap::GATE])),
        }
    }

    pub fn is_on(&self) -> bool {
        self.mode != Mode::Off
    }

    /// The next note of `walk` over `count` held notes, as which of them
    /// and how many octaves up; `None` while off. `draw` decides a random
    /// one.
    pub fn next(&self, walk: &mut Walk, count: usize, draw: u64) -> Option<(usize, u8)> {
        let all = count as u32 * u32::from(self.octaves);
        if all == 0 || !self.is_on() {
            return None;
        }
        let round = if self.mode == Mode::UpDown && all > 1 { 2 * all - 2 } else { all };
        // Notes let go since may have left the walk past its end.
        let i = if walk.0 < round { walk.0 } else { 0 };
        walk.0 = i + 1;
        let k = match self.mode {
            Mode::Down => all - 1 - i,
            Mode::UpDown if i >= all => round - i,
            Mode::Random => (draw % u64::from(all)) as u32,
            _ => i,
        };
        Some((k as usize % count, (k / count as u32) as u8))
    }

    /// The next note of `walk` over a step's chord.
    pub fn next_of(&self, step: &Step, walk: &mut Walk, draw: u64) -> Option<u8> {
        let (k, octave) = self.next(walk, step.note_count(), draw)?;
        step.notes().nth(k).map(|n| raised(n, octave))
    }
}

/// `note` moved up by `octaves`, or by as many as MIDI has room for.
pub fn raised(note: u8, octaves: u8) -> u8 {
    let mut n = u32::from(note.min(127)) + 12 * u32::from(octaves);
    while n > 127 {
        n -= 12;
    }
    n as u8
}

/// How far through its round an arpeggio is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Walk(pub u32);

/// What a random arpeggio draws for note `n` of the step at `pulse` (since
/// playback started). It takes nothing from what decides the steps'
/// chances, and is the same each time the song plays from the same place,
/// so an export sounds as playback does.
pub fn draw(pulse: u64, n: u32) -> u64 {
    // SplitMix64's output function.
    let mut z = (pulse << 16 ^ u64::from(n)).wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ z >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ z >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ z >> 31
}

/// The arpeggio of one step, note by note. Positions are in 16th notes
/// since playback started, before the step's micro-timing, which moves the
/// whole run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pulse: u64,
    division: Division,
    /// In steps.
    length: u8,
    /// Pulses from the step to the note due, and whether they are a
    /// triplet's.
    at: u64,
    straight: bool,
    walk: Walk,
    /// Notes and rests so far.
    count: u32,
}

impl Run {
    /// The run of a step of `division` at `pulse`, `length` steps long.
    pub fn new(pulse: u64, division: Division, length: u8) -> Self {
        Self { pulse, division, length, at: 0, straight: false, walk: Walk::default(), count: 0 }
    }

    fn on(&self, tr: &Transport) -> f64 {
        tr.point_after(self.pulse, self.division, self.at, self.straight)
    }

    /// Where the step's length ends.
    fn end(&self, tr: &Transport) -> f64 {
        let length = u64::from(self.length) * u64::from(self.division.pulses());
        tr.step_position(self.pulse + length, self.division)
    }

    /// Where the note due sounds; `None` once the step is over.
    pub fn due(&self, tr: &Transport) -> Option<f64> {
        let on = self.on(tr);
        (on < self.end(tr) - LEAST).then_some(on)
    }

    pub fn division(&self) -> Division {
        self.division
    }

    /// Plays the note due by `s`, and moves on to the next: the note
    /// (`None` for a rest, while the mode is off) and where it ends.
    pub fn play(&mut self, tr: &Transport, s: &Settings, step: &Step) -> (Option<u8>, f64) {
        let note = s.next_of(step, &mut self.walk, draw(self.pulse, self.count));
        self.count += 1;
        let (on, end) = (self.on(tr), self.end(tr));
        let mut next = on;
        let rate = s.rate.pulses();
        self.straight = s.rate.is_triplet();
        // A rate changed between straight and swung can put the next point
        // of its grid behind the note just played.
        while next <= on + LEAST {
            self.at = (self.at / rate + 1) * rate;
            next = self.on(tr);
        }
        (note, (on + s.gate * (next - on)).min(end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(mode: f32, rate: f32, octaves: f32, gate: f32) -> Settings {
        Settings::new([mode, rate, octaves, gate])
    }

    fn chord() -> Step {
        Step { chord: [4, 7, 0], ..Step::new(60, 100, 4) }
    }

    /// The first `n` notes of the chord C E G.
    fn walked(mode: f32, octaves: f32, n: u32) -> Vec<u8> {
        let (s, mut w) = (settings(mode, 3.0, octaves, 0.5), Walk::default());
        (0..n).filter_map(|i| s.next_of(&chord(), &mut w, draw(0, i))).collect()
    }

    #[test]
    fn each_mode_orders_the_chord_over_its_octaves() {
        assert_eq!(walked(0.0, 0.0, 4), []);
        assert_eq!(walked(1.0, 0.0, 4), [60, 64, 67, 60]);
        assert_eq!(walked(1.0, 1.0, 7), [60, 64, 67, 72, 76, 79, 60]);
        assert_eq!(walked(2.0, 0.0, 4), [67, 64, 60, 67]);
        assert_eq!(walked(2.0, 1.0, 7), [79, 76, 72, 67, 64, 60, 79]);
        // The ends once each.
        assert_eq!(walked(3.0, 0.0, 6), [60, 64, 67, 64, 60, 64]);
        assert_eq!(walked(3.0, 1.0, 11), [60, 64, 67, 72, 76, 79, 76, 72, 67, 64, 60]);
        assert_eq!(walked(4.0, 1.0, 7), walked(1.0, 1.0, 7));
        // Four octaves of it at random: every note comes, no other does.
        let mut r = walked(5.0, 3.0, 400);
        assert_eq!(r, walked(5.0, 3.0, 400));
        assert_ne!(r[..12], walked(1.0, 3.0, 12));
        r.sort_unstable();
        r.dedup();
        assert_eq!(r, [60, 64, 67, 72, 76, 79, 84, 88, 91, 96, 100, 103]);
    }

    #[test]
    fn one_note_alone_and_notes_past_the_top_stay_in_range() {
        let (s, mut w) = (settings(3.0, 3.0, 0.0, 0.5), Walk::default());
        let one = Step::new(50, 100, 1);
        assert_eq!((0..3).filter_map(|_| s.next_of(&one, &mut w, 0)).collect::<Vec<_>>(), [50, 50, 50]);
        assert_eq!((raised(120, 0), raised(120, 1), raised(110, 1), raised(110, 3)), (120, 120, 122, 122));
        assert_eq!(s.next(&mut w, 0, 0), None);
    }

    #[test]
    fn a_walk_goes_on_when_notes_join_and_starts_over_past_the_last() {
        let (s, mut w) = (settings(1.0, 3.0, 0.0, 0.5), Walk::default());
        let mut next = |count| s.next(&mut w, count, 0).unwrap().0;
        assert_eq!([next(2), next(2)], [0, 1]);
        assert_eq!([next(4), next(4)], [2, 3]);
        assert_eq!([next(4), next(4), next(4)], [0, 1, 2]);
        assert_eq!(next(2), 0);
    }

    /// Where the notes of a run start and end.
    fn times(tr: &Transport, pulse: u64, len: u8, s: &Settings) -> Vec<(f64, f64)> {
        let mut r = Run::new(pulse, Division::Sixteenth, len);
        let mut out = Vec::new();
        while let Some(on) = r.due(tr) {
            out.push((on, r.play(tr, s, &chord()).1));
        }
        out
    }

    #[test]
    fn a_run_is_counted_from_its_step_and_ends_with_it() {
        let tr = Transport::new(120.0, 48_000.0);
        // From an off-beat 16th, eighths fall between the beats.
        assert_eq!(times(&tr, 6, 4, &settings(1.0, 1.0, 0.0, 0.5)), [(1.0, 2.0), (3.0, 4.0)]);
        // The last note ends with the step at the latest.
        assert_eq!(times(&tr, 0, 3, &settings(1.0, 1.0, 0.0, 1.0)), [(0.0, 2.0), (2.0, 3.0)]);
        assert_eq!(times(&tr, 0, 1, &settings(1.0, 0.0, 0.0, 0.125)), [(0.0, 0.5)]);
        let counts: Vec<usize> = (0..6).map(|r| times(&tr, 0, 8, &settings(1.0, r as f32, 0.0, 0.5)).len()).collect();
        assert_eq!(counts, [2, 4, 6, 8, 12, 16]);
    }

    #[test]
    fn a_run_swings_as_the_steps_do_and_triplets_run_straight() {
        let mut tr = Transport::new(120.0, 48_000.0);
        tr.set_swing(75.0);
        let on = |rate: f32, pulse, len| -> Vec<f64> {
            times(&tr, pulse, len, &settings(1.0, rate, 0.0, 0.5)).iter().map(|t| t.0).collect()
        };
        assert_eq!(on(3.0, 0, 4), [0.0, 1.5, 2.0, 3.5]);
        // Thirty-seconds split each swung step evenly.
        assert_eq!(on(5.0, 0, 2), [0.0, 0.75, 1.5, 1.75]);
        assert_eq!(on(1.0, 0, 8), [0.0, 2.0, 4.0, 6.0]);
        assert_eq!(on(1.0, 6, 4), [1.5, 3.5]);
        for (x, want) in on(4.0, 6, 2).iter().zip([1.5, 1.5 + 4.0 / 6.0, 1.5 + 8.0 / 6.0]) {
            assert!((x - want).abs() < 1e-12, "{x} {want}");
        }
        // Triplets from a swung step, a hair short of its end: no blip there.
        tr.set_swing(66.7);
        assert_eq!(times(&tr, 6, 1, &settings(1.0, 4.0, 0.0, 0.5)).len(), 1);
    }

    #[test]
    fn a_rate_changed_on_the_way_joins_its_own_grid_and_never_goes_back() {
        let mut tr = Transport::new(120.0, 48_000.0);
        let mut r = Run::new(0, Division::Sixteenth, 16);
        let mut on = Vec::new();
        for rate in [4.0, 3.0, 3.0, 0.0, 1.0] {
            on.push((r.due(&tr).unwrap() * 6.0).round());
            r.play(&tr, &settings(1.0, rate, 0.0, 0.5), &chord());
        }
        assert_eq!(on, [0.0, 4.0, 6.0, 12.0, 24.0]);
        tr.set_swing(75.0);
        let mut r = Run::new(0, Division::Sixteenth, 64);
        let mut last = -1.0;
        for k in 0..60 {
            let Some(on) = r.due(&tr) else { break };
            assert!(on > last, "{on} after {last}");
            last = on;
            r.play(&tr, &settings(1.0, [3.0, 2.0, 5.0, 4.0][k % 4], 0.0, 1.0), &chord());
        }
    }

    #[test]
    fn its_parameters_are_named_as_shown() {
        let shown =
            |i: usize| -> Vec<String> { (0..=PARAMS[i].max as usize).map(|v| PARAMS[i].format(v as f32)).collect() };
        assert_eq!(shown(ap::MODE), ["off", "up", "down", "up-down", "as played", "random"]);
        assert_eq!(shown(ap::RATE), ["1/4", "1/8", "1/8T", "1/16", "1/16T", "1/32"]);
        assert_eq!(PARAMS[ap::GATE].format(0.5), "50.0 %");
        let s = Settings::new(std::array::from_fn(|i| PARAMS[i].default));
        assert!(!s.is_on() && s.rate.pulses() == 6 && s.octaves == 1 && s.gate == 0.5);
        for (k, d) in [(1, "1/8"), (2, "1/8T"), (3, "1/16"), (4, "1/16T"), (5, "1/32")] {
            let d = Division::from_name(d).unwrap();
            assert_eq!((Rate::ALL[k].pulses, Rate::ALL[k].triplet), (d.pulses(), !d.swings()));
        }
        assert!(!plays(InstrumentKind::Kick) && !plays(InstrumentKind::Audio));
        assert!(plays(InstrumentKind::Synth) && plays(InstrumentKind::Sampler) && plays(InstrumentKind::Fm));
    }
}
