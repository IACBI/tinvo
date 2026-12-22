# 3. Recording

Two kinds of recording: notes from a MIDI keyboard into the grid, and sound from a microphone or an instrument into audio tracks. Then, for recordings that are a little off: stretching them to the tempo, moving their pitch and tuning a voice.

## Setting up

**Audio.** TINVO plays on the system's default output unless told otherwise, and follows it when it changes. `O` lists the output and input devices (`←` `→` switch between the two lists, `Enter` picks one, `Tab` turns low-latency output on or off). From the command line: `tinvo devices` and `tinvo inputs` list them, and `--device` and `--input` choose them at start. On Linux, `--device jack` plays through JACK or PipeWire's JACK.

**MIDI.** TINVO opens the first MIDI input it finds; on Linux, a device's before the ALSA sequencer's Midi Through, which only passes on what other programs send it. `M` chooses another (`tinvo midi` lists them); `--midi none` opens none. Notes from it play the selected track.

**The round trip.** Audio takes a little time to get from TINVO to your speakers, and the sound you play along takes a little time to come back in. To put takes exactly where you played them, TINVO needs to know that time for your devices. Connect an output to an input with a cable (or hold a microphone near a speaker in a quiet room) and run:

```bash
tinvo loopback --input "your input" --save
```

It plays five short sweeps, finds them in what comes back, and saves the round trip in milliseconds as `round_trip` in the settings file (it is not on the settings page; you can also write it there yourself). The input and the output have to run at the same sample rate. Measure it again when you change devices or buffer settings. Without it, takes land late by the devices' latency, typically 5 to 30 ms.

## Notes from a MIDI keyboard

**Step entry** (`R`): each key you press writes its note on the step under the cursor, and keys held together write a chord; `→` moves on to the next step. Good for programming bass lines and chords without worrying about timing. `R` again turns it off.

**Live recording** (`C`): plays the pattern (after a count-in, if one is set) and records what you play onto the selected track, each note on its nearest step, with its timing kept as micro-timing. `C` again stops. The whole take is one undo step. Three settings on the settings page (`F2`, Options) shape it:

| Setting | Values | |
|---|---|---|
| `record_mode` | `overdub`, `replace` | add to what is there, or keep only what the last pass played |
| `record_timing` | `keep`, `quantize` | keep how early or late you played each note, or put it on the step |
| `count_in` | `off`, `1`, `2` | bars of clicks before recording starts |
| `metronome` | `off`, `record`, `on` | a click on each beat: only while recording, or whenever something plays |

`!` turns the metronome on at any time, and off again; the setting is what a session starts with. It clicks the beats of the pattern's time signature, higher on the first of a bar, and is never in an export.

The sustain pedal holds notes, the pitch wheel bends synths and samplers, and the mod wheel moves the synth's cutoff (or what its `Mod wheel` parameter says). `H` gives a track a MIDI channel of its own, so one keyboard split into channels can play several tracks at once.

**Knobs and faders.** Select a parameter in the panel (`Tab`), press `*` and move a knob, fader or button of your controller: from then on it moves that parameter, whichever track is selected. A `•` marks the parameters that have one. If the knob stands somewhere else than the parameter, turn it past the parameter's value to pick it up; the bottom line says which way. `*` twice takes the knob off. The project keeps all of this, and `u` undoes a sweep of a knob in one step. The sustain pedal and the mod wheel keep their own jobs, and an endless knob has to be set to send absolute values.

**MIDI out.** `Z` chooses a MIDI output, and `V` sends the selected track's notes there instead of sounding it, to play a hardware synth or another program in time with TINVO. On Linux, the ALSA sequencer's Midi Through cannot be both the input and the output: it sends back what it is sent, so the notes would go round for ever. With `midi_clock = on` in the settings, the output also gets MIDI clock, so a drum machine follows TINVO's tempo.

## Audio tracks and clips

An audio track plays WAV files, called clips, placed along the song. It needs a song (chapter 1): clips sit at a song entry and a point inside it. Here is a song of four bars and an audio track:

<!-- start vocals.tvo -->
<!-- wav vocal.wav tone 4 -->
**Press:** `S` `Enter` ×4 `S` `a` `0`

`'` opens the clip view: the song runs across in columns (a 16th note each; `/` makes them longer or shorter), one row per audio track. `Enter` places a WAV file at the cursor:

**Press:** `'` `Enter` type `vocal.wav` `Enter`

<!-- screen 100x24 rows 1-5 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  vocals.tvo*      ··········
 Clips · columns of 1/16 · Audio: vocal.wav · 4.00 s from its start · +0.0 dB · fades none / none
    Song      │A   ·   ·   ·   A   ·   ·   ·   A   ·   ·   ·   A   ·   ·   ·
