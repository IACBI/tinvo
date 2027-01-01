# 2. Sounds

TINVO has its own instruments: a subtractive synth that also plays wavetables, a four-operator FM synth, five drums and a sampler. It comes with sounds made with them, to start from, and CLAP plugins add whatever else you have installed. This chapter goes through all of it, then shows how to make a parameter move over time with automation.

<!-- start sounds.tvo -->
<!-- wav loop.wav drums 2 -->

## Adding a track

`a` asks for the kind of track:

**Press:** `a`

<!-- screen 100x24 rows 24-24 -->
```text
1 Synth 2 Kick 3 Snare 4 Hat 5 Open hat 6 Clap 7 Sampler 8 Plugin 9 FM 0 Audio
```

| Key | Track |
|---|---|
| `1` | Synth: two oscillators, noise, a filter, two envelopes, an LFO, and wavetables |
| `2` to `6` | Kick, snare, closed hi-hat, open hi-hat, clap |
| `7` | Sampler: plays WAV files and SFZ instruments, and slices loops |
| `8` | A CLAP plugin instrument, from the list of those installed |
| `9` | FM synth: four operators, eight algorithms |
| `0` | Audio: recordings and WAV clips placed along the song (chapter 3) |

**Press:** `Esc`

A project holds up to 32 tracks. `D` deletes the selected one, `r` renames it, `m` mutes it and `s` solos it (several can be soloed at once).

## Sounds to start from

`$` opens the list of sounds for the selected track: basses, keys, bells, plucks, pads, strings and brass, leads, effects and drums. Here it is for the synth track:

**Press:** `↓` ×3 `$`

<!-- screen 100x24 -->
```text

  Sounds, for track 4 (Synth)
  The track keeps its notes, volume and pan.

    Save the sound of Synth...
    Load a sound from another file...
  Bass
    Round sub          Synth
    Rubber bass        Synth
    Acid line          Synth
    Two-saw bass       Synth
    Slap bass          FM
    Wobble bass        Synth
  Keys
    Tine piano         FM
    Reed piano         FM
    Tape piano         Synth
    Drawbar organ      FM
    Clav               Synth
  Bells and mallets
    Vibraphone         FM

  ↑↓ choose  ←→ group  Enter use  Space play  Esc close

```

`↑` `↓` choose a sound, and `←` `→` go from group to group. `Enter` puts the sound on the track, whatever instrument the track had, and if nothing is playing you hear its first note. The list stays open to try the next one; the `●` marks the one you last put on the track from the open list. `Space` plays and stops from here too, so you can go through sounds while a pattern plays.

**Press:** `→` `↓` `Enter`

<!-- screen 100x24 rows 11-24 -->
```text
    Two-saw bass       Synth
    Slap bass          FM
    Wobble bass        Synth
  Keys
    Tine piano         FM
  ● Reed piano         FM
    Tape piano         Synth
    Drawbar organ      FM
    Clav               Synth
  Bells and mallets
    Vibraphone         FM
  Loaded Reed piano onto track 4
  ↑↓ choose  ←→ group  Enter use  Space play  Esc close

```

`Esc` closes the list. The track keeps its notes, volume and pan, and every sound you tried is one undo step, so `u` goes back through them. A sound sets the instrument, the channel strip and the insert effects, and the arpeggiator if it was saved with one on; everything in it can be changed in the panel, which comes next. Automation of parameters the new sound does not have goes, and so does the arpeggiator when a drum takes the track; `u` brings them back.

Notes stay as they are when a drum takes the place of a synth or the other way round. Drums sound as they are meant to on C4, and lower notes play them lower.

**Press:** `Esc` `u`

## The panel

The panel under the grid shows the selected track's parameters, a page at a time. `f` turns the page: the instrument, the channel strip (EQ, compressor, drive and sends), the arpeggiator on tracks that have one, the track's group if it has one, the buses and master, and the insert effects. Chapter 4 covers the pages after the first.

`Tab` puts the cursor in the panel. There, `↑` `↓` choose a parameter and `←` `→` change it; `PgUp` `PgDn` change it in bigger steps, and `0` puts it back to its default. Every change is an undo step, and quick turns of one knob make one step together. With the mouse on, the wheel changes the value under the pointer.

## The synth

**Press:** `Tab`

