//! The arpeggiator in the engine: its notes read off a MIDI-out track, to
//! the frame, and heard.

use super::*;

const UP: f32 = 1.0;
const RANDOM: f32 = 5.0;
const EIGHTH: f32 = 1.0;
const SIXTEENTH: f32 = 3.0;

fn arp_index(i: usize) -> u8 {
    (strip::first_arp_param(InstrumentKind::Synth).unwrap() + i) as u8
}

/// Sets track `track`'s mode, rate, octaves and gate.
fn set_arp(track: u8, values: [f32; ap::COUNT]) -> [Edit; ap::COUNT] {
    std::array::from_fn(|i| Edit::SetParam { track, index: arp_index(i), value: values[i] })
}

fn at_step(step: u8, value: Step) -> Edit {
    Edit::SetStep { track: 0, pattern: 0, step, value: Some(value) }
}

/// C E G, `length` steps long.
fn chord(length: u8) -> Step {
    Step { chord: [4, 7, 0], ..Step::new(60, 100, length) }
}

/// A synth track sending to the MIDI output through its arpeggiator.
fn arp_edits(values: [f32; ap::COUNT], steps: &[(u8, Step)]) -> Vec<Edit> {
    let mut edits = vec![Edit::AddTrack(InstrumentKind::Synth), Edit::SetMidiOut { track: 0, on: true }];
    edits.extend(set_arp(0, values));
    edits.extend(steps.iter().map(|&(i, s)| at_step(i, s)));
    edits
}

/// The notes sent, as (on, off, note): panics on a note released twice or
/// never, unless it still sounds at the end (off `u64::MAX`).
fn notes(rx: &mut spsc::Consumer<OutEvent>) -> Vec<(u64, u64, u8)> {
    let mut out: Vec<(u64, u64, u8)> = Vec::new();
    let mut tags = Vec::new();
    while let Some(ev) = rx.pop() {
        let OutEvent::Message { frame, bytes, tag, .. } = ev else { continue };
        match bytes[0] & 0xF0 {
            0x90 => {
                tags.push(tag);
                out.push((frame, u64::MAX, bytes[1]));
            }
            0x80 => {
                let i = tags.iter().position(|&t| t == tag).expect("a release of a note sent");
                assert!(out[i].1 == u64::MAX && out[i].2 == bytes[1], "released twice: {:?}", out[i]);
                out[i].1 = frame;
            }
            _ => {}
        }
    }
    out
}

/// What `edits` send in the first `frames` frames of the pattern, or of the
/// song.
fn played(edits: &[Edit], play: Command, frames: usize) -> Vec<(u64, u64, u8)> {
    let (mut e, mut rx) = midi_engine(edits);
    e.handle(play);
    run(&mut e, frames);
    notes(&mut rx)
}

#[test]
fn a_chord_plays_as_single_notes_over_its_length() {
    let edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(2, chord(5))]);
    assert_eq!(
        played(&edits, Command::Play, 90_000),
        [(12_000, 15_000, 60), (18_000, 21_000, 64), (24_000, 27_000, 67), (30_000, 33_000, 60), (36_000, 39_000, 64)]
    );
    // Down over two octaves, in triplets, held to the next note.
    let edits = arp_edits([2.0, 2.0, 1.0, 1.0], &[(0, chord(4))]);
    assert_eq!(played(&edits, Command::Play, 90_000), [(0, 8000, 79), (8000, 16_000, 76), (16_000, 24_000, 72)]);
}

#[test]
fn arpeggiated_notes_sound_as_the_same_notes_on_steps_of_their_own() {
    let track = |steps: &[(u8, Step)], mode| {
        let mut edits = vec![Edit::AddTrack(InstrumentKind::Synth)];
        edits.extend(set_arp(0, [mode, SIXTEENTH, 0.0, 1.0]));
        edits.extend(steps.iter().map(|&(i, s)| at_step(i, s)));
        let mut e = engine(&edits);
        e.handle(Command::Play);
        run(&mut e, 96_000)
    };
    let single = |n| Step::new(n, 100, 1);
    let arp = track(&[(0, chord(4))], UP);
    assert!(arp.iter().any(|x| *x != 0.0));
    assert!(arp == track(&[(0, single(60)), (1, single(64)), (2, single(67)), (3, single(60))], 0.0));
    // Off, it is the chord.
    assert!(arp != track(&[(0, chord(4))], 0.0));
}

#[test]
fn drums_and_audio_tracks_have_none() {
    for kind in InstrumentKind::ALL {
        let ids: Vec<&str> = (0..strip::track_param_count(kind)).map(|i| track_param(kind, i).unwrap().id).collect();
        assert_eq!(ids.contains(&"arp_mode"), kind.plays_notes() && !kind.is_drum(), "{}", kind.id());
        assert!(track_param(kind, ids.len()).is_none() && ids.len() <= MAX_TRACK_PARAMS);
    }
}

