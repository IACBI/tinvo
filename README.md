<a id="top"></a>
# TINVO

A keyboard-driven digital audio workstation for the terminal: zero dependencies, real-time safe, offline.

[![CI](https://github.com/IACBI/tinvo/actions/workflows/ci.yml/badge.svg)](https://github.com/IACBI/tinvo/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/IACBI/tinvo)](https://github.com/IACBI/tinvo/releases/latest)
![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange)
![Dependencies: 0](https://img.shields.io/badge/dependencies-0-brightgreen)
![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-blue)
[![License: MIT](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

**Read this in:** [English](#english) · [Türkçe](#turkce)

---
<a id="english"></a>
## English

### Overview

TINVO is a step-sequencer DAW that runs in a terminal window. Everything is written in Rust on top of the standard library alone: the synthesizer and drums, the real-time engine and the WAV writer, with the audio backends (WASAPI, ALSA, JACK, CoreAudio) called through hand-written FFI. There are no crates to download, so it builds offline. The release binary is a few megabytes (about 4 MB on Windows).

The audio callback never allocates or frees memory or waits: the one lock it touches, the MIDI input's mailbox, is only tried, never waited for. What a CLAP plugin does in the calls it gets from the audio thread is up to the plugin. WAV export renders the project with the same engine that plays it. Plugins render as fresh instances in offline mode, and what is played live is not part of the export.

https://github.com/user-attachments/assets/55b50b37-e199-4bda-8597-a55ffe1cc1c1

Making a song in TINVO, from an empty project to the finished arrangement. This is the real editor and engine: a script presses the keys and plays the MIDI notes, using sounds saved beforehand. The sound is the engine's own output, with the level evened between cuts, and repetitive steps are left out. The finished song, "You Slept Through the Coast", is [`examples/showcase.tvo`](examples/showcase.tvo); to open it: `tinvo examples/showcase.tvo`. To hear it alone: [showcase.mp3](https://github.com/IACBI/tinvo/blob/main/docs/media/showcase.mp3).

### Features

- 32 tracks, up to 64 steps per pattern, tempo 20–300 BPM, swing 50–75 %. Each pattern has its own step length (1/8, 1/8 triplets, 1/16, 1/16 triplets or 1/32) and time signature (such as 3/4, 6/8 or 7/8), which places its beat and bar lines. Song entries can set a tempo that holds or ramps to the next.
- Per step: a note or a chord of up to 4 notes, velocity, length, chance (1–100 %), ratchets (1–8 hits) and micro-timing (up to half a step early or late).
- A piano roll for melodic tracks.
- 16 patterns (A–P) and a song: a chain of up to 256 patterns with a loop region, and named markers that divide it into sections. In any entry a track can play a pattern of its own or rest. While a pattern plays on its own, the one you pick takes over when it ends.
- Automation: up to 4 lanes per track for volume, pan or any instrument or strip parameter, or a parameter of a group, a bus, the master, an insert effect or a CLAP plugin (one the plugin lets be automated), holding or ramping between points set per step.
- A channel strip on every track: high-pass, three-band EQ, compressor and antialiased drive.
- Up to 8 group buses. A track goes to a group or to the master, and a group has a stereo channel strip of its own (its compressor ducks both sides together), volume, balance, mute, sends and automation.
- Insert effects: 8 slots on every track, group and the master, 64 in a project, each holding an EQ, compressor, drive, delay, reverb, chorus, multimode filter, phaser, bit crusher, gate or a CLAP effect, in any order. Every slot can be bypassed and automated, and putting an effect in, moving, bypassing or removing it crossfades instead of clicking.
- The gate looks 1.5 ms ahead, and every other path is delayed to match, so tracks stay in time with each other, in exports and stems too.
- Sends from every track to a tempo-synced delay, an algorithmic reverb and a chorus, sidechain compression through a key bus, and a true-peak limiter on the master. Bus and master settings can be automated.
- Gain-reduction and loudness meters (momentary, short-term, integrated) while playing.
- 8-voice subtractive synth with two band-limited oscillators (pulse width, unison with detune), noise, a state-variable filter, two envelopes, glide, an LFO (to pitch, pulse width, cutoff and level; free in Hz or synced to the tempo, 1/32 to four whole notes), and velocity → cutoff. Either oscillator can play a wavetable instead: one of four built in (sine to square, a narrowing pulse, hard sync, a folding sine) or a WAV file at least two samples long loaded with `o`: one shorter than 2048 samples is a single cycle, otherwise up to 64 whole frames of 2048 samples spread over the file. The LFO, the filter envelope and the mod wheel move its position through the frames, and each table is kept at ten bandwidths, so a note plays only harmonics below Nyquist; the images that reading between stored samples adds stay about 60 dB below the harmonics they come from. A position moved fast modulates the partials, and sidebands of those near Nyquist can fold back.
- 8-voice four-operator FM synth: eight algorithms, feedback on the top operator, and a frequency ratio, detune, level, velocity response and envelope for each operator. Where an estimate (Carson's rule) of how high an operator's spectrum reaches passes 45 % of the sample rate, its modulation is turned down, and a heard operator above that fades out toward Nyquist, so high notes grow duller instead of aliasing; faint aliases can remain.
- Synthesized kick, snare, closed and open hi-hat, and clap. The closed hat chokes the open hat.
- A 16-voice sampler that plays WAV files with windowed-sinc interpolation: root note and tuning, start/end points, loop, gate or one-shot, ADSR and a filter. Besides its sample, a sampler track can lay files over the keyboard as zones, written as `zone` lines in the project file or imported from an SFZ instrument with `o`: key ranges, velocity layers, round robin in turn or at random, release samples, and a loop mode of each zone's own. A WAV file's own loop and root key (its `smpl` chunk) are read. `%` slices a track's sample, at its transients or into equal parts, into zones of one slice per key from C2 that take the place of its sample and zones: a break to play from the keyboard or the grid. Zones that all play one file, as slicing leaves them, are cut again from the whole file.
- Mixer with click-free volume, pan, mute and solo, plus peak meters.
- Undo/redo with a 1000-step history.
- Audio tracks that play WAV clips placed on the song: each clip starts at a song entry and a pulse into it, with a trim, a gain and fades that leave the file as it is. A clip plays at its file's own rate, resampled; the tempo does not stretch it, though it can be stretched to fit (below). Starting the song partway through a clip, or a loop going back into one, picks it up where it would be. One clip plays at a time on a track, the latest to start, and every cut fades over 3 ms. Exports and stems include them. The clip view (`'`) shows them along the song, a row for each audio track, drawn as how loud each plays; there a WAV file is placed at the cursor, and a clip moved, trimmed at either end (trimming the start keeps what plays where it was), faded in and out and turned up or down, each change an undo step (quick repeats on one clip make one). A clip whose file is missing shows as `?` where it starts, unless a later one starts in the same column. Long files (over about 44 s of stereo at 48 kHz) are not loaded whole but streamed from disk while they play, so only the first 65,536 frames of each clip (about 1.4 s at 48 kHz) stay in memory. If the disk falls behind a clip that is playing, the clip drops out for a moment and the status line says so; a clip the song starts in the middle of may come in a moment late. A track holds up to 256 clips, of mono or stereo files up to 192 kHz. On an audio track, outside the song view, `I` records a take while the song plays (it needs an audio output and a song; a recording ends at 2^25 frames, 11 min 39 s at 48 kHz): without a loop region the song starts from the clip view's entry (the first entry elsewhere), counted in if `count_in` is set, and plays once through. When it stops (`I` or `Space`), reaches its end or a loop goes back, the take is placed on that entry as a clip, in place of the clips that start within it, as one undo step; a take it cannot place reliably is kept as a WAV file, unplaced, and one stopped during the count-in is not kept. With `round_trip` measured (`tinvo loopback --save`) on the same devices and buffer settings, the take lands where it was played, as closely as the devices' timing allows; without it, late by the devices' latency. With a loop region set, `I` punches in: the song plays from the entry before the region (when there is one), and only the region is recorded over; a clip from before or inside it that was still playing at its end plays on after it (stopped early, a take that would cut such a clip off is kept unplaced). Each track keeps its last 256 placed takes, so a clip can be split (`|`) and each part taken from another take that holds the same stretch of the song (`;` `:`), crossfading where they meet: a comp, one undo step at a time.
- Clips that fit the song: `*` makes the clip under the cursor longer or shorter at the same pitch (to so many beats, `8`; from its own tempo to the song's, `96bpm`; or to a percentage, `110%`), `+` moves its pitch by semitones at the same length (`+3`; `2 voice` keeps the character of one voice), and `#` tunes one voice or instrument to a scale (`A minor`, `F#m`, `chromatic`). Tuning takes a strength (`80%`) and a speed: slow (`50ms`, the default) corrects notes and keeps vibrato, `0ms` is the hard effect. The work goes on in the background, its progress in the header (the same key stops it), and its result, with up to a second on either side, goes into a new WAV file beside the project that takes the clip's place as an undo step; the recording itself is never changed. Drums keep their attacks and a stereo image stays in place. A length changes to between 25 % and 400 %; a stretch does not follow a later tempo change, and stretching a stretched clip again is best done from the original (undo first).
- Text `.tvo` project files that survive a save/load round trip exactly. Saves are atomic, and older format versions still load (a save writes the newest, which an older TINVO may not open). The project holds the paths of its samples, clips and takes, not their audio: to move or share it, take those files along; in its folder or below, they are found wherever it goes.
- Autosave of new unsaved edits every 5 seconds at most, and at once when the session ends on an error. If TINVO crashes or is killed, the next start offers to recover them.
- A project is open in one TINVO session at a time: a second one is refused, naming the process that has it where it can, and a crash never leaves it locked. Where its lock file cannot be made (a read-only folder, say), the project opens anyway with a warning, and is not autosaved.
- The editor's keys, colours and mouse can be changed on a settings page (`F2`) that applies them at once, or in the settings file it writes to. Three themes are built in: a dark and a light one that look the same in every terminal, and one that takes the terminal's own colours.
- Mouse support: click steps, tracks, notes and parameters, drag to fill steps or stretch a note, turn the wheel over a value to change it.
- WAV export at 16 or 24 bit (dithered) or 32-bit float: the song, one pattern, the loop region or the part between two markers. `tinvo render --stems` also writes stems: one per heard track outside a group, and one per group a heard track plays into, each without the master's inserts and limiter. Each export reports the mix's loudness (LUFS, BS.1770), true peak and any clipping, and each stem's peak.
- Standard MIDI Files: export the song, a pattern or the loop region as notes for another program, and open a MIDI file as a new project.
- MIDI controllers: turn a knob or move a fader to give it to any parameter a lane can automate. It picks the parameter up where it stands, without a jump, and the project remembers it.
- 47 sounds to start from, from basses and electric pianos to drums, all made with TINVO's own instruments. Save a track's instrument, strip and inserts as a sound of your own, and put it on a track of any project, which keeps its notes.
- MIDI output: any track that plays notes can play an external synth or another program instead of sounding, in time with the audio, and MIDI clock keeps other gear on TINVO's tempo.
- A metronome that clicks the beats of what plays, in each pattern's time signature and along tempo changes: always, or only while recording. It is heard past the master, so it touches no meter and no limiter, and no export has it.
- Tap tempo: tap a key on the beat and the tempo follows.
- A scale for the project: the piano roll and the grid show the notes outside it, the pitch and chord keys keep to it, and one command moves a pattern's stray notes into it. What you play is never changed.
- An arpeggiator on every pitched track: a chord on a step, or keys you hold, plays as a run of single notes in time with the song: up, down, both, as played or at random, over up to four octaves. MIDI out and MIDI files get the same notes.

The roadmap is in [docs/ROADMAP.md](https://github.com/IACBI/tinvo/blob/main/docs/ROADMAP.md) and the design is described in [docs/ARCHITECTURE.md](https://github.com/IACBI/tinvo/blob/main/docs/ARCHITECTURE.md).

### Requirements

- Windows 10 or later, or macOS 11 or later. Nothing extra is needed.
- Linux: the ALSA library, which desktop distributions install (`libasound2` on Debian/Ubuntu, `alsa-lib` on Fedora); the download also needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36). JACK is optional: TINVO uses it when a server (jackd, or PipeWire's JACK) is running and you pick it.
- To build it: Rust 1.85 or newer, and on Linux the ALSA development package (`libasound2-dev`, `alsa-lib-devel`).
- A terminal of at least 64×16 characters with UTF-8 and ANSI colours (Windows Terminal, any modern Linux or macOS terminal).

### Installation

On macOS and Linux, with [Homebrew](https://brew.sh):

```bash
brew install IACBI/tap/tinvo
```

`brew upgrade tinvo` updates it.

Or download the file for your system from the [latest release](https://github.com/IACBI/tinvo/releases/latest) and unpack it; there is nothing to install. Run `tinvo` from a terminal in the unpacked folder (`.\tinvo` in PowerShell, `./tinvo` on Linux and macOS).

| System | File |
|---|---|
| Windows | `tinvo-VERSION-windows-x86_64.zip`, or `-windows-arm64.zip` on an ARM machine |
| macOS (Apple silicon and Intel) | `tinvo-VERSION-macos-universal.tar.gz` |
| Linux | `tinvo-VERSION-linux-x86_64.tar.gz`, or `-linux-arm64.tar.gz` on an ARM machine |

The programs are not signed with a paid certificate, so the first start of a downloaded file may be held up. On macOS, run `xattr -d com.apple.quarantine tinvo` in the folder; on Windows, if SmartScreen steps in, choose "More info", then "Run anyway". `SHA256SUMS` lists each file's checksum, and `gh attestation verify FILE --repo IACBI/tinvo` proves that this repository's release workflow built each archive.

Or build it yourself:

```bash
git clone https://github.com/IACBI/tinvo.git
cd tinvo
cargo install --path .
```

To build without installing, run `cargo build --release`; the binary is `target/release/tinvo` (`tinvo.exe` on Windows).

### Usage

New to TINVO? [The guide](https://github.com/IACBI/tinvo/blob/main/docs/guide/README.md) walks through a first song, the instruments, recording and mixing, with the keys to press at each step and the screens you will see.

```bash
tinvo                     # open the editor with the demo beat
tinvo song.tvo            # open a project, or start a new one at that path
tinvo render song.tvo song.wav --format 24 --loops 4
tinvo render song.tvo beat.wav --pattern B --stems
tinvo render song.tvo chorus.wav --from chorus --loops 1   # the section from marker "chorus" to the next
tinvo render song.tvo loop.wav --region --rate 44100 --format 32f
tinvo render song.tvo song.mid    # the song's notes as a Standard MIDI File
tinvo import song.mid song.tvo    # a MIDI file as a new project (or open it: tinvo song.mid)
tinvo demo demo.tvo       # write the demo project to a new file
tinvo probe 3             # check the audio device for 3 seconds
tinvo devices             # list the output devices
tinvo --device usb song.tvo        # play on the device whose id is "usb", else on the one device whose name contains it
tinvo --device jack song.tvo       # Linux: play through JACK or PipeWire's JACK
tinvo probe --device realtek --low-latency 3
tinvo loopback --input realtek     # play sweeps and hear them back: checks both devices, measures the round trip
tinvo loopback --input realtek --save  # ... and keep it as round_trip, which puts takes on audio tracks in time (measure with the devices you record with)
tinvo midi                # list the MIDI inputs and outputs
tinvo --midi keystation song.tvo   # play from that MIDI keyboard
tinvo --midi-out "synth" song.tvo  # send MIDI-out tracks there (and the clock, with midi_clock = on)
tinvo inputs              # list the audio input devices
tinvo record take.wav 10  # record 10 seconds from the default input
tinvo plugins             # list the CLAP plugins installed (--rescan reads every file it finds again)
tinvo bench               # measure rendering speed
tinvo bench --check       # fail if a scenario is over its time budget
tinvo fuzz wav --seconds 600       # fuzz the WAV reader for 10 minutes
tinvo fuzz midi --check bad.mid    # check one file, such as a saved failure
tinvo sfz piano.sfz       # what the sampler plays of an SFZ instrument, and what it leaves out
tinvo stretch loop.wav slow.wav 96bpm 84bpm  # take a recording from one tempo to another at the same pitch (or 150%: to that much of its length)
tinvo transpose vox.wav up.wav +3 voice      # three semitones up at the same length, the voice's character kept
tinvo tune vox.wav tuned.wav A minor         # tune one voice to a scale (80%: less strongly, 0ms: a hard effect)
tinvo slice break.wav     # where the slicer cuts a sample (t 80 for fainter hits, 16 for that many equal parts, 2 to 64)
tinvo settings            # check the settings file and print every key and colour
tinvo --settings my.conf song.tvo  # use the keys and colours in my.conf
tinvo --help              # the commands and their options
tinvo --version
```

The editor stays on the system default unless told otherwise, follows it when it changes on Windows and macOS (on Linux, ALSA's `default` plays wherever it is set to), and reconnects by itself if the device disappears. It also opens the first MIDI input it finds (on Linux, a device's before the ALSA sequencer's Midi Through, which only passes on what other programs send it): notes play the selected track, and with step entry on (`R`) they write steps at the cursor. The sustain pedal holds notes, the pitch bend wheel bends synths, FM synths and samplers by their `Bend range` (2 semitones unless set), and the mod wheel moves the synth parameter its `Mod wheel` names (the cutoff unless set) up toward its maximum. All Notes Off ends a channel's notes as their release would. All Sound Off stops the instruments the channel plays within a few milliseconds, pattern notes and release tails included (effect tails ring out; a plugin is sent a choke, a MIDI-out track only its key releases). `H` gives a track a MIDI channel of its own, which plays it whichever track is selected; the other channels play the selected track, and several tracks on one channel play together. `C` records what you play while a pattern or the song plays: each note lands on its nearest step, and the whole take is one undo step. `I` records from the audio input into the selected sampler track and loads the take when you press it again; on an audio track it records a take while the song plays (see audio tracks above).

`Z` chooses a MIDI output, and `V` sends the selected track (one that plays notes) there instead of sounding it: on its MIDI channel, or channel 1, and drums as General MIDI notes on channel 10. Notes leave when their audio would be heard, and muting the track ends them. With `midi_clock = on` the output also gets MIDI clock, Start, Stop and Continue with the song position, so a drum machine or another sequencer follows TINVO's tempo; turned on while playing, the clock starts with the next Play. `midi_delay` sends everything a little later (up to 50 ms) when the output sounds before TINVO's audio does.

A MIDI file (format 0 or 1) opens as a new, unsaved project: each MIDI track and channel becomes a synth track, and the General MIDI drums on channel 10 become kick, snare, clap and hat tracks. Notes land on the nearest 16th-note step with their timing kept as micro-timing, a step holds a chord of up to four notes, and the file is cut into patterns of whole bars that the song plays in order, a repeated stretch reusing its pattern. The tempo comes from the file, and later tempo changes become tempo points from the bar line they fall on, or the next one. Export (`e` with a file name ending in `.mid`, or `tinvo render` to a `.mid` file) writes each heard track's notes on the steps TINVO plays them from, with swing, micro-timing, ratchets and each song entry's tempo (chance does not filter it: a step below 100 % is written every time); drums go to channel 10, and tracks without a MIDI channel of their own take the free ones in turn.

`tinvo plugins` lists the CLAP plugins in CLAP's standard folders and in the folders `CLAP_PATH` names: each one's name, version, vendor, what it is (instrument, effect…), id and file. Each file is read in a short-lived process of its own, so a plugin that crashes or hangs while it starts is listed as not loaded, with the reason, and TINVO carries on. What was read is kept in a cache and read again when the file's size or modification time changes. A scan has a time limit; it counts the files it did not get to, and leaves them for a later scan. `tinvo render` plays the plugins a project file names (`track plugin <id>`, `insert 0 plugin <id>`), each made for offline rendering; a plugin that is not installed or cannot load stops it with the plugin's name.

In the editor, `a` `8` adds a track playing a CLAP instrument chosen from a list, and `&` on the inserts page puts a CLAP effect in the selected slot. The editor reads the installed plugins in the background when it starts; until then, and for plugins that are not installed, the project keeps them as written: a missing instrument is silent and a missing insert passes its input on. `&` also lists what could not play and why, and export plays the plugins as `tinvo render` does. A plugin's parameters are on the panel: a plugin track's on the instrument page, an insert's on a page of its own (`Enter` on its slot on the inserts page, `f` goes back). `←` `→` change one, `A` gives it a lane and undo takes a change back. Each plugin's state is saved with the project. `c` on those pages, or on a plugin's slot on the inserts page, opens the plugin's own window (floating if the plugin floats one, otherwise inside a window TINVO opens for it), and `c` again closes it. On Linux, embedded plugin windows need X11. A knob turned there marks the project unsaved and shows on the panel, unless an automation lane holds that parameter (the panel then shows the lane's base).

The main keys in the editor, as they are by default (press `?` for the full list, which shows your own keys):

| Key | Action |
|---|---|
| `Space` | play / stop |
| `Tab` | switch between the step grid and the parameter panel |
| arrow keys | move the cursor, or select and adjust a parameter |
| `Enter` `x` | toggle a step |
| `,` `.` / `<` `>` | pitch down / up by a semitone (with a scale set, to its next note) / an octave |
| `[` `]` / `{` `}` | velocity / length |
| `-` `=` / `/` | chance / ratchets |
| `(` `)` | move the step earlier / later |
| `c` | cycle a single note and the chords maj, min, 7, m7, maj7, sus4; with a scale set, the chords in it |
| `v` | piano roll for the track (`↑` `↓` pitch, `Enter` adds or removes a note); its last line shows what the track plays in each song entry |
| `u` `U` | undo / redo (also `Ctrl+Z` / `Ctrl+Y`) |
| `t` `T` / `g` `G` / `l` `L` | tempo / swing / pattern length |
| `j` | tap the tempo: press on each beat, at least three times |
| `h` | the project's key and scale (`A minor`, `F# dorian`, `off`); add `fit` to move the notes of the track's pattern into it |
| `b` `B` | shorter / longer steps for the pattern (1/8 to 1/32) |
| `k` `K` / `J` | fewer / more beats to the pattern's bar / the beat's note value (/4, /8, /16, /2) |
| `n` `N` | next / previous pattern |
| `y` `Y` `X` | copy / paste / clear the pattern |
| `'` | clip view: the song across in columns (a 16th each, `/` for 1/32 up to a whole note), audio tracks down (`←` `→` column, `↑` `↓` track, `Enter` place a WAV clip, in place of one starting there, `Del` remove it, `,` `.` move it, `[` `]` its start, `{` `}` its end, `(` `)` fade-in, `<` `>` fade-out, `-` `=` gain, `PgUp` `PgDn` previous / next clip, `Space` play from the cursor's entry, `\|` split it at the cursor, `;` `:` the same stretch from the next / previous take, `*` stretch it, `+` transpose it, `#` tune it, `I` record a take) |
| `S` | song view: entries across, tracks down (`←` `→` entry, `↑` `↓` the song's row or a track's, `,` `.` the entry's pattern, or on a track row (not an audio track's) its own pattern, the entry's or a rest; `Enter` repeat, `Del` remove the entry or make the track follow it, `[` `]` loop, `m` name a marker, `PgUp` `PgDn` previous / next marker, `=` loop the section, `{` `}` the entry's tempo point, `0` remove it, `/` hold or ramp between points) |
| `f` | parameter panel: instrument, channel strip and sends, arpeggiator, the track's group, buses and master, insert effects |
| `,` `.` `<` `>` `-` `;` | on the inserts page: the slot's previous / next effect, move it a slot earlier / later, empty the slot, show the track's, its group's or the master's chain |
| `&` | CLAP plugins: on the inserts page, an effect for the slot; elsewhere, a new track playing an instrument; and what could not play |
| `Enter` | on the inserts page: the parameters of the plugin in the slot |
| `c` | in the panel: open or close the plugin's own window (on a plugin track's instrument page, a plugin's page, or its slot on the inserts page) |
| `A` | automate the selected parameter (panel) / show the automation lanes (grid) |
| `*` | in the panel: give the selected parameter the next knob or fader moved on the MIDI controller; `*` again takes it off |
| in the automation view | `↑` `↓` lane, `Enter`/`x` add or remove a point, `[` `]` `{` `}` its value, `/` hold or ramp, `-` free the lane |
| `a` `D` `r` `m` `s` | add (`1`-`7` built-in, `8` a CLAP plugin, `9` the FM synth, `0` an audio track), delete, rename, mute, solo a track |
| `i` `d` | send the track to the next group (from the last, back to the master); a new group for it |
| `E` `Q` `F` | rename, mute or delete the track's group (its tracks go to the master) |
| `H` | the MIDI channel (1–16) that plays the track (not an audio track) whichever is selected; empty for none |
| `o` | load a WAV file, or import an SFZ instrument, into a sampler track (`a` `7` adds one); on a synth track, load a WAV file as its wavetable |
| `$` | sounds: put one of TINVO's or your own on the track, or save the track's instrument, strip and inserts as one |
| `%` | slice the sampler track's sample: `t` at its transients (`t 80` finds fainter ones), or 2–64 equal parts |
| `O` | choose the audio output and input devices (`←` `→` switch pages, `Tab` toggles low-latency output) |
| `I` | record from the audio input into the sampler track (`I` again stops and loads the take), or onto the audio track while the song plays (`I` again stops and places it) |
| `M` | choose the MIDI input |
| `Z` | choose the MIDI output |
| `V` | send the track (one that plays notes) to the MIDI output instead of sounding it; `V` again plays it here |
| `R` | step entry: MIDI keys write the step at the cursor (keys held together make a chord) |
| `C` | record notes from the MIDI keyboard while a pattern or the song plays (from a stop it starts playback, after a count-in if one is set); `C` again stops |
| `!` | metronome on or off, for this session |
| `w` `W` `e` | save, save as, export WAV (or MIDI, to a `.mid` file) |
| `F2` `P` | settings: keys, colours and the mouse |
| `q` | quit |

In a text prompt (a file name, a track name, a sample path), `←` `→`, `Home`, `End`, `Backspace` and `Del` edit at the cursor, `Enter` accepts and `Esc` or `Ctrl+C` cancels; in the export prompt `←` `→` choose what to export instead, `Tab` the WAV format and `↑` `↓` the repeats (a MIDI file takes up to 32). A list (devices, MIDI ports, sounds, plugins) closes with `Esc`, the quit key or the key that shows that list (`O`, `M`, `Z`, `$`, `&`), so `Ctrl+C` closes one only while it is bound to one of those. On Linux and macOS a paste goes into the prompt without its line breaks, tabs and other control characters, up to the prompt's 4096 bytes; it never runs keys. When text is cut, the prompt line says so (`[4096 bytes, full]`, or `[paste cut]` for a paste longer than 8192 bytes). An export writes only a `.wav` or `.mid` (`.midi`) file, never the project or one of its samples, clips or takes, and a WAV export is refused while a sample the project plays, or (unless it exports a pattern) a clip, is missing or still loading.

The mouse works too. A click toggles a step, selects a track, or mutes and solos it on its `m` and `s` columns (shown `M` and `S` while on; the keys are `m` and `s`, while `M` and `S` open MIDI input and the song view); in the piano roll it adds or removes a note, in the automation view a point, and on their song line it opens the pattern the track plays in that entry. Clicking the scale in the top bar opens its prompt. Dragging across a track's steps fills or clears them, and dragging from a piano-roll note sets its length. The wheel changes the value under the pointer: tempo, swing, pattern, length, step length and beats to the bar in the top bar, a parameter, a point, a song entry or its tempo point. The right button only moves the cursor, or resets a parameter. To select text in the terminal, hold Shift (in most terminals) or set `mouse = off`.

### Configuration

Keys and colours are read from `tinvo.conf`: in `%APPDATA%\tinvo` on Windows, `~/Library/Application Support/tinvo` on macOS, and `$XDG_CONFIG_HOME/tinvo` (usually `~/.config/tinvo`) on Linux. The file needs only the lines you want to change:

```ini
[keys]
undo = u ctrl+z
left = z left
pattern_shorter =

[theme]
base = light
cursor = black on bright-cyan bold

[options]
mouse = off
record_mode = replace
```

An action listed under `[keys]` gets exactly the keys given; an empty value leaves it with none. `base` picks a built-in theme: `default` (dark) and `light` bring their own background and colours, and `terminal` uses the background and the 16 colours your terminal is set to. Each role's style is `[colour] [on colour] [bold]`, where a colour is a name, a palette index `0`–`255` or `#rrggbb`. `tinvo settings` checks the file and prints every action and role with its current value, so its output is a full settings file to start from. A mistake stops TINVO before it starts and says what is wrong: the line, or for one key given to two actions that work in the same view, the key and both actions. Answers to questions (`y`, `n`, `Esc`) and editing in text prompts always use the same keys. `mouse = off` leaves the mouse to the terminal. `record_mode` (`overdub` or `replace`), `record_timing` (`keep` or `quantize`) and `count_in` (`off`, `1` or `2` bars) set how `C` records notes; overdub adds to the steps, replace keeps only what the last pass over each step played. `midi_clock` (`off` or `on`) sends MIDI clock and transport to the MIDI output, and `midi_delay` (`0`, `5`, `10`, `20`, `30` or `50` ms) sends everything to it that much later. `round_trip` (`0` to `1000` milliseconds, `0` until measured) is the time from TINVO handing audio to the output to the input handing it back; `tinvo loopback --save` measures and sets it, and a take recorded onto an audio track is moved that much earlier. It holds for the devices and buffer settings it was measured with; measure again after changing them. It is set in the file or by `tinvo loopback --save` (which needs the input and output at one rate), not on the settings page; `count_in` also counts in a take onto an audio track. `metronome` (`off`, `record` or `on`) is what a session starts with: `record` clicks only while `C` records notes or a take goes onto an audio track, and `!` turns the click on, or back to the setting (off, if that is `on`). `trusted_servers` (names with a space between, set in the file only) matters on Windows: files that a project, a sound or an SFZ instrument names on another computer, such as `\\nas\music\kick.wav`, are always opened if `nas` is listed. Otherwise TINVO connects there only if the project is on that server, you typed a path on it, or you say yes when it asks at the start.

The settings page (`F2` or `P`) does the same without leaving the editor. It has three tabs, Keys, Colours and Options (`←` `→` or `Tab`). `Enter` adds a key to an action (press the key next) or changes a colour or option, `Del` removes an action's last key, `r` puts back the default and `Esc` closes the page. A change works at once. When the page closes, the changes are written into the settings file, keeping its comments, every line that did not change and whatever another TINVO session saved there meanwhile; a file that no longer reads is left alone. The page will not take the last key from the settings page itself or from quit.

### Contributing

Bug reports and pull requests are welcome. See [CONTRIBUTING.md](https://github.com/IACBI/tinvo/blob/main/CONTRIBUTING.md) for the rules, including the zero-dependency rule. A change has to pass `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` and `cargo test --release`. A change to a reader (projects, WAV and MIDI files, SFZ instruments), the slicer or the edit model should also survive a few minutes of `tinvo fuzz <target>`. Everyone taking part follows the [code of conduct](https://github.com/IACBI/tinvo/blob/main/CODE_OF_CONDUCT.md).

Found a security problem? Please report it privately, as [SECURITY.md](https://github.com/IACBI/tinvo/blob/main/SECURITY.md) describes, not in an issue.

### License

MIT. See [LICENSE](LICENSE). Author: 𝓐.𝓒.𝓑

[⬆ Back to top](#top)

---
<a id="turkce"></a>
## Türkçe

### Genel Bakış

TINVO, terminal penceresinde çalışan, adım sıralayıcı (step sequencer) tabanlı bir DAW. Synth ve davullar, gerçek zamanlı motor ve WAV yazıcı Rust'ın standart kütüphanesinden başka hiçbir şey kullanmadan yazıldı. Ses altyapıları (WASAPI, ALSA, JACK, CoreAudio) elle yazılmış FFI ile çağrılıyor. İndirilecek tek bir crate yok, bu yüzden internet olmadan da derleniyor. Release binary'si birkaç megabayt (Windows'ta yaklaşık 4 MB).

Ses callback'i hiçbir zaman bellek ayırmaz, belleği serbest bırakmaz ve beklemez: dokunduğu tek kilit, MIDI girişinin posta kutusununki, yalnızca denenir, hiç beklenmez. Bir CLAP eklentisinin ses thread'inden aldığı çağrılarda ne yaptığı ise eklentiye kalmış. WAV dışa aktarma projeyi, onu çalan motorun aynısıyla render eder. Eklentiler offline modda çalışan yeni örneklerle işlenir, canlı çalınanlar dosyaya girmez.

https://github.com/user-attachments/assets/9e8ad886-1e25-409d-97fa-19c4ebaf92c7

TINVO'da bir şarkının boş projeden bitmiş düzenlemeye kadar yapılışı. Görünen, gerçek editör ve motor: tuşlara bir script basıyor, MIDI notalarını da o çalıyor; sesler önceden kaydedilmişti. Duyulan ses motorun kendi çıkışı, yalnızca kesmeler arasında seviyesi dengelendi; tekrar eden adımlar atlandı. Bitmiş şarkı "You Slept Through the Coast", [`examples/showcase.tvo`](examples/showcase.tvo) dosyasında; açmak için: `tinvo examples/showcase.tvo`. Yalnızca sesi dinlemek için: [showcase.mp3](https://github.com/IACBI/tinvo/blob/main/docs/media/showcase.mp3).

### Özellikler

- 32 kanal, pattern başına 64'e kadar adım, 20–300 BPM tempo, %50–75 swing. Her pattern'in kendi adım uzunluğu (1/8, 1/8 triole, 1/16, 1/16 triole ya da 1/32) ve ölçüsü (3/4, 6/8, 7/8 gibi) var; vuruş ve ölçü çizgileri buna göre çizilir. Şarkı girişleri kendi tempolarını koyabilir; tempo bir sonrakine kadar sabit kalır ya da ona doğru kayar.
- Her adımda bir nota ya da en fazla 4 notalık akor, velocity, uzunluk, olasılık (%1–100), ratchet (1–8 vuruş) ve mikro zamanlama (yarım adıma kadar erken ya da geç).
- Melodik kanallar için piyano rulosu.
- 16 pattern (A–P) ve şarkı: döngü bölgesi olan, en fazla 256 pattern'lik bir zincir. İsimli marker'lar şarkıyı bölümlere ayırır. Her girişte bir kanal kendi pattern'ini çalabilir ya da susabilir. Tek bir pattern çalarken seçtiğin pattern, çalan bitince devreye girer.
- Otomasyon: her kanalda ses seviyesi, pan, herhangi bir enstrüman ya da kanal şeridi parametresi, ya da bir grubun, bus'ın, master'ın, insert efektinin veya CLAP eklentisinin (eklentinin otomasyona açtığı) bir parametresi için en fazla 4 şerit. Adım adım konan noktalar arasında değer ya sabit kalır ya da kayarak geçer.
- Her kanalda bir kanal şeridi (channel strip): high-pass, üç bantlı EQ, kompresör ve aliasing'i bastırılmış drive.
- En fazla 8 grup bus'ı. Bir kanal ya bir gruba ya da master'a gider; grubun kendi stereo kanal şeridi (kompresörü iki tarafı birlikte bastırır), ses seviyesi, balansı, mute'u, send'leri ve otomasyonu vardır.
- Insert efektleri: her kanalda, grupta ve master'da 8 slot, projede toplam 64. Her slota EQ, kompresör, drive, delay, reverb, chorus, çok modlu filtre, phaser, bit crusher, gate ya da bir CLAP efekti konur, sıra serbesttir. Her slot bypass edilebilir ve otomasyona bağlanabilir; efekt eklemek, taşımak, bypass etmek ya da kaldırmak tıklama yapmaz, yumuşak geçişle olur.
- Gate 1,5 ms ileriyi dinler; diğer yollar da aynı kadar geciktirilir, böylece kanallar birbirine göre kaymaz. Export'ta ve stem'lerde de öyle.
- Her kanaldan tempoya bağlı bir delay'e, algoritmik bir reverb'e ve chorus'a send, key bus üzerinden sidechain kompresyon, master'da true-peak limiter. Bus ve master ayarları otomasyona bağlanabilir.
- Çalarken gain reduction ve loudness göstergeleri (momentary, short-term, integrated).
- 8 sesli subtractive synth: iki band-limited osilatör (pulse width, detune'lu unison), noise, state-variable filtre, iki zarf, glide, LFO (pitch, pulse width, cutoff ve seviyeye; Hz cinsinden serbest ya da tempoya bağlı, 1/32'den dört birliğe kadar) ve velocity → cutoff. Osilatörlerden biri ya da ikisi wavetable da çalabilir: dört hazır tablodan biri (sinüsten kareye, daralan pulse, hard sync, katlanan sinüs) ya da `o` ile yüklenen, en az iki sample uzunluğunda bir WAV dosyası: 2048 sample'dan kısa bir dosya tek bir dalga döngüsüdür, değilse dosyaya yayılmış en fazla 64 tam frame'dir (her biri 2048 sample). Tablodaki konumu LFO, filtre zarfı ve mod wheel gezdirir. Her tablo on ayrı bant genişliğinde saklanır, bu yüzden bir nota yalnızca Nyquist'in altında kalan harmonikleri çalar; saklanan sample'ların arasından okumanın eklediği yansımalar, geldikleri harmoniğin yaklaşık 60 dB altında kalır. Konum hızlı gezdirilirse harmonikleri modüle eder; Nyquist'e yakın olanların yan bantları geri katlanabilir.
- 8 sesli, 4 operatörlü FM synth: sekiz algoritma, en üstteki operatörde feedback, her operatörün kendi frekans oranı, detune'u, seviyesi, velocity tepkisi ve zarfı. Bir operatörün spektrumunun tahmini üst sınırı (Carson kuralı) sample rate'in %45'ini aşarsa modülasyonu kısılır, bunun üstünde duyulan bir operatör de Nyquist'e doğru söner; yüksek notalar aliasing yapmak yerine matlaşır, yine de zayıf aliasing kalabilir.
- Sentezlenmiş kick, snare, kapalı ve açık hi-hat, clap. Kapalı hat açık hat'i susturur (choke).
- WAV dosyalarını windowed-sinc interpolasyonla çalan 16 sesli sampler: kök nota ve akort, başlangıç/bitiş noktası, loop, gate ya da one-shot, ADSR ve filtre. Bir sampler kanalı kendi sample'ının yanında dosyaları klavyeye bölge olarak da yayabilir; bölgeler proje dosyasında `zone` satırlarıdır ya da `o` ile bir SFZ enstrümanından alınır: tuş aralıkları, velocity katmanları, sırayla ya da rastgele round robin, release sample'ları ve her bölgenin kendi loop modu. WAV dosyasının kendi loop noktaları ve kök notası (`smpl` chunk'ı) da okunur. `%` kanalın sample'ını transient'lerinden ya da eşit parçalara böler; dilimler kanalın sample'ının ve bölgelerinin yerini alır ve her biri C2'den başlayarak bir tuşa düşer, böylece bir break klavyeden ya da grid'den çalınır. Hepsi tek bir dosyayı çalan bölgeler (dilimlemenin bıraktığı gibi) yeniden dosyanın tamamından kesilir.
- Mikserde tıklamasız ses seviyesi, pan, mute ve solo; tepe seviye göstergeleri.
- 1000 adımlık geri al / yinele.
- Şarkıya yerleştirilen WAV kliplerini çalan ses kanalları: her klip bir şarkı girişinde, o girişin bir pulse'ında başlar. Kırpma, gain ve fade'ler dosyaya dokunmaz. Klip dosyanın kendi sample rate'inde, yeniden örneklenerek çalar; tempo onu kendiliğinden esnetmez, ama şarkıya uyması için esnetilebilir (aşağıda). Şarkı bir klibin ortasından başlarsa ya da loop bir klibin içine dönerse klip olması gereken yerden devam eder. Bir kanalda aynı anda tek klip çalar, en son başlayan; her kesme 3 ms'lik bir fade ile yapılır. Export ve stem'ler bunları da içerir. Klip görünümü (`'`) klipleri şarkı boyunca, her ses kanalı için bir satırda, ne kadar yüksek çaldıklarıyla gösterir; orada imlecin olduğu yere bir WAV dosyası yerleştirilir, klip taşınır, iki ucundan kırpılır (başını kırpmak çalan sesi yerinde bırakır), fade-in ve fade-out alır, sesi açılıp kısılır. Her değişiklik bir undo adımıdır (aynı klipte art arda hızlı değişiklikler tek adım sayılır). Dosyası bulunamayan klip, aynı sütunda daha sonra başlayan bir klip yoksa başladığı yerde `?` olarak görünür. Uzun dosyalar (48 kHz stereo'da yaklaşık 44 saniyeden uzun olanlar) belleğe bütün olarak yüklenmez, çalarken diskten okunur; böylece bellekte her klibin yalnızca ilk 65.536 karesi (48 kHz'te yaklaşık 1,4 saniye) tutulur. Disk çalmakta olan bir klibe yetişemezse klip bir anlığına susar ve durum satırı bunu bildirir; şarkı bir klibin ortasından başlatılırsa klip bir an geç girebilir. Bir kanala en fazla 256 klip sığar; dosyaları mono ya da stereo, en çok 192 kHz olabilir. Şarkı görünümü dışında bir ses kanalındayken `I` şarkı çalarken bir take kaydeder (ses çıkışı ve şarkı gerekir; bir kayıt 2^25 karede, 48 kHz'te 11 dk 39 sn'de biter): loop bölgesi yoksa şarkı klip görünümündeki girişten (başka yerde ilk girişten) başlar, `count_in` ayarlıysa önce sayılır ve sonuna kadar bir kez çalar. Şarkı durunca (`I` ya da `Space`), sonuna gelince ya da loop geri dönünce take o girişe klip olarak yerleşir, içinde başlayan kliplerin yerini alır ve tek bir undo adımı olur; güvenilir biçimde yerleştirilemeyen take WAV dosyası olarak saklanır, yerleştirilmez; sayım sırasında durdurulan take saklanmaz. `round_trip` aynı cihazlar ve buffer ayarlarıyla ölçülmüşse (`tinvo loopback --save`) take, cihazların zamanlamasının izin verdiği ölçüde çalındığı yere oturur; ölçülmemişse cihazların gecikmesi kadar geç düşer. Loop bölgesi ayarlıysa `I` punch-in yapar: şarkı (varsa) bölgeden önceki girişten başlar ve yalnızca bölgenin üstüne kaydedilir; bölgeden önce ya da bölgenin içinde başlayıp bölgenin sonunda hâlâ çalan klip, bölgeden sonra çalmaya devam eder (bölge bitmeden durdurulan take böyle bir klibi kesecekse yerleştirilmeden saklanır). Her kanal yerleştirilen son 256 take'i saklar: bir klip bölünüp (`|`) her parçası, şarkının aynı kısmını içeren başka bir take'ten alınabilir (`;` `:`); parçalar birleştikleri yerde crossfade yapar. Böylece comp, her adımı bir undo olarak kurulur.
- Şarkıya uyan klipler: `*` imleçteki klibi perdesini değiştirmeden uzatır ya da kısaltır (vuruş sayısına, `8`; kendi temposundan şarkınınkine, `96bpm`; ya da bir yüzdeye, `110%`), `+` uzunluğunu değiştirmeden perdesini yarım seslerle kaydırır (`+3`; `2 voice` tek bir sesin karakterini korur), `#` ise tek bir vokali ya da enstrümanı bir gama akort eder (`A minor`, `F#m`, `chromatic`). Akordun gücü (`80%`) ve hızı ayarlanır: yavaşı (`50ms`, varsayılan) notaları düzeltip vibratoyu bırakır, `0ms` sert efekttir. İşlem arka planda sürer, ilerlemesi üst satırda görünür (aynı tuş durdurur). Sonuç, iki yanından en çok birer saniyeyle birlikte projenin yanında yeni bir WAV dosyasına yazılır ve tek bir undo adımı olarak klibin yerini alır; kaydın kendisi hiç değişmez. Davullar ataklarını korur, stereo görüntü yerinde kalır. Uzunluk % 25 ile % 400 arasında değişir. Esnetilen klip sonraki bir tempo değişikliğini takip etmez; yeniden esneteceksen önce undo ile orijinaline dön.
- Kaydet/aç döngüsünde hiçbir değeri değiştirmeyen metin tabanlı `.tvo` proje dosyaları. Kayıtlar atomik, eski format sürümleri de açılıyor (kaydedince en yeni formatla yazılır, eski bir TINVO bunu açamayabilir). Projede sample, klip ve take'lerin sesi değil yolları durur: projeyi taşırken ya da paylaşırken o dosyaları da yanına al; projenin klasöründe ya da altındaysalar her yerde bulunurlar.
- Kaydedilmemiş yeni değişikliklerin otomatik yedeği: en fazla 5 saniyede bir, oturum bir hatayla biterse de hemen. TINVO çökerse ya da öldürülürse, bir sonraki açılışta bu değişiklikleri geri yüklemeyi önerir.
- Bir proje aynı anda tek bir TINVO oturumunda açık olur. İkinci oturum reddedilir; projeyi tutan sürecin numarası okunabiliyorsa o da söylenir. Çökme projeyi kilitli bırakmaz. Kilit dosyası oluşturulamazsa (örneğin salt okunur bir klasörde) proje bir uyarıyla yine de açılır, ama otomatik yedeği alınmaz.
- Editörün tuşları, renkleri ve faresi, değişikliği anında uygulayan bir ayar sayfasından (`F2`) ya da bu sayfanın yazdığı ayar dosyasından değiştirilebilir. Üç hazır tema var: her terminalde aynı görünen koyu ve açık temalar, bir de terminalin kendi renklerini kullanan.
- Fare desteği: adımlara, kanallara, notalara ve parametrelere tıkla; sürükleyerek adımları doldur ya da bir notayı uzat; bir değerin üstünde tekerleği çevirerek onu değiştir.
- 16 veya 24 bit (dither'lı) ya da 32-bit float WAV dışa aktarma: şarkının tamamı, tek bir pattern, döngü bölgesi ya da iki marker arası. `tinvo render --stems` ayrıca stem de yazar: duyulan ve gruba girmeyen her kanal ayrı dosyaya, duyulan bir kanalın girdiği her grup da tek dosyaya; stem'lerde master'ın insert'leri ve limiter'ı yoktur. Her dışa aktarmada miksin loudness'ı (LUFS, BS.1770), true peak'i ve varsa clipping, her stem'in de tepe seviyesi raporlanır.
- Standard MIDI File: şarkı, bir pattern ya da döngü bölgesi başka bir programa nota olarak aktarılabilir; bir MIDI dosyası da yeni bir proje olarak açılabilir.
- MIDI kontrol cihazları: otomasyona bağlanabilen her parametreye bir knob ya da fader atanır; atamak için onu çevirmek yeterlidir. Parametreyi bulunduğu değerden devralır, ses sıçramaz; hangi knob'un neyi değiştirdiği projede saklanır.
- Bas ve elektrikli piyanodan davullara, TINVO'nun kendi enstrümanlarıyla yapılmış 47 hazır ses. Bir kanalın enstrümanını, kanal şeridini ve insert'lerini kendi sesin olarak kaydedip istediğin projede bir kanala yükleyebilirsin; kanalın notaları yerinde kalır.
- MIDI çıkışı: nota çalan her kanal kendi sesi yerine harici bir synth'i ya da başka bir programı, sesle aynı zamanda çalabilir; MIDI clock da diğer cihazları TINVO'nun temposunda tutar.
- Çalan şeyin vuruşlarını veren metronom: her pattern'in kendi ölçüsüne ve tempo değişimlerine uyar, sürekli ya da yalnızca kayıt sırasında çalar. Master'dan sonra eklenir; ne göstergeleri ne limiter'ı etkiler, dışa aktarılan dosyalara da girmez.
- Tempoyu vurarak ayarlama: vuruşlarda bir tuşa basarsın, tempo sana uyar.
- Projeye bir gam seçersin: piyano rulosu ve ızgara gam dışındaki notaları gösterir, perde ve akor tuşları gamın içinde kalır, tek komutla bir pattern'deki gam dışı notalar gama taşınır. Çaldığın notalara dokunmaz.
- Davul dışında nota çalan her kanalda arpejatör: bir adıma koyduğun akor ya da klavyede basılı tuttuğun tuşlar şarkının temposunda tek tek çalınır; yukarı, aşağı, gidip gelerek, bastığın sırayla ya da rastgele, dört oktava kadar. MIDI çıkışına ve MIDI dosyalarına da aynı notalar gider.

Yol haritası [docs/ROADMAP.md](https://github.com/IACBI/tinvo/blob/main/docs/ROADMAP.md), mimari [docs/ARCHITECTURE.md](https://github.com/IACBI/tinvo/blob/main/docs/ARCHITECTURE.md) dosyasında (İngilizce).

### Gereksinimler

- Windows 10 ve üstü ya da macOS 11 ve üstü için ek bir şey gerekmez.
- Linux: masaüstü dağıtımlarında kurulu gelen ALSA kütüphanesi (Debian/Ubuntu'da `libasound2`, Fedora'da `alsa-lib`); hazır sürüm için ayrıca glibc 2.35 veya üstü (Ubuntu 22.04, Debian 12, Fedora 36). JACK isteğe bağlı: bir sunucu (jackd ya da PipeWire'ın JACK'i) çalışıyorsa ve onu seçersen TINVO JACK üzerinden çalar.
- Kaynaktan derlemek için Rust 1.85 veya üstü, Linux'ta ayrıca ALSA geliştirme paketi (`libasound2-dev`, `alsa-lib-devel`).
- En az 64×16 karakterlik, UTF-8 ve ANSI renk destekli bir terminal (Windows Terminal ya da güncel herhangi bir Linux/macOS terminali).

### Kurulum

macOS ve Linux'ta [Homebrew](https://brew.sh) ile:

```bash
brew install IACBI/tap/tinvo
```

Güncellemek için `brew upgrade tinvo` yeterli.

Homebrew kullanmıyorsan [son sürümden](https://github.com/IACBI/tinvo/releases/latest) sistemine uyan dosyayı indirip aç, kurulum gerekmez. Açtığın klasörde bir terminalden `tinvo`'yu çalıştır (PowerShell'de `.\tinvo`, Linux ve macOS'ta `./tinvo`).

| Sistem | Dosya |
|---|---|
| Windows | `tinvo-VERSION-windows-x86_64.zip`, ARM bir makinede `-windows-arm64.zip` |
| macOS (Apple silicon ve Intel) | `tinvo-VERSION-macos-universal.tar.gz` |
| Linux | `tinvo-VERSION-linux-x86_64.tar.gz`, ARM bir makinede `-linux-arm64.tar.gz` |

Programlar ücretli bir sertifikayla imzalanmadığı için sistem, indirdiğin dosyayı ilk açılışta engelleyebilir. macOS'ta klasörün içinde `xattr -d com.apple.quarantine tinvo` çalıştır; Windows'ta SmartScreen çıkarsa "Ek bilgi", ardından "Yine de çalıştır" de. Dosyaların sağlama toplamları `SHA256SUMS` içinde; `gh attestation verify FILE --repo IACBI/tinvo` da her arşivi bu deponun release workflow'unun derlediğini kanıtlar.

Kendin derlemek istersen:

```bash
git clone https://github.com/IACBI/tinvo.git
cd tinvo
cargo install --path .
```

Kurmadan derlemek için `cargo build --release` yeterli; binary `target/release/tinvo` konumunda oluşur (Windows'ta `tinvo.exe`).

### Kullanım

TINVO'ya yeni misin? [Rehber](https://github.com/IACBI/tinvo/blob/main/docs/guide/README.md) (İngilizce) ilk şarkıyı, enstrümanları, kaydı ve miksi adım adım anlatıyor; her adımda basılacak tuşlar ve göreceğin ekranlar da içinde.

```bash
tinvo                     # editörü demo ritimle aç
tinvo song.tvo            # bir projeyi aç ya da o yolda yeni bir proje başlat
tinvo render song.tvo song.wav --format 24 --loops 4
tinvo render song.tvo beat.wav --pattern B --stems
tinvo render song.tvo chorus.wav --from chorus --loops 1   # "chorus" marker'ından bir sonrakine kadarki bölüm
tinvo render song.tvo loop.wav --region --rate 44100 --format 32f
tinvo render song.tvo song.mid    # şarkının notaları, Standard MIDI File olarak
tinvo import song.mid song.tvo    # bir MIDI dosyasından yeni proje (ya da doğrudan aç: tinvo song.mid)
tinvo demo demo.tvo       # demo projeyi yeni bir dosyaya yaz
tinvo probe 3             # ses cihazını 3 saniye dene
tinvo devices             # çıkış cihazlarını listele
tinvo --device usb song.tvo        # id'si "usb" olan cihazda, yoksa adında "usb" geçen tek cihazda çal
tinvo --device jack song.tvo       # Linux: JACK ya da PipeWire'ın JACK'i üzerinden çal
tinvo probe --device realtek --low-latency 3
tinvo loopback --input realtek     # sweep'ler çalıp geri dinle: iki cihazı da dener, gidiş-dönüş gecikmesini ölçer
tinvo loopback --input realtek --save  # ... ve round_trip olarak sakla: ses kanalına alınan take'ler zamanına oturur (kayıtta kullandığın cihazlarla ölç)
tinvo midi                # MIDI giriş ve çıkışlarını listele
tinvo --midi keystation song.tvo   # o MIDI klavyeden çal
tinvo --midi-out "synth" song.tvo  # MIDI-out kanallarını oraya gönder (midi_clock = on ise clock'u da)
tinvo inputs              # ses giriş cihazlarını listele
tinvo record take.wav 10  # varsayılan girişten 10 saniye kaydet
tinvo plugins             # kurulu CLAP eklentilerini listele (--rescan bulduğu her dosyayı yeniden okur)
tinvo bench               # render hızını ölç
tinvo bench --check       # bir senaryo süre bütçesini aşarsa hata ver
tinvo fuzz wav --seconds 600       # WAV okuyucuyu 10 dakika fuzz'la
tinvo fuzz midi --check bad.mid    # tek bir dosyayı, örneğin kaydedilmiş bir hatayı, dene
tinvo sfz piano.sfz       # sampler'ın bir SFZ enstrümanından neyi çaldığı, neyi dışarıda bıraktığı
tinvo stretch loop.wav slow.wav 96bpm 84bpm  # bir kaydı perdesini değiştirmeden bir tempodan diğerine taşı (150%: uzunluğunun o kadarına)
tinvo transpose vox.wav up.wav +3 voice      # aynı uzunlukta üç yarım ses yukarı, vokalin karakteri korunarak
tinvo tune vox.wav tuned.wav A minor         # tek bir sesi bir gama akort et (80%: daha hafif, 0ms: sert efekt)
tinvo slice break.wav     # dilimleyicinin bir sample'ı nereden kestiği (daha zayıf vuruşlar için t 80, o kadar eşit parça için 16; 2 ile 64 arası)
tinvo settings            # ayar dosyasını denetle, her tuşu ve rengi yazdır
tinvo --settings my.conf song.tvo  # my.conf'taki tuşları ve renkleri kullan
tinvo --help              # komutlar ve seçenekleri
tinvo --version
```

Başka bir cihaz seçilmedikçe editör sistemin varsayılan çıkışını kullanır. Windows ve macOS'ta varsayılan değişince onu takip eder (Linux'ta ALSA'nın `default` cihazı nereye ayarlıysa oraya çalar). Cihaz kaybolursa kendi kendine yeniden bağlanır. Bulduğu ilk MIDI girişini de açar (Linux'ta, ALSA sequencer'ın yalnızca başka programların gönderdiğini aktaran Midi Through'undan önce bir cihazınkini): çalınan notalar seçili kanalda duyulur, adım girişi açıkken (`R`) imlecin olduğu adıma yazılır. Sustain pedalı notaları tutar, pitch bend tekerleği synth'i, FM synth'i ve sampler'ı `Bend range` kadar büker (ayarlanmadıysa 2 yarım ses), mod tekerleği de synth'te `Mod wheel` ile seçilen parametreyi (ayarlanmadıysa cutoff) en yüksek değerine doğru götürür. All Notes Off bir MIDI kanalının notalarını bırakılmış gibi sonlandırır. All Sound Off ise o kanalın çaldığı enstrümanları, pattern notaları ve release kuyrukları dahil birkaç milisaniyede susturur (efekt kuyrukları çalmaya devam eder; eklentiye choke gönderilir, MIDI-out kanalına yalnızca tuş bırakmaları gider). `H` ile bir kanala kendi MIDI kanalı verilir; o MIDI kanalı, seçili kanal hangisi olursa olsun onu çalar. Diğer MIDI kanalları seçili kanalı çalar, aynı MIDI kanalındaki birden çok kanal birlikte çalar. `C` ise bir pattern ya da şarkı çalarken çaldıklarını kaydeder: her nota en yakın adıma düşer, kaydın tamamı tek bir undo adımıdır. `I` ses girişinden seçili sampler kanalına kayıt alır; tekrar basınca kayıt durur ve kanala yüklenir. Ses kanalında ise şarkı çalarken bir take kaydeder (yukarıdaki ses kanalları maddesine bakın).

`Z` bir MIDI çıkışı seçer, `V` de seçili kanalı (nota çalan bir kanalsa) kendi sesi yerine oraya gönderir: kendi MIDI kanalından ya da 1. kanaldan; davullar 10. kanalda General MIDI notaları olarak gider. Notalar, sesleri duyulacağı anda çıkar; kanal mute edilince notaları da biter. `midi_clock = on` ile çıkışa MIDI clock, Start, Stop ve şarkı konumuyla Continue da gider, böylece bir davul makinesi ya da başka bir sequencer TINVO'nun temposunu takip eder; çalarken açılırsa clock bir sonraki Play ile başlar. Çıkış TINVO'nun sesinden önce duyuluyorsa `midi_delay` her şeyi biraz geciktirir (en fazla 50 ms).

Bir MIDI dosyası (format 0 ya da 1) kaydedilmemiş yeni bir proje olarak açılır: her MIDI track'i ve kanalı bir synth kanalı olur, 10. kanaldaki General MIDI davulları da kick, snare, clap ve hat kanallarına dönüşür. Notalar en yakın 16'lık adıma düşer, zamanlamaları micro-timing olarak korunur; bir adımda en fazla dört notalık akor olur. Dosya tam ölçülerden oluşan pattern'lere bölünür, şarkı bunları sırayla çalar; tekrar eden bir bölüm aynı pattern'i kullanır. Tempo dosyadan gelir; sonraki tempo değişiklikleri denk geldikleri ölçü çizgisinden, ölçü ortasındaysa bir sonrakinden başlayan tempo noktaları olur. Dışa aktarma (`e` ile `.mid` uzantılı bir dosya adı ya da `.mid` dosyasına `tinvo render`), duyulan her kanalın notalarını TINVO'nun onları çaldığı adımlara yazar: swing, micro-timing, ratchet ve her şarkı girişinin temposuyla (olasılık dışa aktarmayı süzmez: %100'ün altındaki bir adım her seferinde yazılır). Davullar 10. kanala gider; kendi MIDI kanalı olmayan kanallar boştaki MIDI kanallarını sırayla alır.

`tinvo plugins`, CLAP'in standart klasörlerinde ve `CLAP_PATH` ile verilen klasörlerde kurulu CLAP eklentilerini listeler: her birinin adını, sürümünü, üreticisini, ne olduğunu (instrument, effect…), id'sini ve dosyasını. Her dosya kısa ömürlü, ayrı bir süreçte okunur; açılırken çöken ya da takılan bir eklenti, nedeni belirtilerek "yüklenemedi" diye listelenir ve TINVO çalışmaya devam eder. Okunanlar önbellekte tutulur; dosyanın boyutu ya da değişme zamanı değişince yeniden okunur. Taramanın bir süre sınırı var; sırası gelmeyen dosyaları sayar ve sonraki bir taramaya bırakır. `tinvo render`, proje dosyasının adını verdiği eklentileri (`track plugin <id>`, `insert 0 plugin <id>`) çevrimdışı render için açarak çalar; kurulu olmayan ya da açılamayan bir eklenti, adıyla birlikte render'ı durdurur.

Editörde `a` `8`, listeden seçilen bir CLAP enstrümanını çalan bir kanal ekler; insert sayfasında `&`, seçili slota bir CLAP efekti koyar. Editör açılırken kurulu eklentileri arka planda okur; o bitene kadar ve kurulu olmayan eklentiler için proje onları yazıldığı gibi tutar: eksik bir enstrüman ses çıkarmaz, eksik bir insert girişini olduğu gibi geçirir. `&` ayrıca neyin çalamadığını ve nedenini listeler; export da eklentileri `tinvo render` gibi çalar. Eklentinin parametreleri paneldedir: eklenti çalan bir kanalınkiler enstrüman sayfasında, bir insert'ünkiler kendi sayfasında (insert sayfasında slotunun üstünde `Enter`, geri dönmek için `f`). `←` `→` değeri değiştirir, `A` ona bir şerit verir, undo değişikliği geri alır. Her eklentinin durumu projeyle birlikte kaydedilir. Bu sayfalarda ya da insert sayfasında eklentinin slotunda `c`, eklentinin kendi penceresini açar (eklenti kendi penceresini ayrı açabiliyorsa öyle, yoksa TINVO'nun onun için açtığı bir pencerenin içinde); `c` yeniden kapatır. Linux'ta gömülü eklenti pencereleri X11 gerektirir. Orada çevrilen bir düğme projeyi kaydedilmemiş yapar ve panelde görünür; o parametreyi bir otomasyon şeridi tutuyorsa panel şeridin taban değerini gösterir.

Editördeki temel tuşlar, varsayılan halleriyle (tam liste için `?`; orada senin tuşların görünür):

| Tuş | İşlev |
|---|---|
| `Space` | çal / durdur |
| `Tab` | adım ızgarası ile parametre paneli arasında geçiş |
| ok tuşları | imleci gezdir; panelde parametre seç ve ayarla |
| `Enter` `x` | adımı aç / kapat |
| `,` `.` / `<` `>` | perdeyi yarım ton (gam seçiliyse gamın bir sonraki notasına) / oktav düşür, yükselt |
| `[` `]` / `{` `}` | velocity / uzunluk |
| `-` `=` / `/` | olasılık / ratchet |
| `(` `)` | adımı erkene / geçe kaydır |
| `c` | tek nota ile maj, min, 7, m7, maj7, sus4 akorları arasında dolaş; gam seçiliyse gamın içindeki akorlar arasında |
| `v` | kanalın piyano rulosu (`↑` `↓` perde, `Enter` nota ekler ya da siler); son satırı kanalın her şarkı girişinde ne çaldığını gösterir |
| `u` `U` | geri al / yinele (`Ctrl+Z` / `Ctrl+Y` de olur) |
| `t` `T` / `g` `G` / `l` `L` | tempo / swing / pattern uzunluğu |
| `j` | tempoyu vurarak ayarla: her vuruşta bir kez, en az üç kez bas |
| `h` | projenin tonu ve gamı (`A minor`, `F# dorian`, `off`); sonuna `fit` eklersen kanalın bu pattern'deki notaları gama taşınır |
| `b` `B` | pattern'in adımlarını kısaltır / uzatır (1/8'den 1/32'ye) |
| `k` `K` / `J` | pattern'in ölçüsünde vuruş sayısını azaltır / artırır / vuruşun nota değerini değiştirir (/4, /8, /16, /2) |
| `n` `N` | sonraki / önceki pattern |
| `y` `Y` `X` | pattern'i kopyala / yapıştır / temizle |
| `'` | klip görünümü: şarkı yan yana sütunlarda (her biri bir 16'lık, `/` ile 1/32'den tam notaya), ses kanalları alt alta (`←` `→` sütun, `↑` `↓` kanal, `Enter` WAV klip yerleştir (orada başlayan klibin yerine), `Del` klibi sil, `,` `.` taşı, `[` `]` başı, `{` `}` sonu, `(` `)` fade-in, `<` `>` fade-out, `-` `=` gain, `PgUp` `PgDn` önceki / sonraki klip, `Space` imlecin girişinden çal, `\|` imleçte böl, `;` `:` aynı kısmı sonraki / önceki take'ten al, `*` esnet, `+` transpoze et, `#` akort et, `I` take kaydet) |
| `S` | şarkı görünümü: girişler yan yana, kanallar alt alta (`←` `→` giriş, `↑` `↓` şarkı satırı ya da bir kanalın satırı, `,` `.` girişin pattern'i, kanal satırında ise (ses kanalı değilse) kanalın kendi pattern'i, girişinki ya da sus; `Enter` tekrarla, `Del` girişi sil ya da kanalı girişe uydur, `[` `]` döngü, `m` marker koy, `PgUp` `PgDn` önceki / sonraki marker, `=` bölümü döngüye al, `{` `}` girişin tempo noktası, `0` noktayı sil, `/` noktalar arasında sabit tut ya da kaydır) |
| `f` | parametre paneli: enstrüman, kanal şeridi ve send'ler, arpejatör, kanalın grubu, buslar ve master, insert efektleri |
| `,` `.` `<` `>` `-` `;` | insert sayfasında: slottaki önceki / sonraki efekt, efekti bir slot öne / arkaya taşı, slotu boşalt, kanalın, grubunun ya da master'ın zincirini göster |
| `&` | CLAP eklentileri: insert sayfasında slot için bir efekt; başka yerde, bir enstrüman çalan yeni bir kanal; ve neyin çalamadığı |
| `Enter` | insert sayfasında: slottaki eklentinin parametreleri |
| `c` | panelde: eklentinin kendi penceresini açar ya da kapatır (eklenti çalan kanalın enstrüman sayfasında, eklentinin sayfasında ya da insert sayfasında slotunda) |
| `A` | seçili parametreyi otomasyona al (panel) / otomasyon şeritlerini göster (ızgara) |
| `*` | panelde: MIDI kontrol cihazında oynatılan ilk knob ya da fader'ı seçili parametreye ata; tekrar `*` atamayı kaldırır |
| otomasyon görünümünde | `↑` `↓` şerit, `Enter`/`x` nokta ekle ya da sil, `[` `]` `{` `}` değeri, `/` sabit ya da kayan, `-` şeridi boşalt |
| `a` `D` `r` `m` `s` | kanal ekle (`1`-`7` hazır enstrümanlar, `8` bir CLAP eklentisi, `9` FM synth, `0` ses kanalı), sil, yeniden adlandır, mute, solo |
| `i` `d` | kanalı sıradaki gruba gönder (sonuncudan sonra master'a döner); kanal için yeni grup aç |
| `E` `Q` `F` | kanalın grubunu yeniden adlandır, mute et ya da sil (kanalları master'a gider) |
| `H` | kanalı (ses kanalı hariç), seçili olmasa da çalan MIDI kanalı (1–16); boş bırakılırsa yok |
| `o` | sampler kanalına WAV dosyası yükle ya da SFZ enstrümanı al (`a` `7` sampler kanalı ekler); synth kanalında bir WAV dosyasını wavetable olarak yükle |
| `$` | sesler: TINVO'nun ya da kendi seslerinden birini kanala yükle, ya da kanalın enstrümanını, kanal şeridini ve insert'lerini ses olarak kaydet |
| `%` | sampler kanalının sample'ını dilimle: `t` transient'lerinden (`t 80` daha zayıflarını da bulur) ya da 2–64 eşit parçaya |
| `O` | ses çıkış ve giriş cihazlarını seç (`←` `→` sayfa değiştirir, `Tab` düşük gecikmeli çıkışı açıp kapatır) |
| `I` | ses girişinden sampler kanalına kayıt al (tekrar `I` durdurup kanala yükler) ya da şarkı çalarken ses kanalına kaydet (tekrar `I` durdurup klibi yerleştirir) |
| `M` | MIDI girişini seç |
| `Z` | MIDI çıkışını seç |
| `V` | kanalı (nota çalan bir kanalsa) kendi sesi yerine MIDI çıkışına gönder; tekrar `V` yeniden burada çalar |
| `R` | adım girişi: MIDI tuşları imleçteki adımı yazar (birlikte basılan tuşlar akor olur) |
| `C` | bir pattern ya da şarkı çalarken MIDI klavyeden nota kaydet (durmuşken çalmayı başlatır, ayarlıysa önce count-in verir); tekrar `C` durdurur |
| `!` | metronomu bu oturum için aç ya da kapat |
| `w` `W` `e` | kaydet, farklı kaydet, WAV (ya da `.mid` dosyasına MIDI) dışa aktar |
| `F2` `P` | ayarlar: tuşlar, renkler ve fare |
| `q` | çık |

Bir metin isteminde (dosya adı, kanal adı, sample yolu) `←` `→`, `Home`, `End`, `Backspace` ve `Del` imlecin olduğu yerde düzenler; `Enter` onaylar, `Esc` ya da `Ctrl+C` vazgeçer. Export isteminde ise `←` `→` neyin dışa aktarılacağını, `Tab` WAV formatını, `↑` `↓` tekrar sayısını seçer (bir MIDI dosyası en fazla 32 tekrar alır). Bir liste (cihazlar, MIDI portları, sesler, plugin'ler) `Esc`, çıkış tuşu ya da o listeyi gösteren tuşla (`O`, `M`, `Z`, `$`, `&`) kapanır; yani `Ctrl+C` bir listeyi yalnızca bunlardan birine atanmışken kapatır. Linux ve macOS'ta yapıştırılan metin; satır sonları, sekmeler ve diğer kontrol karakterleri atılarak, istemin 4096 baytına kadar isteme girer, hiçbir tuşu çalıştırmaz. Metin kesildiğinde istem satırı bunu gösterir (`[4096 bytes, full]` ya da 8192 bayttan uzun bir yapıştırmada `[paste cut]`). Export yalnızca `.wav` ya da `.mid` (`.midi`) dosyası yazar; projenin kendisinin ya da kullandığı bir sample, klip ya da take dosyasının üzerine yazmaz. Projenin çaldığı bir sample ya da (tek pattern dışa aktarılmıyorsa) bir klip eksikse veya hâlâ yükleniyorsa WAV export'u reddedilir.

Fare de çalışır. Tıklamak bir adımı açıp kapatır, bir kanalı seçer ya da `m` ve `s` sütunlarında onu susturur, solo yapar (açıkken `M` ve `S` görünür; tuşları `m` ve `s`, çünkü `M` ve `S` MIDI girişini ve şarkı görünümünü açar); piyano rulosunda nota, otomasyon görünümünde nokta ekler ya da siler; bu iki görünümün şarkı satırında ise kanalın o girişte çaldığı pattern'i açar. Üst çubuktaki gama tıklamak istemini açar. Bir kanalın adımları üzerinde sürüklemek onları doldurur ya da temizler; piyano rulosunda bir notadan sürüklemek uzunluğunu ayarlar. Tekerlek, işaretçinin altındaki değeri değiştirir: üst çubukta tempo, swing, pattern, uzunluk, adım uzunluğu ve ölçüdeki vuruş sayısı, bir parametre, bir nokta, bir şarkı girişi ya da tempo noktası. Sağ tuş yalnızca imleci oraya götürür ya da parametreyi varsayılanına döndürür. Terminalde metin seçmek için Shift'e basılı tut (çoğu terminalde) ya da `mouse = off` yap.

### Yapılandırma

Tuşlar ve renkler `tinvo.conf` dosyasından okunur: Windows'ta `%APPDATA%\tinvo`, macOS'te `~/Library/Application Support/tinvo`, Linux'ta `$XDG_CONFIG_HOME/tinvo` (genellikle `~/.config/tinvo`) klasöründe. Dosyaya sadece değiştirmek istediğin satırları yazman yeterli:

```ini
[keys]
undo = u ctrl+z
left = z left
pattern_shorter =

[theme]
base = light
cursor = black on bright-cyan bold

[options]
mouse = off
record_mode = replace
```

`[keys]` altında yazılan bir eylem yalnızca verilen tuşlara bağlanır; değeri boş bırakılırsa hiç tuşu kalmaz. `base` hazır temalardan birini seçer: `default` (koyu) ve `light` kendi arka planını ve renklerini getirir, `terminal` ise terminalinde ayarlı arka planı ve 16 rengi kullanır. Her rolün stili `[renk] [on renk] [bold]` biçimindedir; renk bir isim, `0`–`255` arası palet numarası ya da `#rrggbb` olabilir. `tinvo settings` dosyayı denetler ve bütün eylemleri ve rolleri şu anki değerleriyle yazdırır; çıktısı başlamak için hazır, eksiksiz bir ayar dosyasıdır. Dosyada bir hata varsa TINVO açılmadan durur ve sorunu söyler: hatalı satırı, ya da aynı görünümde çalışan iki eyleme aynı tuş verildiyse o tuşu ve iki eylemi. Sorulara verilen cevaplar (`y`, `n`, `Esc`) ve metin kutularındaki düzenleme tuşları sabittir. `mouse = off` fareyi terminale bırakır. `record_mode` (`overdub` ya da `replace`), `record_timing` (`keep` ya da `quantize`) ve `count_in` (`off`, `1` ya da `2` ölçü), `C` ile nota kaydının nasıl yapılacağını belirler: overdub adımlara ekler, replace her adımda yalnızca son geçişte çalınanı tutar. `midi_clock` (`off` ya da `on`) MIDI çıkışına clock ve transport gönderir, `midi_delay` (`0`, `5`, `10`, `20`, `30` ya da `50` ms) da çıkışa giden her şeyi o kadar geciktirir. `round_trip` (`0`–`1000` milisaniye, ölçülene kadar `0`) TINVO'nun sesi çıkışa vermesinden girişin onu geri vermesine kadar geçen süredir; `tinvo loopback --save` ölçüp yazar, ses kanalına alınan take o kadar öne alınır. Yalnızca ölçüldüğü cihazlar ve buffer ayarları için geçerlidir; bunlar değişince yeniden ölç. Ayarlar sayfasında görünmez; dosyaya elle ya da `tinvo loopback --save` ile yazılır (bunun için giriş ve çıkış aynı sample rate'te olmalıdır). `count_in`, ses kanalına alınan take'i de sayarak başlatır. `metronome` (`off`, `record` ya da `on`) oturumun nasıl başlayacağını söyler: `record` yalnızca `C` ile nota ya da ses kanalına take kaydederken çalar. `!` metronomu açar, tekrar basınca ayardaki hâline döndürür (ayar `on` ise kapatır). `trusted_servers` (aralarında boşlukla sunucu adları, yalnızca dosyada) Windows içindir: bir projenin, sesin ya da SFZ enstrümanının gösterdiği `\\nas\music\kick.wav` gibi başka bir bilgisayardaki dosyalar, `nas` bu listedeyse her zaman açılır. Listede değilse TINVO oraya ancak proje o sunucudaysa, oradaki bir yolu siz yazdıysanız ya da açılışta sorduğunda evet derseniz bağlanır.

Ayar sayfası (`F2` ya da `P`) aynı işi editörden çıkmadan yapar. Üç sekmesi var: Keys, Colours ve Options (`←` `→` ya da `Tab`). `Enter` bir eyleme tuş ekler (ardından tuşa bas) ya da bir rengi veya seçeneği değiştirir, `Del` eylemin son tuşunu siler, `r` varsayılanı geri getirir, `Esc` sayfayı kapatır. Değişiklik anında çalışır. Sayfa kapanınca değişiklikler ayar dosyasına yazılır; dosyadaki yorumlar, değişmeyen satırlar ve bu arada başka bir TINVO oturumunun kaydettikleri olduğu gibi kalır. Artık okunamayan bir dosyaya dokunulmaz. Sayfa, ayar sayfasının ve çıkışın son tuşunu silmeye izin vermez.

### Katkı

Hata bildirimleri ve pull request'ler memnuniyetle karşılanır. Sıfır bağımlılık kuralı dahil tüm kurallar [CONTRIBUTING.md](https://github.com/IACBI/tinvo/blob/main/CONTRIBUTING.md) dosyasında (İngilizce). Her değişiklik `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` ve `cargo test --release` adımlarından geçmeli. Bir okuyucuya (projeler, WAV ve MIDI dosyaları, SFZ enstrümanları), dilimleyiciye ya da düzenleme modeline dokunan bir değişiklik birkaç dakikalık `tinvo fuzz <target>` çalışmasından da sağ çıkmalı. Projeye katılan herkes [davranış kurallarına](https://github.com/IACBI/tinvo/blob/main/CODE_OF_CONDUCT.md) (İngilizce) uyar.

Bir güvenlik açığı mı buldun? Lütfen issue açma; [SECURITY.md](https://github.com/IACBI/tinvo/blob/main/SECURITY.md) dosyasında anlatıldığı gibi gizli olarak bildir.

### Lisans

MIT. Ayrıntılar [LICENSE](LICENSE) dosyasında. Yazar: 𝓐.𝓒.𝓑

[⬆ Başa Dön](#top)
