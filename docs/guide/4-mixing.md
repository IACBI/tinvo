# 4. Mixing and export

Each track runs through a channel strip, then into a group or straight to the master; sends feed three shared effects; the master ends in a limiter. All of it is on the panel's pages, which `f` turns.

<!-- start demo -->
The examples use the demo beat that `tinvo` opens with no file. Select the bass:

**Press:** `↓` ×5

## Levels

Every page starts with the track's `Volume` and `Pan`. `m` and `s` mute and solo the selected track (or click its `m` and `s` columns), and the `Level` column shows how loud each track plays. The master's meter is at the right of the header; keep its peaks below the top.

## The channel strip

**Press:** `f`

<!-- screen 100x24 rows 15-24 -->
```text
── Bass · Synth · channel strip · comp GR  0.0 dB ────────────────────────── step 1: C2 v120 len3 ──
 Volume            -3.0 dB   Pan                     C   HP freq             20 Hz
 Low freq           120 Hz   Low gain          +0.0 dB   Mid freq         1.00 kHz
 Mid gain          +0.0 dB   Mid Q                0.70   High freq        8.00 kHz
 High gain         +0.0 dB   Comp thresh      -20.0 dB   Comp ratio           3.00
 Comp attack        5.0 ms   Comp release       120 ms   Makeup            +3.0 dB
 Comp key          key bus   Drive             +4.0 dB   Send delay        -inf dB
 Send reverb       -inf dB   Send chorus       -inf dB   Key send          -inf dB

Channel strip: high-pass, EQ, compressor, drive, sends (f: arpeggiator)
```

In the order the sound goes through it:

- **High-pass** (`HP freq`): cuts the lows below it. Most tracks other than kick and bass are cleaner with it at 80 to 150 Hz.
- **EQ**: a low shelf, a mid band with its own width (`Mid Q`), and a high shelf, each with its frequency and gain.
- **Compressor**: above `Comp thresh`, the level is turned down by `Comp ratio` (1 is off), as fast as `Comp attack` and back as slowly as `Comp release`; `Makeup` brings the level back up. The title shows how much it is turning down (`comp GR`).
- **Drive**: warm saturation, oversampled so it does not alias.
- **Sends**: how much of the track goes to the delay, reverb and chorus buses (`-inf dB` is none), and to the key bus.

**Sidechain.** `Key send` sends a track to the key bus, and `Comp key` set to `key bus` makes a track's compressor listen to it instead of to the track itself. The demo does this: the kick sends to the key bus at full level, and the bass's compressor (on the screen above) is keyed to it, so the bass ducks under every kick.

After the strip comes the arpeggiator's page, on the tracks that have one ([chapter 1](1-first-song.md#arpeggios)).

## Groups

A group sums several tracks before the master, with a strip, volume, mutes and sends of its own: all the drums through one compressor, say. `d` makes a new group for the selected track, `i` sends it to the next group (from the last, back to the master), and the group's page (`f`) has its strip. `E` renames the group, `Q` mutes it and `F` deletes it (its tracks go back to the master). A project has up to 8 groups.

**Press:** `↑` ×5 `d` `↓` `i` `↓` `i` `↓` `i` `↓` `i`

<!-- screen 100x24 rows 1-9 -->
```text
 TINVO ■ STOP  92 BPM  swing 50%  pattern A · 16 steps of 1/16 in 4/4  untitled*         ··········
  # Track        Type     M S Level│1.1         1.2         1.3         1.4
  1 G1 Kick      Kick     m s ·····│ █  ·  ·  ·  ·  ·  █  ·  ·  ·  █  ·  ·  ·  ·  ·
  2 G1 Snare     Snare    m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ▄
  3 G1 Hat       Hi-hat   m s ·····│ █  ·  ▆  ·  █  ·  ▆  ·  █  ·  ▆  ·  █  ·  ▆  ·
  4 G1 Open hat  Open hat m s ·····│ ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ·  ▆  ·
▸ 5 G1 Clap      Clap     m s ·····│ ·  ·  ·  ·  █  ·  ·  ·  ·  ·  ·  ·  █  ·  ·  ·
  6 Bass         Synth    m s ·····│C2  ·  ·  ·  ·  · C2  ·  ·  · D#2 ·  ·  · G1  ·

```