#[test]
fn every_rate_lands_on_its_frames_at_any_tempo() {
    let pulses = [24.0, 12.0, 8.0, 6.0, 4.0, 3.0];
    for bpm in [20.0f32, 97.0, 128.0, 300.0] {
        for (rate, pulses) in pulses.into_iter().enumerate() {
            let mut edits = arp_edits([UP, rate as f32, 0.0, 0.5], &[(0, chord(8))]);
            edits.push(Edit::SetTempo(bpm));
            let step = 48_000.0 * 15.0 / f64::from(bpm) * pulses / 6.0;
            let got = played(&edits, Command::Play, (step * 48.0 / pulses) as usize);
            assert_eq!(got.len(), (48.0 / pulses) as usize, "{bpm} {pulses}");
            for (k, &(on, off, _)) in got.iter().enumerate() {
                assert_eq!(on, (k as f64 * step).round() as u64, "{bpm} BPM, {pulses} pulses, note {k}");
                assert_eq!(off, ((k as f64 + 0.5) * step).round() as u64);
            }
        }
    }
}

#[test]
fn a_run_follows_a_tempo_ramp_into_the_entry_after() {
    // 120 to 240 BPM over the first entry of 16 16ths, then held; the chord
    // lasts through both.
    let mut edits = arp_edits([UP, EIGHTH, 0.0, 0.5], &[(0, chord(32))]);
    edits.extend((0..2).map(|index| Edit::InsertSongEntry { index, pattern: index as u8 }));
    edits.extend([(0, 120.0), (1, 240.0)].map(|(index, bpm)| Edit::SetTempoPoint { index, bpm: Some(bpm) }));
    edits.push(Edit::SetTempoRamp(true));
    let k = 48_000.0 * 15.0;
    let at = |p: f64| {
        let ramp = k / 7.5 * (1.0 + 7.5 * p.min(16.0) / 120.0).ln();
        (ramp + (p - 16.0).max(0.0) * 3000.0).round() as u64
    };
    let got = played(&edits, Command::PlaySong { entry: 0 }, at(32.0) as usize);
    let want: Vec<_> = (0..16).map(|i| (at(2.0 * i as f64), at(2.0 * i as f64 + 1.0))).collect();
    assert_eq!(got.iter().map(|n| (n.0, n.1)).collect::<Vec<_>>(), want);
}

/// A song with everything that moves an arpeggio: swing, offsets, ratchets,
/// chance, overlaps, divisions, a tempo ramp and lanes on its settings.
fn busy_song() -> Vec<Edit> {
    let mut edits = arp_edits([3.0, 5.0, 2.0, 0.8], &[(0, chord(3)), (2, Step { offset: 7, ..chord(9) })]);
    edits.extend([
        at_step(5, Step { ratchet: 4, offset: -5, ..chord(1) }),
        at_step(9, Step { chance: 60, offset: -12, ..chord(12) }),
        Edit::SetSwing(61.0),
        Edit::SetPatternDivision { pattern: 1, division: Division::EighthTriplet },
        Edit::SetPatternLength { pattern: 1, len: 7 },
        Edit::SetStep { track: 0, pattern: 1, step: 1, value: Some(chord(64)) },
        Edit::SetTempoRamp(true),
    ]);
    edits.extend([0, 1, 0].iter().enumerate().map(|(i, &pattern)| Edit::InsertSongEntry { index: i as u16, pattern }));
    edits.extend([(0, 97.0), (2, 171.0)].map(|(index, bpm)| Edit::SetTempoPoint { index, bpm: Some(bpm) }));
    for (lane, i, from, to) in [(0, ap::MODE, 1.0, 5.0), (1, ap::RATE, 5.0, 0.0), (2, ap::GATE, 0.1, 1.0)] {
        let target = Some(LaneTarget::Track(2 + arp_index(i)));
        edits.push(Edit::SetLane { track: 0, lane, target, ramp: true });
        for (step, value) in [(1, from), (12, to)] {
            edits.push(Edit::SetPoint { track: 0, lane, pattern: 0, step, value: Some(value) });
        }
    }
    edits
}

#[test]
fn an_arpeggio_is_the_same_at_any_buffer_size() {
    let song = busy_song();
    let sounding: Vec<Edit> = song.iter().copied().filter(|e| !matches!(e, Edit::SetMidiOut { .. })).collect();
    let play = |edits: &[Edit], size| {
        let (mut e, mut rx) = midi_engine(edits);
        e.handle(Command::PlaySong { entry: 0 });
        let mut sent = Vec::new();
        let mut out = Vec::new();
        for _ in 0..200_000 / 4000 {
            out.extend(run_in(&mut e, 4000, size));
            sent.extend(super::sent(&mut rx));
        }
        (out, sent)
    };
    let (sent, heard) = (play(&song, 4000).1, play(&sounding, 4000).0);
    assert!(sent.len() > 100 && heard.iter().any(|x| *x != 0.0), "{}", sent.len());
    for size in [1, 17, 64, 500] {
        assert!(play(&song, size).1 == sent, "buffer size {size}");
        assert!(play(&sounding, size).0 == heard, "buffer size {size}");
    }
}