▸ 5 Audio     │▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇

```

The blocks show how loud the clip is along its length. In the clip view, for the clip under the cursor:

| Keys | |
|---|---|
| `,` `.` | move it a column earlier or later |
| `[` `]` | move its start (trimming it, or bringing back what was trimmed) |
| `{` `}` | move its end |
| `(` `)` and `<` `>` | shorter or longer fade-in and fade-out |
| `-` `=` | turn it down or up a dB |
| `\|` | split it in two at the cursor |
| `Del` | remove it |
| `PgUp` `PgDn` | go to the previous or next clip |
| `Space` | play the song from the cursor's entry |

None of these change the file: a clip is a window onto it. Long files are streamed from disk while they play, so an hour-long recording costs little memory.

## Recording a take

On an audio track, `I` records. It needs an audio output and a song. The song plays from the clip view's entry (after a count-in, if `count_in` is set) while TINVO records the input, and when you press `I` or `Space` again, or the song ends, the take is placed on the track as a clip, in place of the clips it covers. It is one undo step, and an undo never deletes the file: a 32-bit float WAV named after the project and the track, beside the project (or, before the project is first saved, in the folder TINVO was started in).

To record over only part of a song, set a **loop region** in the song view (`[` on its first entry, `]` on its last). `I` then punches in: the song starts one entry before the region so you can hear your way in, and only the region is recorded over. A clip still playing at the region's end plays on after it.

**Comping.** Every take placed on a track is kept, up to 256. To build one performance from the best parts of several, split the clip where you want to change (`|`), then `;` and `:` play that part from the next or previous take instead. The parts crossfade where they meet.

**Without drums to play to,** set `metronome` to `record` (or press `!`). Wear headphones: a microphone hears the click from speakers too, and then it is in the take.

A sampler track records too: `I` on it records the input until you press `I` again, then loads the take as its sample. `tinvo record take.wav 10` records ten seconds from the command line.

## Fitting a recording to the song

Three keys in the clip view rework the clip under the cursor: `*` stretches it, `+` transposes it, `#` tunes it. The work runs in the background (its progress is in the header; the same key stops it), and the result goes into a new WAV file beside the project, which takes the clip's place as one undo step. The original recording is never changed, and `u` brings it back.

**Stretch** (`*`) makes the clip longer or shorter at the same pitch. It asks for the length: a number of beats (`6`), a percentage of its length (`110%`), or the tempo it was played at (`96bpm`), to bring it to the song's. Drum hits stay sharp and on time, and a stereo image stays where it is. The prompt starts with the clip's length in beats; `Backspace` clears it.

**Press:** `*` `Backspace` type `6` `Enter`
<!-- wait -->

<!-- screen 100x24 rows 24-24 -->
```text
Stretched to 6.00 beats: vocal-stretched-01.wav · 3.00 s from its start · +0.0 dB · fades none / non
```

<!-- screen 100x24 rows 1-5 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  vocals.tvo*      ··········
 Clips · columns of 1/16 · Audio: vocal-stretched-01.wav · 3.00 s from its start · +0.0 dB · fades n
    Song      │A   ·   ·   ·   A   ·   ·   ·   A   ·   ·   ·   A   ·   ·   ·
▸ 5 Audio     │▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇▇

```

**Transpose** (`+`) moves the pitch by semitones, up to 24 either way, at the same length: `+3`, `-2`, `-0.5`. For a voice or a single instrument, `2 voice` keeps its character (its formants), so it does not turn into a chipmunk.

**Tune** (`#`) pulls a voice or a single instrument to the notes of a scale. Give the key and scale (`A minor`, `F#m`, `D dorian`, or `chromatic` for every semitone), and optionally a strength and a speed: `80%` corrects less than fully, and the speed is how quickly it moves to the note. Slow (`50ms`, the default) corrects the notes and keeps vibrato and slides; `0ms` snaps at once, the hard robotic effect. Breaths and consonants are left alone. The prompt starts with what you asked for last time:

**Press:** `#`

<!-- screen 100x24 rows 23-24 -->
```text

Tune clip to (A minor, F#m, chromatic; strength %, speed ms): chromatic 100% 50ms█
```

**Press:** `Esc`

The same work from the command line, on any WAV file:

```bash
tinvo stretch loop.wav slow.wav 96bpm 84bpm
tinvo transpose vox.wav up.wav +3 voice
tinvo tune vox.wav tuned.wav A minor 80% 50ms
```

These are for one voice or one instrument at a time; on a chord or a full mix, tuning and voice transposing do little that is useful. They follow the song's tempo when you run them, not later tempo changes: after changing the tempo, undo and stretch the original again. Next: [4. Mixing and export](4-mixing.md).