<!-- screen 100x24 rows 13-24 -->
```text
── Synth · Synth · 1/2 ─────────────────────────────────────────────────── new step: C2 v100 len1 ──
 Volume            +0.0 dB   Pan                     C   Osc1 wave             saw
 Osc2 wave          square   Osc2 semi           +0 st   Osc2 fine           +7 ct
 Osc mix              0.35   Cutoff           1.20 kHz   Resonance            0.30
 Filter            lowpass   Env amount      +2.50 oct   Flt attack         2.0 ms
 Flt decay          250 ms   Flt sustain          0.20   Flt release        200 ms
 Amp attack         2.0 ms   Amp decay          300 ms   Amp sustain          0.70
 Amp release        120 ms   Glide              0.0 ms   LFO wave             sine
 LFO rate          5.00 Hz   LFO>pitch           +0 st   LFO>cutoff      +0.00 oct
 LFO>level            0.00   Vel>cutoff      +0.00 oct   Pulse width          0.50

Undid load sound
```

The synth's parameters, top to bottom:

- **Oscillators**: each plays a saw, a square (its width set by `Pulse width`), a triangle, a sine or a wavetable (`table`). Oscillator 2 can be tuned in semitones (`Osc2 semi`) and cents (`Osc2 fine`) against the first; `Osc mix` balances them. `Unison` stacks up to four copies of each, spread by `Detune`, and `Noise` adds white noise.
- **Filter**: low-pass, high-pass or band-pass, with `Cutoff` and `Resonance`. The filter envelope moves the cutoff by `Env amount` octaves; `Vel>cutoff` makes harder notes brighter.
- **Envelopes**: `Flt` and `Amp` attack, decay, sustain and release. A short amp attack and release make a pluck; long ones a pad.
- **LFO**: a slow oscillator (sine, triangle, saw, square, sample-and-hold) that moves the pitch (vibrato), the pulse width, the cutoff (a wobble) or the level (tremolo). `LFO sync` ties its rate to the tempo, from 1/32 to four whole notes.
- **Playing**: `Glide` slides from one note to the next, `Bend range` sets how far a MIDI keyboard's pitch wheel bends, and `Mod wheel` chooses what its mod wheel moves.

A wavetable is a set of single-cycle waves that `WT pos` moves through. Set an oscillator's wave to `table` and pick one of the four built-in tables with `Wavetable`, or load any WAV file as a table with `o`. The LFO, the filter envelope or the mod wheel can sweep the position.

`1/2` in the panel's title means it shows the first of two sets of rows; the others come into view as the cursor goes down to them.

**Press:** `Tab`

## The FM synth

`a` `9` adds one. Four sine operators modulate each other's phase in one of eight algorithms, from `4>3>2>1` (a chain: operator 4 modulates 3, which modulates 2, which modulates 1, which you hear) to `4 3 2 1` (all four heard side by side). Each operator has a frequency `ratio` to the note, a `detune`, a `level`, a velocity response and its own envelope; operator 4 can feed back on itself, which turns its sine toward a saw. Ratios of whole numbers give harmonic tones (electric pianos, basses, organs); others give bells and metal. High notes played hard lose some brightness rather than alias.

## Drums

Each drum has a handful of parameters on its instrument page: the kick's decay, punch and click, the snare's tone decay, noise decay and snap, the hats' decay and tone, the clap's tone, decay and spread, and a tune for each. The closed hat cuts off an open hat that is still ringing, as on a drum machine.

In the grid, a drum step's block is taller the harder it hits (its velocity). `/` turns a step into a ratchet: two to eight quick hits in the time of one, for rolls and trap hats. `-` and `=` lower and raise its chance from 100 % down to 1 %, so it plays only some of the time, and `(` `)` move it a little early or late. A step with a chance below 100 % is underlined and has a colour of its own.

## The sampler

**Press:** `a` `7` `o` type `loop.wav` `Enter`

`o` loads a WAV file (any rate, 8 to 32 bits, mono or stereo) or an SFZ instrument into a sampler track. A path is relative to the folder TINVO was started in; the project stores it relative to its own folder when the file is in it or below, so you can move the folder.

<!-- screen 100x24 rows 13-24 -->
```text



── Sampler · Sampler · loop.wav ────────────────────────────────────────── new step: C4 v100 len1 ──
 Volume            +0.0 dB   Pan                     C   Root note              C4
 Tune                +0 st   Fine                +0 ct   Start               0.0 %
 End               100.0 %   Loop                  off   Loop start          0.0 %
 Mode                 gate   Interp               sinc   Attack             1.0 ms
 Decay              300 ms   Sustain              1.00   Release             50 ms
 Cutoff          20.00 kHz   Resonance            0.00   Bend range          +2 st

Loaded loop.wav: 2.00 s at 48000 Hz, mixed to mono
```