#[test]
fn the_step_after_takes_over_from_a_longer_one() {
    // Eighths from step 0; step 3 falls between two of them and starts a
    // run of its own, cutting the note that sounds.
    let late = Step { note: 48, ..chord(4) };
    let edits = arp_edits([UP, EIGHTH, 0.0, 1.0], &[(0, chord(16)), (3, late)]);
    assert_eq!(
        played(&edits, Command::Play, 96_000),
        [(0, 12_000, 60), (12_000, 18_000, 64), (18_000, 30_000, 48), (30_000, 42_000, 52)]
    );
    // A step on a point of the run plays its own note there, not both.
    let edits = arp_edits([UP, EIGHTH, 0.0, 1.0], &[(0, chord(16)), (2, late)]);
    assert_eq!(played(&edits, Command::Play, 24_000).iter().map(|n| n.2).collect::<Vec<_>>(), [60, 48]);
    // One its chance leaves out takes nothing over.
    let never = Step { chance: 1, ..late };
    let edits = arp_edits([UP, EIGHTH, 0.0, 1.0], &[(0, chord(16)), (3, never)]);
    assert_eq!(played(&edits, Command::Play, 95_000).iter().map(|n| n.2).take(4).collect::<Vec<_>>(), [60, 64, 67, 60]);
}

#[test]
fn two_steps_on_one_frame_play_the_later_one_s_run() {
    // Half a step late and half a step early meet between the steps.
    let (a, b) = (Step { offset: 12, ..chord(8) }, Step { note: 40, offset: -12, ..chord(2) });
    let edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(1, a), (2, b)]);
    assert_eq!(played(&edits, Command::Play, 60_000), [(9000, 12_000, 40), (15_000, 18_000, 44)]);
}

#[test]
fn ratchets_play_the_chord_s_notes_in_turn() {
    let edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(0, chord(8)), (1, Step { ratchet: 4, ..chord(8) })]);
    assert_eq!(
        played(&edits, Command::Play, 90_000),
        [(0, 3000, 60), (6000, 6750, 60), (7500, 8250, 64), (9000, 9750, 67), (10_500, 11_250, 60)]
    );
}

#[test]
fn micro_timing_and_swing_move_the_whole_run() {
    let edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(1, Step { offset: 6, ..chord(3) })]);
    let on = |edits: &[Edit]| played(edits, Command::Play, 90_000).iter().map(|n| n.0).collect::<Vec<_>>();
    assert_eq!(on(&edits), [7500, 13_500, 19_500]);
    // An early first step cannot sound before Play: its run starts with it.
    assert_eq!(on(&arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(0, Step { offset: -6, ..chord(3) })])), [0, 6000, 12_000]);
    let mut swung = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(0, chord(4))]);
    swung.push(Edit::SetSwing(75.0));
    assert_eq!(on(&swung), [0, 9000, 12_000, 21_000], "on the steps' own swung frames");
}

#[test]
fn a_run_plays_on_past_the_pattern_s_end_and_into_a_rest() {
    // Two passes of a 4-step pattern: the last step's run lasts into the
    // next pass, until the first step takes over.
    let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(1, chord(1)), (3, chord(8))]);
    edits.push(Edit::SetPatternLength { pattern: 0, len: 4 });
    let got = played(&edits, Command::Play, 48_000);
    assert_eq!(
        got.iter().map(|n| (n.0 / 6000, n.2)).collect::<Vec<_>>(),
        [(1, 60), (3, 60), (4, 64), (5, 60), (7, 60)]
    );
    // In the song, into an entry the track rests in.
    edits.extend((0..2).map(|index| Edit::InsertSongEntry { index, pattern: 0 }));
    edits.push(Edit::SetPart { track: 0, index: 1, part: Part::Rest });
    let got = played(&edits, Command::PlaySong { entry: 0 }, 47_000);
    assert_eq!(got.iter().map(|n| n.0 / 6000).collect::<Vec<_>>(), [1, 3, 4, 5, 6, 7]);
}

#[test]
fn stop_ends_a_run_and_play_starts_afresh() {
    let mut edits = arp_edits([RANDOM, SIXTEENTH, 3.0, 1.0], &[(0, chord(64))]);
    edits.extend((0..2).map(|index| Edit::InsertSongEntry { index, pattern: 0 }));
    let (mut e, mut rx) = midi_engine(&edits);
    e.handle(Command::Play);
    run(&mut e, 50_000);
    e.handle(Command::Stop);
    let first = notes(&mut rx);
    assert_eq!(first.len(), 9);
    assert_eq!(first[8].1, 50_000, "its last note ends with Stop");
    assert!(first.windows(2).any(|w| w[0].2 != w[1].2));
    run(&mut e, 50_000);
    assert!(notes(&mut rx).is_empty(), "nothing plays on");
    // The same random notes from each Play, from the song's second entry too
    // and stopped and started again on one frame.
    for play in [Command::Play, Command::PlaySong { entry: 1 }] {
        e.handle(Command::Stop);
        let from = e.now;
        e.handle(play);
        run(&mut e, 50_000);
        e.handle(Command::Stop);
        let again: Vec<_> = notes(&mut rx).iter().map(|n| (n.0 - from, n.1 - from, n.2)).collect();
        assert_eq!(again, first);
    }
}

