# 1. Your first song

From an empty project to a WAV file: a drum beat, a bass line, chords, a second pattern, a song that strings them together, and an export. It takes about fifteen minutes, and nothing in it needs a sound card you have set up beyond your speakers or headphones.

Every **Press:** line below is a set of keys to press in order. `→` ×4 means the right arrow four times; "type" means typing the text that follows. The screens are what TINVO shows at that point in a terminal of 100×24 characters; a smaller one shows fewer steps at a time and pages through them as the cursor moves.

## Start a project

Open a terminal in a folder where the song can live and run:

```bash
tinvo first.tvo
```

<!-- start first.tvo -->
<!-- screen 100x24 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  first.tvo        ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
▸ 1 Kick         Kick     m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
  2 Snare        Snare    m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
  3 Hi-hat       Hi-hat   m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
  4 Synth        Synth    m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·













── Kick · Kick ─────────────────────────────────────────────────────────── new step: C4 v100 len1 ──
 Volume            +0.0 dB   Pan                     C   Tune                +0 st
 Decay              450 ms   Punch                0.60   Click                0.30

New project; it will be saved to first.tvo
```

From the top:

- **The header**: whether it is playing, the tempo, the swing, the pattern you are editing (`A`), its length and time signature, the file name (with `*` when there are unsaved changes) and the master level meter.
- **The tracks**, one per row: number, name, instrument, mute and solo, a level meter, then the steps of the pattern. `▸` marks the selected track. A new project starts with a kick, a snare, a hi-hat and a synth.
- **The grid**: 16 steps, a 16th note each, numbered by beat (`1.1` is bar 1, beat 1). `·` is an empty step.
- **The panel** (below the line): the selected track's sound. The line also says what a new step will be (`new step: C4 v100 len1`: the note, the velocity from 1 to 127, the length in steps).
- **The status line** at the bottom: what just happened, or what went wrong.

`Space` plays the pattern over and over, and stops it. Press it whenever you want to hear where you are.

## A drum beat

The cursor is on the kick's first step. `Enter` (or `x`) puts a hit there or takes it away. A kick on every beat:

**Press:** `Enter` `→` ×4 `Enter` `→` ×4 `Enter` `→` ×4 `Enter`

The snare on beats 2 and 4. `↓` moves to the next track and `Home` to the first step:

**Press:** `↓` `Home` `→` ×4 `Enter` `→` ×8 `Enter`

And the hi-hat between the beats:

**Press:** `↓` `Home` `→` ×2 `Enter` `→` ×4 `Enter` `→` ×4 `Enter` `→` ×4 `Enter`

<!-- screen 100x24 rows 1-7 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  first.tvo*       ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
  1 Kick         Kick     m s ·····│ █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·
  2 Snare        Snare    m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ·
▸ 3 Hi-hat       Hi-hat   m s ·····│ ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·
  4 Synth        Synth    m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·

```

A step can be softer or louder: `[` and `]` change the velocity of the step under the cursor. Mistakes are cheap: `u` undoes, `U` redoes, up to 1000 steps back.

## A bass line

**Press:** `↓` `Home` `Enter`

The synth plays a C. `,` and `.` move a note down or up a semitone, `<` and `>` an octave, and `{` `}` make it shorter or longer. Make it an octave lower and four steps long:

**Press:** `<` `}` ×3

A new step copies the last one you changed, so the next notes come out low and long too. Two more, the second moved up three semitones:

**Press:** `→` ×6 `Enter` `→` ×4 `Enter` `.` ×3

<!-- screen 100x24 rows 1-7 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  first.tvo*       ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
  1 Kick         Kick     m s ·····│ █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·
  2 Snare        Snare    m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ·
  3 Hi-hat       Hi-hat   m s ·····│ ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·
▸ 4 Synth        Synth    m s ·····│C1  ·  ·  ·  ·  · C1  ·  ·  · D#1 ·  ·  ·  ·  ·

```

For melodies, the piano roll is easier to read: `v` shows the selected synth's notes by pitch. `↑` `↓` choose the pitch, `←` `→` the step, and `Enter` adds or removes a note.

**Press:** `v`

<!-- screen 100x24 rows 1-13 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  first.tvo*       ··········
 Piano roll · Synth         v: grid│1.1         1.2         1.3         1.4
                               G#1 ▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                G1 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               F#1 ▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                F1 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                E1 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               D#1 ▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  · ■■■───────── ·  ·
                                D1 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               C#1 ▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                C1 │■■■───────── ·  · ■■■───────── ·  ·  ·  ·  ·  ·
                                B0 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
── Synth · Synth · 1/2 ─────────────────────────────────────────────────── step 11: D#1 v100 len4 ──
```

**Press:** `v`

`v` again goes back to the grid.

## Chords

A second synth for chords: `a` adds a track and asks which kind (`1` is the synth). `r` renames it: `Backspace` takes away the name it has.

**Press:** `a` `1` `r` `Backspace` ×5 type `Keys` `Enter`

On its first step, a note an octave up, turned into a chord with `c` (each press: major, minor, 7, m7, maj7, sus4, then a single note again), held for the whole bar:

**Press:** `Home` `Enter` `>` `c` `}` ×15

<!-- screen 100x24 rows 1-8 -->
```text
 TINVO ■ STOP  120 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  first.tvo*       ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
  1 Kick         Kick     m s ·····│ █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·
  2 Snare        Snare    m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ·
  3 Hi-hat       Hi-hat   m s ·····│ ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·
  4 Synth        Synth    m s ·····│C1  ·  ·  ·  ·  · C1  ·  ·  · D#1 ·  ·  ·  ·  ·
▸ 5 Keys         Synth    m s ·····│C3  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·

```

The synth's sound is in the panel. `Tab` moves the cursor there, `↑` `↓` choose a parameter and `←` `→` change it (`PgUp` `PgDn` in bigger steps, `0` puts it back). A softer pad for the chords, with a lower cutoff and a slower attack:

**Press:** `Tab` `↓` ×7 `PgDn` ×2 `↓` ×8 `PgUp` ×6 `Tab`

<!-- screen 100x24 rows 15-24 -->
```text
 Osc2 wave          square   Osc2 semi           +0 st   Osc2 fine           +7 ct
 Osc mix              0.35   Cutoff             600 Hz   Resonance            0.30
 Filter            lowpass   Env amount      +2.50 oct   Flt attack         2.0 ms
 Flt decay          250 ms   Flt sustain          0.20   Flt release        200 ms
 Amp attack          62 ms   Amp decay          300 ms   Amp sustain          0.70
 Amp release        120 ms   Glide              0.0 ms   LFO wave             sine
 LFO rate          5.00 Hz   LFO>pitch           +0 st   LFO>cutoff      +0.00 oct
 LFO>level            0.00   Vel>cutoff      +0.00 oct   Pulse width          0.50

Added Synth track
```

`Tab` goes back to the grid. Chapter 2, [Sounds](2-sounds.md), goes through what the instruments can do.

## Arpeggios

A track can also play its chords a note at a time. `f` turns the panel's page, and the synth's third page is its arpeggiator. `Arp mode` turns it on and says in which order the notes come; three presses of `→` make it go up and down again:

**Press:** `f` ×2 `Tab` `→` ×3

<!-- screen 100x24 rows 20-24 -->
```text
── Keys · Synth · arpeggiator ────────────────────────────────────────── step 1: C3maj v100 len16 ──
 Volume            +0.0 dB   Pan                     C   Arp mode          up-down
 Arp rate             1/16   Arp octaves             1   Arp gate           50.0 %

Arpeggiator: held chords as runs of single notes (f: buses and master)
```

`Arp rate` is how fast the notes follow each other, `Arp octaves` repeats the chord in the octaves above, and `Arp gate` is how much of its time each note sounds: low is short and dry, `100 %` joins them. The run starts with each step and lasts as long as the step does, so a chord held for a bar fills the bar. Listen with `Space`; keys you hold on a MIDI keyboard are arpeggiated the same way.

This song keeps its chords whole, so `0` turns it off again, and `f` goes back round to the first page:

**Press:** `0` `Tab` `f` ×3

## Staying in key

The bass plays a D#, the minor third above C, and the chord an E, the major one: a semitone apart, they clash. `h` gives the project a key and a scale, to see such notes by:

**Press:** `h` type `C minor` `Enter` `v`

<!-- screen 100x24 rows 1-24 -->
```text
 TINVO ■ STOP  120 BPM sw 50% pat A ·16 1/16 4/4 C minor first.t…*  Speakers  CPU  0.0%  ··········
 Piano roll · Keys          v: grid│1.1         1.2         1.3         1.4
                                F3•│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                E3 │□□□─────────────────────────────────────────────
                               D#3•▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                D3•│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               C#3 ▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                C3•│■■■─────────────────────────────────────────────
                                B2 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               A#2•▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                                A2 │ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
                               G#2•▌ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·
── Keys · Synth · 1/2 ────────────────────────────────────────────────── step 1: C3maj v100 len16 ──
 Volume            +0.0 dB   Pan                     C   Osc1 wave             saw
 Osc2 wave          square   Osc2 semi           +0 st   Osc2 fine           +7 ct
 Osc mix              0.35   Cutoff             600 Hz   Resonance            0.30
 Filter            lowpass   Env amount      +2.50 oct   Flt attack         2.0 ms
 Flt decay          250 ms   Flt sustain          0.20   Flt release        200 ms
 Amp attack          62 ms   Amp decay          300 ms   Amp sustain          0.70
 Amp release        120 ms   Glide              0.0 ms   LFO wave             sine
 LFO rate          5.00 Hz   LFO>pitch           +0 st   LFO>cutoff      +0.00 oct
 LFO>level            0.00   Vel>cutoff      +0.00 oct   Pulse width          0.50

Scale C minor: 1 note of Keys's pattern A outside it (h, then fit, moves them)
```

The header names the scale, and shortens the rest to make room for it. In the piano roll, `•` marks the rows in the scale, and a note outside it is drawn `□□□` on red. In the grid it is on red too. Nothing is changed for you: a note outside the scale plays like any other, and often is the one you want. This one is not, so `h` and the word `fit` move the track's notes in this pattern to the nearest ones in the scale:

**Press:** `h` type `fit` `Enter`

<!-- screen 100x24 rows 24-24 -->
```text
Scale C minor: moved 1 note of Keys's pattern A into it
```

**Press:** `v`

With a scale set, `,` and `.` go from note to note of the scale instead of by semitones, a chord's notes each to their next one, so C minor becomes the scale's chord on D. `c` offers only the chords that stay in it. Drums, and samplers with a sound on each key, are left as they are. `h` takes a key with `major`, `minor`, `harmonic`, `dorian`, `mixolydian`, `pentatonic` or `minor-pentatonic`, and `off` for none.

## Tempo and swing

`t` and `T` slow down and speed up the tempo, a BPM at a time. If you have a song in your ear, tap `j` along with its beat instead: the third tap sets the tempo, and more of them make it surer. `g` and `G` add or take away swing, which delays every other 16th note for a looser feel.

**Press:** `t` ×8 `G` ×4

## Save

**Press:** `w`

<!-- screen 100x24 rows 24-24 -->
```text
Saved first.tvo
```

`w` (or `Ctrl+S`) saves to `first.tvo`; `W` saves under another name. The file is plain text, and TINVO also autosaves your unsaved changes every few seconds, so a crash costs nothing: the next start offers to bring them back.

## A second pattern

A project has 16 patterns, `A` to `P`. `y` copies the pattern, `n` goes to the next one, `Y` pastes:

**Press:** `y` `n` `Y`

Pattern `B` is now a copy of `A`, ready to become a variation: take the kick off the third beat, and add two snare hits at the end.

**Press:** `↑` ×4 `Home` `→` ×8 `Enter` `↓` `→` ×6 `Enter` `→` `Enter`

<!-- screen 100x24 rows 1-8 -->
```text
 TINVO ■ STOP  112 BPM sw 54% pat B ·16 1/16 4/4 C minor first.t…*  Speakers  CPU  0.0%  ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
  1 Kick         Kick     m s ·····│ █  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ·
▸ 2 Snare        Snare    m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  █  █
  3 Hi-hat       Hi-hat   m s ·····│ ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  █  ·
  4 Synth        Synth    m s ·····│C1  ·  ·  ·  ·  · C1  ·  ·  · D#1 ·  ·  ·  ·  ·
  5 Keys         Synth    m s ·····│C3  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·

```

`n` and `N` go back and forth between patterns. While one plays, the one you go to takes over when it ends, so you can switch between them live.

## The song

`S` opens the song view: the song is a row of entries, each playing a pattern. It starts empty. `Enter` adds the pattern you were editing; on an entry, `Enter` repeats it, and `,` `.` change its pattern.

**Press:** `N` `S` `Enter` ×4

That is `A` four times. Make the last two `B`:

**Press:** `End` `.` `←` `.`

<!-- screen 100x24 rows 1-10 -->
```text
 TINVO ■ STOP  112 BPM sw 54% pat A ·16 1/16 4/4 C minor first.t…*  Speakers  CPU  0.0%  ··········
 Song · 4 entries · 0:08 · no loop
 No markers. m names the entry under the cursor.
▸   Song        A   A   B   B
    Tempo       ·   ·   ·   ·
  1 Kick        ·   ·   ·   ·
  2 Snare       ·   ·   ·   ·
  3 Hi-hat      ·   ·   ·   ·
  4 Synth       ·   ·   ·   ·
  5 Keys        ·   ·   ·   ·
```

In the song view, `Space` plays the song from the entry under the cursor. Each track row lets a track play another pattern, or rest, in one entry (`,` `.` on its row), so the bass can sit out the first bar while the drums play. `m` names a section (`verse`, `chorus`), and `[` `]` set a loop region for working on part of a song. `S` goes back to the grid.

**Press:** `S` `w`

## Export

`e` asks for a file name. `←` `→` choose what to export (the song, the pattern, or the loop region), `Tab` the format (16-bit, 24-bit, 32-bit float) and `↑` `↓` how many times it plays:

**Press:** `e`

<!-- screen 100x24 rows 23-24 -->
```text
(←→ what, Tab format, ↑↓ repeats; .mid for MIDI)
Export [24-bit, song ×4] file: first.wav█
```

The song repeats four times unless you say otherwise; once is enough here.

**Press:** `↓` ×3 `Enter`

The status line says how long the file is, its loudness (LUFS) and its peak, and warns if anything clipped. The same export from the command line, without opening the editor:

```bash
tinvo render first.tvo first.wav --loops 1
```

`q` quits; it asks first if something is unsaved.

## What next

- [2. Sounds](2-sounds.md): the synths, drums, sampler and plugins, and automation.
- [3. Recording](3-recording.md): playing in from a MIDI keyboard, recording vocals and guitars, and fitting them to the song.
- [4. Mixing and export](4-mixing.md): levels, EQ and compression, groups, effects, the master and stems.
- `?` in the editor lists every key; [5. Troubleshooting](5-troubleshooting.md) helps when something does not work.