`G1` before a name shows the group the track plays into.

## Buses and master

**Press:** `↓` `f` ×2

<!-- screen 100x24 rows 17-24 -->
```text
── Buses & master (all tracks) · limiter GR  0.0 dB · M   -   S   -   I   -   LUFS ─────────────────
 Delay time           1/8D   Delay feedback     35.0 %   Delay tone       6.00 kHz
 Delay mode      ping-pong   Delay return      +0.0 dB   Reverb decay       1.20 s
 Reverb damping   7.00 kHz   Reverb predelay     20 ms   Reverb return     +0.0 dB
 Chorus rate       0.80 Hz   Chorus depth       3.0 ms   Chorus return     +0.0 dB
 Limiter                on   Ceiling           -1.0 dB   Lim. release       100 ms

Buses and master: delay, reverb, limiter (f: insert effects)
```

The delay (synced to the tempo, ping-pong or not), the reverb and the chorus that the sends feed, each with its return level, and the master's limiter. With the limiter on, nothing passes its `Ceiling`, measured as true peak, as streaming services do. The title shows the limiter's gain reduction and the loudness while playing: momentary (`M`), short-term (`S`) and integrated (`I`), in LUFS. Streaming services play music at about -14 LUFS integrated.

## Insert effects

**Press:** `f`

Every track, group and the master has eight slots for effects, in any order. With the cursor in the panel (`Tab`) on a slot, `.` and `,` choose its effect: EQ, compressor, drive, delay, reverb, chorus, filter, phaser, bit crusher or gate. `&` puts a CLAP plugin there instead. A built-in effect's parameters appear right after its slot; `Enter` on a plugin's slot opens the plugin's. `<` `>` move an effect in the chain, `-` empties the slot and `;` shows the group's and the master's chains. Putting an effect in, moving or removing it crossfades, so you can do it while the song plays.

On the bass, a compressor in the first slot, after the strip:

**Press:** `Tab` `.` ×2 `Tab`

<!-- screen 100x24 rows 17-24 -->
```text
── Bass · inserts, after the strip · 1 effect ────────────────────────────── step 1: C2 v120 len3 ──
 1 Compressor           on   Comp thresh       +0.0 dB   Comp ratio           1.00
 Comp attack         10 ms   Comp release       120 ms   Makeup            +0.0 dB
 Comp key              own   2 -                 empty   3 -                 empty
 4 -                 empty   5 -                 empty   6 -                 empty
 7 -                 empty   8 -                 empty

Bass slot 1: Compressor
```

The gate looks 1.5 ms ahead to catch the start of a hit; TINVO delays every other path by as much, so tracks stay in time with each other, in exports too.

## Automating the mix

Any parameter on these pages can have an automation lane, as chapter 2 shows: a send that throws one word into the delay, a filter on the master for a breakdown, a fade-out.

## Export

`e` exports the song, a pattern or the loop region to a WAV file (16-bit or 24-bit with dither, or 32-bit float), or to a MIDI file when the name ends in `.mid`. The status line then gives the loudness, the true peak, and a warning with the count if any samples clipped. From the command line, `tinvo render` does the same, and more:

```bash
tinvo render song.tvo song.wav --loops 1               # the song, once
tinvo render song.tvo chorus.wav --loops 1 --from chorus # one section, from its marker
tinvo render song.tvo song.wav --loops 1 --stems        # and one file per track and group
tinvo render song.tvo song.wav --loops 1 --format 16 --rate 44100 # for a CD
```

Stems come only from the command line: `--stems` writes, next to the mix, one file for each track that is heard outside a group and one for each group, for mixing elsewhere or for a mastering engineer. Stems leave out the master's inserts and limiter.

Next: [5. Troubleshooting](5-troubleshooting.md).