#[test]
fn a_muted_or_removed_track_leaves_no_note_and_comes_back_in_time() {
    let (mut e, mut rx) = midi_engine(&arp_edits([UP, SIXTEENTH, 0.0, 1.0], &[(0, chord(16))]));
    e.handle(Command::Play);
    run(&mut e, 7000);
    e.handle(Command::Edit(Edit::SetMute { track: 0, mute: true }));
    run(&mut e, 12_000);
    e.handle(Command::Edit(Edit::SetMute { track: 0, mute: false }));
    run(&mut e, 6000);
    assert_eq!(notes(&mut rx), [(0, 6000, 60), (6000, 7000, 64), (24_000, u64::MAX, 64)]);
    e.handle(Command::Edit(Edit::InsertTrack { index: 0, kind: InstrumentKind::Kick }));
    e.handle(Command::Edit(Edit::RemoveTrack(1)));
    assert_eq!(sent(&mut rx), [(25_000, vec![0x80, 64, 0])]);
    run(&mut e, 90_000);
    assert!(sent(&mut rx).is_empty());
}

#[test]
fn a_tempo_change_moves_the_notes_to_come() {
    let (mut e, mut rx) = midi_engine(&arp_edits([UP, 0.0, 0.0, 0.5], &[(0, chord(16))]));
    e.handle(Command::Play);
    run(&mut e, 12_000);
    // Half way to the next quarter: the rest of it takes half as long.
    e.handle(Command::Edit(Edit::SetTempo(240.0)));
    run(&mut e, 24_000);
    assert_eq!(notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>(), [0, 18_000, 30_000]);
}

#[test]
fn lanes_change_an_arpeggio_note_by_note() {
    let play = |i: usize, base: [f32; 4], points: &[(u8, f32)], ramp| {
        let mut edits = arp_edits(base, &[(0, chord(16))]);
        edits.push(Edit::SetLane { track: 0, lane: 0, target: Some(LaneTarget::Track(2 + arp_index(i))), ramp });
        edits.extend(points.iter().map(|&(step, v)| Edit::SetPoint {
            track: 0,
            lane: 0,
            pattern: 0,
            step,
            value: Some(v),
        }));
        played(&edits, Command::Play, 95_000)
    };
    let steps = |got: &[(u64, u64, u8)]| got.iter().map(|n| n.0 / 6000).collect::<Vec<_>>();
    let up = [UP, SIXTEENTH, 0.0, 0.5];
    // Off for a while, it rests; on again, it goes on with the same chord.
    assert_eq!(steps(&play(ap::MODE, up, &[(4, 0.0), (12, UP)], false)), [0, 1, 2, 3, 12, 13, 14, 15]);
    // A chord struck while it is off sounds as one, whatever comes later.
    let got = play(ap::MODE, up, &[(0, 0.0), (4, UP)], false);
    assert_eq!(got, [(0, u64::MAX, 60), (0, u64::MAX, 64), (0, u64::MAX, 67)]);
    // Eighths from step 5 on stay on the eighths counted from the chord.
    assert_eq!(steps(&play(ap::RATE, up, &[(5, EIGHTH)], false)), [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 14]);
    // A ramp reaches each octave as its middle passes: steps 2, 6 and 10.
    let mut edits = arp_edits(up, &[(0, Step::new(60, 100, 16))]);
    let target = Some(LaneTarget::Track(2 + arp_index(ap::OCTAVES)));
    edits.push(Edit::SetLane { track: 0, lane: 0, target, ramp: true });
    for (step, v) in [(0, 0.0), (12, 3.0)] {
        edits.push(Edit::SetPoint { track: 0, lane: 0, pattern: 0, step, value: Some(v) });
    }
    let got = played(&edits, Command::Play, 95_000);
    let octaves: Vec<u8> = got.iter().map(|n| (n.2 - 60) / 12).collect();
    assert_eq!(octaves, [0, 0, 1, 0, 1, 0, 1, 2, 0, 1, 2, 3, 0, 1, 2, 3]);
    // The gate follows a ramp from one note to the next.
    let got = play(ap::GATE, up, &[(0, 0.1), (9, 1.0)], true);
    for (k, n) in got.iter().take(10).enumerate() {
        let want = 6000.0 * (0.1 + 0.1 * k as f64);
        assert!(((n.1 - n.0) as f64 - want).abs() < 3.0, "note {k}: {n:?}");
    }
}

#[test]
fn an_arpeggio_queues_one_note_at_a_time() {
    // The most there is: a full chord on every step, as long as a step can
    // be, over four octaves in 1/32; and live keys on top.
    let full = Step { chord: [3, 7, 10], ..Step::new(40, 100, 64) };
    let mut edits = arp_edits([UP, 5.0, 3.0, 1.0], &[]);
    edits.push(Edit::SetPatternLength { pattern: 0, len: 64 });
    edits.extend((0..64).map(|i| at_step(i, full)));
    for midi_out in [true, false] {
        edits[1] = Edit::SetMidiOut { track: 0, on: midi_out };
        let (mut e, live) = live_engine(&edits);
        let (tx, mut rx) = spsc::channel(MIDI_OUT_QUEUE);
        e.attach_midi_out(tx);
        (0..40).for_each(|k| press(&live, 40 + k, 100));
        e.handle(Command::Play);
        let mut most = 0;
        for _ in 0..400_000 / 64 {
            run(&mut e, 64);
            let t = &e.tracks[0];
            most = most.max(t.off_count + t.midi_off_count);
            assert!(t.on_count <= 1);
            while rx.pop().is_some() {}
        }
        assert_eq!(most, ARPS, "midi out {midi_out}");
    }
}