The sample plays at its `Root note` and is tuned for the others. `Start` and `End` trim it, `Loop` repeats the part from `Loop start` while the key is held, `Mode` is gate (stops when the note ends) or one-shot (plays to the end), and it has its own envelope and filter.

### Slicing a loop

`%` cuts the sample into slices, each on its own key from C2 up: a drum loop becomes a kit you can play again in any order. `t` cuts where the hits are; `t 80` finds fainter ones too (0 to 100); a number from 2 to 64 cuts it into that many equal parts.

**Press:** `%` `Enter`

<!-- screen 100x24 rows 24-24 -->
```text
Sliced loop.wav at 7 transients: keys C2 to G2
```

The slices replace the sample, as one undo step. `%` again with another answer cuts again from the whole file. To see where a file would be cut without opening the editor: `tinvo slice loop.wav t`.

### SFZ instruments

`o` with an `.sfz` file imports a multi-sampled instrument: its regions become zones (key ranges, velocity layers, round robins, release samples, loops). TINVO plays the common part of SFZ; `tinvo sfz piano.sfz` lists what it plays of an instrument and what it leaves out.

## CLAP plugins

TINVO hosts CLAP plugins, the open plugin format that Bitwig, u-he, FabFilter, Surge XT, Vital and others ship. It finds them in the standard folders (and in those `CLAP_PATH` names); `tinvo plugins` lists them. VST and AU plugins are not supported.

- `a` `8` (or `&` on the grid) adds a track playing a plugin instrument chosen from a list.
- On the inserts page (`f` until it says so), `&` puts a plugin effect in the selected slot.
- The plugin's parameters are on the panel like any other, and `c` opens its own window.

Plugins are read in a separate process the first time, so one that crashes while loading is listed as not loaded rather than taking TINVO down; `&` shows what could not play and why. A plugin that crashes while playing does end the session, but the autosave keeps your work.

## Keeping a sound

The first row of the list `$` opens saves the track's instrument, channel strip and insert effects under a name. The sounds saved so come first in the list from then on, under "Yours", in every project, and go on a track as TINVO's own do.

Sounds are files ending in `.tvs`, in a `sounds` folder beside the settings file (the list shows where); TINVO's own are part of the program and need no files. A name with a folder in it, such as `mine/bass`, saves somewhere else, and the list's second row loads a file from anywhere. A sampler's sound names its WAV files and does not contain them, so keep them where they are, or in the same folder as the sound if you want to move both.

## Automation

Any parameter on the panel, a plugin's included, can change over the pattern: a filter opening, a delay throw, a fade. Select the parameter in the panel and press `A` to give it a lane. A track has up to four lanes.

**Press:** `↑` `Tab` `↓` ×7 `A`

<!-- screen 100x24 rows 1-9 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  sounds.tvo*      ··········
 Automation · Synth         A: grid│1.1         1.2         1.3         1.4
▸1 Cutoff           hold           │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
 2 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
 3 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
 4 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·

 Cutoff at step 1: knob value 1.20 kHz

```

The grid now shows the lanes. `↑` `↓` choose a lane, `Enter` adds a point on the step under the cursor (or removes it), and `[` `]` (`{` `}` for big steps) set its value. `/` chooses whether the value holds until the next point or ramps to it.

**Press:** `Home` `Enter` `{` ×6 `End` `Enter` `}` ×12 `/`

<!-- screen 100x24 rows 1-9 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  sounds.tvo*      ··········
 Automation · Synth         A: grid│1.1         1.2         1.3         1.4
▸1 Cutoff           ramp           │ ▃  ▃  ▄  ▄  ▄  ▄  ▅  ▅  ▅  ▆  ▆  ▆  ▆  ▇  ▇  ▇
 2 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
 3 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
 4 (free)                          │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·

 Cutoff at step 16: 9.60 kHz (point)

```

The lane, the parameter it moves, belongs to the track; its points belong to the pattern. Each pattern has points of its own, and in one with none the parameter stays where its knob is. `-` removes the lane, and `A` in the grid goes back to the steps.

**Press:** `A`

Next: [3. Recording](3-recording.md).