/// A live engine with a MIDI-out synth track through its arpeggiator.
fn live_arp(values: [f32; ap::COUNT]) -> (Box<Engine>, Arc<Mailbox<Message>>, spsc::Consumer<OutEvent>) {
    let (mut e, live) = live_engine(&arp_edits(values, &[]));
    let (tx, rx) = spsc::channel(MIDI_OUT_QUEUE);
    e.attach_midi_out(tx);
    (e, live, rx)
}

#[test]
fn held_keys_run_at_the_tempo_while_nothing_plays() {
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 0.5]);
    run(&mut e, 1000);
    press(&live, 64, 90);
    press(&live, 60, 100);
    run(&mut e, 11_000);
    // A key joins, then one leaves; the run keeps its time.
    press(&live, 67, 100);
    run(&mut e, 12_000);
    press(&live, 60, 0);
    run(&mut e, 12_000);
    // The last ones up end it, on the callback they come in.
    press(&live, 64, 0);
    press(&live, 67, 0);
    run(&mut e, 48_000);
    assert_eq!(
        notes(&mut rx),
        [
            (1000, 4000, 60),
            (7000, 10_000, 64),
            (13_000, 16_000, 67),
            (19_000, 22_000, 60),
            (25_000, 28_000, 67),
            (31_000, 34_000, 64),
        ]
    );
    assert!(e.tracks[0].live_arp.is_none() && e.held_count == 0);
}

#[test]
fn as_played_keeps_the_order_and_each_key_its_velocity() {
    let (mut e, live, mut rx) = live_arp([4.0, SIXTEENTH, 1.0, 0.5]);
    for (note, velocity) in [(64, 90), (60, 50), (67, 70)] {
        press(&live, note, velocity);
    }
    run(&mut e, 40_000);
    let on: Vec<(u8, u8)> = sent(&mut rx).iter().filter(|(_, m)| m[0] == 0x90).map(|(_, m)| (m[1], m[2])).collect();
    assert_eq!(on, [(64, 90), (60, 50), (67, 70), (76, 90), (72, 50), (79, 70), (64, 90)]);
}

#[test]
fn held_keys_keep_to_the_song_s_grid() {
    let ons = |at: usize, swing: f32| {
        let (mut e, live, mut rx) = live_arp([UP, EIGHTH, 0.0, 0.5]);
        e.handle(Command::Edit(Edit::SetSwing(swing)));
        e.handle(Command::Play);
        run(&mut e, at);
        press(&live, 60, 100);
        run(&mut e, 40_000);
        notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>()
    };
    // On the point, a little late, and a little early.
    assert_eq!(ons(12_000, 50.0), [12_000, 24_000, 36_000, 48_000]);
    assert_eq!(ons(14_000, 50.0), [14_000, 24_000, 36_000, 48_000]);
    assert_eq!(ons(23_000, 50.0), [24_000, 36_000, 48_000, 60_000]);
    // The song's eighths are not what swing moves in a pattern of 16ths.
    assert_eq!(ons(23_000, 70.0), [24_000, 36_000, 48_000, 60_000]);
    // Past the pattern's end the grid starts again with the pass.
    assert_eq!(ons(90_000, 50.0), [96_000, 108_000, 120_000]);
    // Swung sixteenths land with the steps.
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 0.5]);
    e.handle(Command::Edit(Edit::SetSwing(75.0)));
    e.handle(Command::Play);
    run(&mut e, 8900);
    press(&live, 60, 100);
    run(&mut e, 20_000);
    assert_eq!(notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>(), [9000, 12_000, 21_000, 24_000]);
}

#[test]
fn keys_held_over_play_and_stop_join_the_song_and_end() {
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 0.5]);
    press(&live, 60, 100);
    run(&mut e, 8000);
    e.handle(Command::Play);
    run(&mut e, 8000);
    e.handle(Command::Stop);
    run(&mut e, 48_000);
    assert_eq!(notes(&mut rx), [(0, 3000, 60), (6000, 8000, 60), (8000, 11_000, 60), (14_000, 16_000, 60)]);
    // Counted in, from the frame the song starts on.
    let (mut e, live, mut rx) = live_arp([UP, 0.0, 0.0, 0.5]);
    e.handle(Command::CountIn { bars: 1, bar_beats: 2, beat_pulses: 24, entry: None });
    run(&mut e, 10_000);
    press(&live, 60, 100);
    run(&mut e, 80_000);
    assert_eq!(notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>(), [10_000, 34_000, 48_000, 72_000]);
}

#[test]
fn every_way_a_key_ends_ends_its_arpeggio() {
    let control = |controller, value| Message::Control { channel: 0, controller, value };
    // The pedal holds it on after the key; lifting it ends it.
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 1.0]);
    live.push(control(SUSTAIN, 127)).unwrap();
    press(&live, 60, 100);
    run(&mut e, 1000);
    press(&live, 60, 0);
    run(&mut e, 24_000);
    assert_eq!(notes(&mut rx).len(), 5);
    live.push(control(SUSTAIN, 0)).unwrap();
    run(&mut e, 48_000);
    assert_eq!(sent(&mut rx), [(25_000, vec![0x80, 60, 0])]);
    // All Notes Off, All Sound Off, lost messages, MIDI out turned off, and
    // a track added, which lets go of every key.
    type End<'a> = dyn Fn(&mut Engine, &Mailbox<Message>) + 'a;
    let ends: [&End; 5] = [
        &|_, live| live.push(control(ALL_NOTES_OFF, 0)).unwrap(),
        &|_, live| live.push(control(ALL_SOUND_OFF, 0)).unwrap(),
        &|_, live| live.push(Message::Lost).unwrap(),
        &|e, _| e.handle(Command::Edit(Edit::SetMidiOut { track: 0, on: false })),
        &|e, _| e.handle(Command::Edit(Edit::AddTrack(InstrumentKind::Synth))),
    ];
    for (k, end) in ends.iter().enumerate() {
        let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 1.0]);
        press(&live, 60, 100);
        press(&live, 64, 100);
        run(&mut e, 8000);
        assert_eq!(notes(&mut rx), [(0, 6000, 60), (6000, u64::MAX, 64)]);
        end(&mut e, &live);
        run(&mut e, 48_000);
        assert_eq!(sent(&mut rx), [(8000, vec![0x80, 64, 0])], "way {k}");
        assert!(e.held_count == 0 && e.tracks[0].live_arp.is_none(), "way {k}");
    }
}

#[test]
fn an_arpeggio_stays_with_the_track_its_keys_were_pressed_on() {
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 0.5]);
    e.handle(Command::Edit(Edit::AddTrack(InstrumentKind::Synth)));
    press(&live, 60, 100);
    run(&mut e, 1000);
    e.handle(Command::SetLiveTrack(1));
    press(&live, 70, 100);
    run(&mut e, 11_000);
    assert_eq!(notes(&mut rx), [(0, 3000, 60), (6000, 9000, 60)]);
    assert!(e.tracks[1].live_arp.is_none(), "the other track has its arpeggiator off");
    press(&live, 60, 0);
    run(&mut e, 24_000);
    assert!(notes(&mut rx).is_empty());
}

#[test]
fn turning_it_off_or_on_under_held_keys_hangs_nothing() {
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 1.0]);
    let mode = |v| Command::Edit(Edit::SetParam { track: 0, index: arp_index(ap::MODE), value: v });
    press(&live, 60, 100);
    run(&mut e, 1000);
    e.handle(mode(0.0));
    run(&mut e, 23_000);
    assert_eq!(notes(&mut rx), [(0, 6000, 60)], "it rests, its last note ended");
    // A key pressed meanwhile sounds on its own, until its release.
    press(&live, 72, 100);
    run(&mut e, 1000);
    e.handle(mode(UP));
    run(&mut e, 10_000);
    press(&live, 72, 0);
    press(&live, 60, 0);
    run(&mut e, 24_000);
    let mut got = notes(&mut rx);
    got.sort_unstable();
    assert_eq!(got, [(24_000, 35_000, 72), (30_000, 35_000, 60)]);
}

#[test]
fn a_take_records_the_keys_not_the_arpeggio() {
    let take = |mode| {
        let mut edits = vec![Edit::AddTrack(InstrumentKind::Synth)];
        edits.extend(set_arp(0, [mode, 5.0, 3.0, 0.5]));
        let (mut e, live, mut rx) = take_engine(&edits);
        e.handle(Command::RecordNotes(true));
        e.handle(Command::Play);
        run(&mut e, 6000);
        press(&live, 60, 100);
        press(&live, 64, 100);
        run(&mut e, 18_000);
        press(&live, 60, 0);
        press(&live, 64, 0);
        run(&mut e, 6000);
        takes(&mut rx)
    };
    let keys = take(UP);
    assert_eq!(keys.iter().filter(|t| matches!(t, Take::On { .. })).count(), 2);
    assert_eq!(keys, take(0.0));
}

#[test]
fn every_note_sent_is_released_whatever_happens() {
    let (mut e, live, mut rx) = live_arp([UP, 5.0, 1.0, 1.0]);
    for edit in busy_song().into_iter().skip(2) {
        e.handle(Command::Edit(edit));
    }
    e.handle(Command::Edit(Edit::AddTrack(InstrumentKind::Synth)));
    let mut rng = Rng::new(7);
    let mut down: Vec<u32> = Vec::new();
    let mut heard = 0;
    for _ in 0..6000 {
        let mut r = |n: u64| rng.next_u64() % n;
        match r(24) {
            0 => e.handle(Command::Play),
            1 => e.handle(Command::PlaySong { entry: r(3) as u16 }),
            2 => e.handle(Command::Stop),
            3 => e.handle(Command::Edit(Edit::SetTempo(60.0 + r(200) as f32))),
            4..=6 => {
                let i = r(ap::COUNT as u64) as usize;
                let value = arp::PARAMS[i].from_unit(r(101) as f32 / 100.0);
                e.handle(Command::Edit(Edit::SetParam { track: 0, index: arp_index(i), value }));
            }
            7 => e.handle(Command::Edit(Edit::SetMute { track: 0, mute: r(2) == 0 })),
            8 => e.handle(Command::Edit(Edit::SetMidiOut { track: 0, on: r(3) > 0 })),
            9 => e.handle(Command::SetLiveTrack(r(2) as u8)),
            10 => press(&live, 50 + r(12) as u8, 0),
            11 => live.push(pedal(0, r(2) == 0)).unwrap(),
            12 => {
                let controller = if r(2) == 0 { ALL_NOTES_OFF } else { ALL_SOUND_OFF };
                live.push(Message::Control { channel: 0, controller, value: 0 }).unwrap();
            }
            13 => {
                let step = Step { offset: r(25) as i8 - 12, ratchet: 1 + r(3) as u8, ..chord(1 + r(20) as u8) };
                e.handle(Command::Edit(at_step(r(16) as u8, step)));
            }
            _ => press(&live, 50 + r(12) as u8, 100),
        }
        run(&mut e, 1 + r(1500) as usize);
        while let Some(ev) = rx.pop() {
            let OutEvent::Message { bytes, tag, .. } = ev else { continue };
            match bytes[0] & 0xF0 {
                0x90 => {
                    heard += 1;
                    down.push(tag);
                }
                0x80 => {
                    let i = down.iter().position(|&t| t == tag).expect("a release of a note that sounds");
                    down.swap_remove(i);
                }
                _ => {}
            }
        }
        // Its own two, the busy song's plain chords, and the keys.
        assert!(down.len() <= MAX_PENDING_OFFS + MAX_LIVE);
    }
    assert!(heard > 500, "{heard}");
    live.push(Message::Lost).unwrap();
    e.handle(Command::Stop);
    run(&mut e, 64);
    while let Some(ev) = rx.pop() {
        if let OutEvent::Message { bytes, tag, .. } = ev {
            assert_eq!(bytes[0] & 0xF0, 0x80);
            down.retain(|&t| t != tag);
        }
    }
    assert!(down.is_empty(), "{down:?} still sound");
}

#[test]
fn a_sound_of_its_own_ends_with_its_key_and_an_all_sound_off() {
    let mut edits = vec![Edit::AddTrack(InstrumentKind::Synth)];
    edits.extend(set_arp(0, [UP, SIXTEENTH, 1.0, 1.0]));
    let off = |m: Message| {
        let (mut e, live) = live_engine(&edits);
        press(&live, 48, 100);
        assert!(run(&mut e, 10_000).iter().any(|x| *x != 0.0));
        live.push(m).unwrap();
        run(&mut e, 512);
        run(&mut e, 96_000);
        let tail = run(&mut e, 4800);
        assert!(tail.iter().all(|x| x.abs() < 1e-4), "still sounding after {m:?}");
        assert_eq!((e.tracks[0].off_count, e.held_count), (0, 0));
    };
    off(Message::note(0, 48, 0));
    off(Message::Control { channel: 0, controller: ALL_SOUND_OFF, value: 0 });
}

/// The frames the notes of `edits` start on, over `frames` frames.
fn starts(edits: &[Edit], play: Command, frames: usize) -> Vec<u64> {
    played(edits, play, frames).iter().map(|n| n.0).collect()
}

#[test]
fn a_nudged_part_plays_one_note_where_a_step_takes_over() {
    for bpm in (60..=180).step_by(3) {
        for (a, b) in [(-7, -7), (3, 3), (7, 7), (12, 0), (-12, 12)] {
            let steps = [(1, Step { offset: a, ..chord(16) }), (8, Step { offset: b, note: 48, ..chord(16) })];
            let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &steps);
            edits.push(Edit::SetTempo(bpm as f32));
            let on = starts(&edits, Command::Play, 200_000);
            let close = on.windows(2).find(|w| w[1] - w[0] < 1000);
            assert_eq!(close, None, "{bpm} BPM, {a} and {b} ticks");
        }
    }
}

#[test]
fn a_repeat_on_the_next_step_s_place_gives_way_to_it() {
    for bpm in (60..=180).step_by(3) {
        // The last of four repeats falls on the step after, exactly.
        let with = |next: bool| {
            let mut steps = vec![(1, Step { ratchet: 4, offset: 6, ..chord(1) })];
            steps.extend(next.then_some((2, Step { note: 48, ..chord(1) })));
            let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &steps);
            edits.push(Edit::SetTempo(bpm as f32));
            played(&edits, Command::Play, (48_000.0 * 15.0 / f64::from(bpm) * 4.0) as usize)
        };
        let pitches = |n: &[(u64, u64, u8)]| n.iter().map(|n| n.2).collect::<Vec<_>>();
        assert_eq!(pitches(&with(false)), [60, 64, 67, 60], "{bpm} BPM");
        assert_eq!(pitches(&with(true)), [60, 64, 67, 48], "{bpm} BPM");
    }
    // A step there without a note, but with a lane point that turns it off:
    // the repeat plays its chord, as the MIDI file has it.
    let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(1, Step { ratchet: 4, offset: 6, ..chord(1) })]);
    let target = Some(LaneTarget::Track(2 + arp_index(ap::MODE)));
    edits.push(Edit::SetLane { track: 0, lane: 0, target, ramp: false });
    for (step, value) in [(0, UP), (2, 0.0)] {
        edits.push(Edit::SetPoint { track: 0, lane: 0, pattern: 0, step, value: Some(value) });
    }
    let on = played(&edits, Command::Play, 20_000);
    assert_eq!(on.iter().map(|n| n.2).collect::<Vec<_>>(), [60, 64, 67, 60, 64, 67]);
    // Moved past each other, the later step ends the repeats of the first.
    let steps = [(1, Step { ratchet: 4, offset: 12, ..chord(1) }), (2, Step { offset: -10, note: 48, ..chord(3) })];
    let on = played(&arp_edits([UP, SIXTEENTH, 0.0, 0.5], &steps), Command::Play, 40_000);
    assert_eq!(on.iter().map(|n| (n.0, n.2)).collect::<Vec<_>>(), [(9000, 60), (9500, 48), (15_500, 52), (21_500, 55)]);
}

#[test]
fn a_swing_or_loop_change_moves_the_notes_to_come() {
    for (from, to, want) in [(50.0, 75.0, 21_000), (75.0, 50.0, 18_000)] {
        let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(0, chord(16))]);
        edits.push(Edit::SetSwing(from));
        let (mut e, mut rx) = midi_engine(&edits);
        e.handle(Command::Play);
        run(&mut e, 13_000);
        e.handle(Command::Edit(Edit::SetSwing(to)));
        run(&mut e, 40_000);
        let on: Vec<u64> = notes(&mut rx).iter().map(|n| n.0).collect();
        assert_eq!(on[2..5], [12_000, want, 24_000], "swing {from} to {to}: {on:?}");
    }
    // The next entry plays at another tempo once the loop goes elsewhere.
    let mut edits = arp_edits([UP, 0.0, 0.0, 0.5], &[(6, chord(40))]);
    for (index, bpm) in [(0, 120.0), (1, 30.0)] {
        edits.push(Edit::SetPatternLength { pattern: index, len: 8 });
        edits.push(Edit::InsertSongEntry { index: u16::from(index), pattern: index });
        edits.push(Edit::SetTempoPoint { index: u16::from(index), bpm: Some(bpm) });
    }
    let (mut e, mut rx) = midi_engine(&edits);
    e.handle(Command::PlaySong { entry: 0 });
    run(&mut e, 40_000);
    e.handle(Command::Edit(Edit::SetLoop(Some((0, 0)))));
    run(&mut e, 60_000);
    assert_eq!(notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>(), [36_000, 60_000, 84_000]);
}

#[test]
fn an_early_first_step_s_run_keeps_to_the_grid() {
    let early = Step { offset: -12, ..chord(16) };
    // A lane that turns it off on step 4 is heard on that step's note.
    for bpm in 60..=180 {
        let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[(0, early)]);
        edits.push(Edit::SetTempo(bpm as f32));
        let target = Some(LaneTarget::Track(2 + arp_index(ap::MODE)));
        edits.push(Edit::SetLane { track: 0, lane: 0, target, ramp: false });
        for (step, value) in [(0, UP), (4, 0.0)] {
            edits.push(Edit::SetPoint { track: 0, lane: 0, pattern: 0, step, value: Some(value) });
        }
        let frames = 48_000.0 * 15.0 / f64::from(bpm) * 7.0;
        assert_eq!(starts(&edits, Command::Play, frames as usize).len(), 4, "{bpm} BPM");
    }
    // Along a ramp each note is on the frame of a step there.
    let song = |steps: &[(u8, Step)]| {
        let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], steps);
        for (index, bpm) in [(0, 140.0), (1, 70.0)] {
            edits.push(Edit::InsertSongEntry { index, pattern: 0 });
            edits.push(Edit::SetTempoPoint { index, bpm: Some(bpm) });
        }
        edits.push(Edit::SetTempoRamp(true));
        starts(&edits, Command::PlaySong { entry: 0 }, 70_000)
    };
    let steps: Vec<_> = (0..16).map(|i| (i, Step::new(60, 100, 1))).collect();
    assert_eq!(song(&[(0, early)]), song(&steps));
}

#[test]
fn held_keys_swing_with_the_steps_in_every_pass() {
    let (mut e, live, mut rx) = live_arp([UP, SIXTEENTH, 0.0, 0.5]);
    e.handle(Command::Edit(Edit::SetSwing(70.0)));
    e.handle(Command::Edit(Edit::SetPatternLength { pattern: 0, len: 5 }));
    e.handle(Command::Play);
    press(&live, 60, 100);
    run(&mut e, 100_000);
    let mut edits = arp_edits([UP, SIXTEENTH, 0.0, 0.5], &[]);
    edits.extend((0..5).map(|i| at_step(i, Step::new(60, 100, 1))));
    edits.extend([Edit::SetSwing(70.0), Edit::SetPatternLength { pattern: 0, len: 5 }]);
    assert_eq!(notes(&mut rx).iter().map(|n| n.0).collect::<Vec<_>>(), starts(&edits, Command::Play, 100_000));
}
