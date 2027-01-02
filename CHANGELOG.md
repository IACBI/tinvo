# Changelog

All notable changes to TINVO are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

Author: 𝓐.𝓒.𝓑

## [Unreleased]

## [0.34.0] - 2027-01-02

On Windows, a project no longer makes your computer connect to another one without asking. Nothing changes on Linux and macOS, and the project format is unchanged (24).

### Added
- `trusted_servers` in the settings file: the servers whose files a project, a sound or an SFZ instrument may always name, such as `trusted_servers = nas`.

### Changed
- On Windows, a project or an SFZ instrument that names a file on another computer (`\\server\share\kick.wav`) no longer makes Windows connect there by being opened. Opening a project, the editor names the servers and asks first. `tinvo render` cannot ask and stops, saying why; an SFZ instrument or a sound loaded in the editor, and `tinvo sfz`, go without such samples, and an instrument that includes such a file does not load. Nothing changes for a project that is on that server itself, a path you type, a server in `trusted_servers`, or a drive letter such as `Z:`.

### Security
- A project or an SFZ instrument from someone else could make Windows connect to a computer of its choice, and sign you in there, as soon as it was opened, rendered or compared with an export's name.

## [0.33.1] - 2027-01-01

Themes with colours and a background of their own, and fixes from a review of the whole project after 0.33.0. The project format is unchanged (24).

### Added
- A `terminal` theme, which keeps to your terminal's background and its own 16 colours. It looks as the default theme did until now.

### Changed
- The `default` and `light` themes have colours and a background of their own, so they look the same in every terminal and can be read in all of them. The old look of `default` is now `base = terminal` (`F2`, Colours), which is made for a dark background; the old `light`, which took the terminal's background, is gone. Colours you set yourself stay as they are; the new role `canvas` is the background. A settings file made from all of `tinvo settings` names every colour. With the old `default` it opens as `terminal`, and choosing another theme replaces its colours; with the old `light`, delete its colour lines to get the new ones.
- These no longer differ by colour alone: in the grid a chord is bold and a step that may not play is underlined, the piano roll draws such a step lighter, and the clip view marks muted tracks with `M` and underlines the loop.
- The level meters of tracks below each other no longer run into one block.
- An empty project's bottom line shows how to add a track.

### Fixed
- Key hints were cut in the middle at the screen's edge, in narrow terminals with the key that leaves the page. Whole hints are left out now, and that key always shows. Titles and lists cut at the edge end in `…`.
- Long news, such as an error with a path in it, was cut at the edge and gone after five seconds. It now takes up to three rows and stays longer the longer it is.
- Long notes in a long song with ramped tempo points could make the audio drop out.
- A plugin's parameter with a wide name (Japanese, say) covered its own value.
- A click while a parameter waited for a MIDI knob ended the wait without saying so.
- The panel of an audio track no longer offers a step it cannot have.
- After a crash, some terminals put the shell's prompt over the error message.
- `tinvo import` takes only a name ending in `.tvo`, as `tinvo demo` does, and not one a session has open. It wrote a project named `--help`, or into a new `.wav`.
- A WAV export over a symbolic link replaces the file the link leads to, as saving does, instead of the link; on Linux and macOS the file keeps its permissions.
- Invisible characters that turn the direction of text are left out on the screen and written as escapes by the commands, so a name in someone else's project cannot pass for another.
- Settings files from TINVO 0.17 to 0.25 that give a key to an action are no longer refused where a later action has that key by default.
- A MIDI export of an arpeggiator that is too large is refused before it takes hundreds of megabytes.
- On macOS, a microphone that is gone is no longer reported as an output device.

## [0.33.0] - 2026-12-25

Phase 18, writing music faster: sounds to start from, a scale to stay in, a tempo to tap and chords that play themselves.

### Added
- 47 sounds come with TINVO: basses, keys, bells, plucks, pads, strings and brass, leads, effects and drums. `$` lists them by group after your own, and `Enter` puts one on the selected track. They are made with the built-in instruments and effects and are part of the program, so there is nothing to install.
- A scale for the project: `h` sets its key and scale (`A minor`, `F# dorian`, `off`). The piano roll marks the rows in it, and the roll and the grid show the notes outside it. `,` and `.` then move notes and chords along the scale, and `c` offers the chords that stay in it. `fit` in the same prompt moves the notes of the selected track's pattern into the scale. Drums, kits and notes played from a keyboard are left as they are.
- Tap tempo: `j` on the beat sets the tempo from the third tap on. A run of taps is one undo step, and two seconds' rest start over.
- An arpeggiator on every synth, FM, sampler and plugin track: a chord on a step, or keys held on a MIDI keyboard, plays as a run of single notes in time with the song. It goes up, down, up and down, in the order played or at random, from 1/4 to 1/32 with triplets, over one to four octaves, with its own gate. Its four settings are parameters like any other, so lanes, MIDI knobs, undo and saved sounds work on them. MIDI out sends the notes, and exports, MIDI files included, hold what is heard.

### Changed
- `h` and `j` were free until now. If your settings file already uses one of them, your key stays as it is; give `scale` or `tap_tempo` another key there.
- `f` turns one page more on tracks that have an arpeggiator: its own, after the channel strip.
- The list of sounds stays open once a sound is on the track, so you can try one after another: you hear the track's first note if nothing is playing, `Space` plays and stops, and `←` `→` go from group to group. `$` opens it where you left it.
- A track named after a sound takes the next sound's name, until you name it yourself or start TINVO again. A drum put on a new synth track gets its new steps at C4 instead of two octaves too low, and the other way round.
- The project format is now 24, for the scale and the arpeggiator. Files of formats 1–23 still load; a project saved by this version does not open in an older one.
- The README's video shows a song being made, from an empty project to the finished arrangement, with English captions in its English section and Turkish ones in the Turkish. `examples/showcase.tvo` is now that song, "You Slept Through the Coast": E minor at 104 BPM, eight tracks and fifteen entries, with chords, a melody, an FM arpeggio, sidechained bass and a filter that opens along its automation.

## [0.32.0] - 2026-12-22

Phase 17, playing it live: a metronome, MIDI knobs and faders on parameters, and sounds to save and load.

### Added
- A metronome: a click on each beat of what plays, higher on a bar's first, in each pattern's time signature and along tempo points and ramps. `!` turns it on and off for the session; the `metronome` setting starts a session with it `off`, `on`, or clicking only while notes or a take onto an audio track are recorded (`record`). Until now only the count-in clicked, and a take after it had nothing to keep time to but the song.
- The knobs, faders and buttons of a MIDI controller move parameters. `*` on a parameter in the panel waits for the next one moved, which moves that parameter from then on, whichever track is selected; `*` twice takes it off. Any parameter a lane can automate can have one: a track's, a group's, a bus's, the master's, an insert effect's or a plugin's. A knob that stands elsewhere than its parameter leaves it alone until it passes it, so nothing jumps, while choices and switches follow at once. A sweep is one undo step. The project keeps which controller moves what.
- Sounds: `$` saves a track's instrument, strip and insert effects to a file (`.tvs`), and puts a saved sound on the selected track in any project, plugins and their states included. The track keeps its notes, volume, pan and place in the mix, and the automation lanes and controllers whose parameters the new sound has too. Sounds saved by name go into a `sounds` folder beside the settings file, which `$` lists. A sound names its sample files rather than holding them.

### Changed
- The project format is now 23, for the controllers. Files of formats 1–22 still load; a project saved by this version does not open in an older one.
- The count-in's click no longer passes the master's effects and limiter, or shows in its meters. Its volume still follows the master's fader.

## [0.31.1] - 2026-12-22

A guide for users, and fixes from a review of the whole project after 0.31.0. The project format is unchanged (22).

### Added
- A guide for users, in [docs/guide](docs/guide/README.md): a first song from an empty project, the instruments, recording, mixing and export, and what to do when something does not work. Its key presses and screens are checked by a test that plays them into the editor, so it stays true to the TINVO it ships with.

### Changed
- The README links to the guide, gives the Windows download's size as about 4 MB, and links to the documents the downloads do not include on GitHub, so its links work in an unpacked download too. Its Turkish section addresses the reader one way throughout.

### Fixed
- A track or group with its drive turned up no longer uses more CPU once it falls silent than while it plays. The drive went on computing with numbers too small to hear, which processors do slowly.
- Pasting, clearing or undoing a full pattern in a large project no longer risks a dropout: each of its steps made the engine work out the latency of every track again.
- Moving an insert effect with `<` and `>` is an undo step like any other edit. It was in no undo step and left the project looking saved, so quitting could lose it and the next undo went wrong.
- The song view's bottom line shows the song view's keys, not the grid's, and `Tab` no longer selects the panel while the song or clip view takes the keys.
- On Windows, a letter pressed with `Alt` does nothing, as on Linux and macOS; it ran the letter's own command. `AltGr` still types.
- `tinvo` commands end normally when what reads their output stops early, as in `tinvo devices | head -1`. They ended with a panic.
- A project opened by a relative path (`tinvo song.tvo`) is saved, autosaved and locked where it was opened, and its takes go beside it, also when the working folder changes meanwhile (a plugin's file dialog changes it on Windows); a save could write over another `song.tvo` in the new folder. A name typed for Save As, an export, a sample, an SFZ instrument or a clip is taken from the folder the session started in, as Save As offers it, and an untitled session's takes stay there too.
- A settings file or project saved as "UTF-8 with BOM" (as Notepad and Windows PowerShell 5.1 can) loads, where TINVO refused to start or said the project had no `tinvo` header.
- A MIDI file cut short in the middle of an event is imported as far as it goes, and said to be incomplete, as one cut between events already was; it was refused.
- A WAV file with a broken chunk after its audio (one that claims to run past the end of the file) loads; it was refused.
- An SFZ instrument that includes files more than 4096 times is refused at once; one made of empty includes could keep the editor busy opening files for a long time.
- A take, export or processed clip is on the disk before it takes its name, so a power cut just after it is made cannot leave the project naming an empty file.
- Saving a project, its autosave, the settings, a MIDI export or the plugin list through a symbolic link writes the file the link leads to and keeps the link, where it replaced the link with a file and left the one it led to as it was. A project opened through a link has the lock, the autosave and the relative sample paths of the project it leads to, so it is seen as open under either name. On Linux and macOS a file written again keeps its permissions.
- On Linux, on a drive that ignores case (or through a hard link), an export or render named like a sample, clip, take or the project but for case (`Kick.wav` for `kick.wav`) is refused, where it could replace that file.
- A project made on another system keeps its absolute paths: on Windows, a sample, zone, clip or take at `/home/u/kick.wav` was looked for inside the project's folder and saved back as `home/u/kick.wav`; on Linux and macOS, `C:\Users\...` and `\\server\...` were looked for there too.
- `tinvo demo` writes only a new project: a name already taken (a project, a WAV file, anything) is refused where it was written over, as is a name not ending in `.tvo`, and `tinvo demo --help` is an unknown option instead of making a file named `--help`.
- A stretched tone that starts suddenly out of silence, as a bass note or a piano key, starts on time: it came up to 50 ms early at 400 %, and was heard faintly before its time.
- A stretch keeps each hit as loud as it was: a hit came out up to 3.5 dB louder when made longer, and up to 3 dB quieter when made shorter.
- Tuning and voice transposing follow notes up to 2000 Hz. A higher note was taken for the octave below and came out with a faint note an octave down.
- A take onto an audio track that runs into the longest a recording can be is placed, as far as it went, and the message says so. It was kept, but not placed.
- Stretching a clip to the length the prompt offers changes nothing, where it made a new file a hair longer or shorter.
- A plugin's changes since the last save, such as a knob turned in its window, could be lost when the audio device was lost: the plugin came back with its old settings, and a save wrote them. They are now kept whichever the editor notices first, the device or the plugins coming back from it.
- A plugin that could not restart lost its changes since the last save: the next save wrote its old settings and said the project was saved. Its settings are now kept, and the project is marked unsaved.
- On Linux, an X error on a plugin's own connection to the display could end TINVO at once, leaving the terminal unusable and the unsaved edits not autosaved. It is now ignored, unless the plugin set a handler of its own for it.
- On Linux, plain `tinvo` listened to the ALSA sequencer's Midi Through port, which comes first, rather than the keyboard plugged in. It now opens a device's input first; `M` still lists Midi Through.
- On Linux, choosing the ALSA sequencer's Midi Through as both the MIDI input and the MIDI output made notes played on a MIDI-out track come back and go out again for ever. That choice is now refused, and the status line says why.
- After the audio output dropped out for a moment (between about 70 and 290 ms), a MIDI-out track and the MIDI clock could fall silent for minutes, every note judged too late to send. The MIDI output now follows the output's new timing within a few callbacks.

## [0.31.0] - 2026-12-08

Phase 16: recordings fitted to the song's tempo, key and tuning, and programs to download. The project format is unchanged (22).

### Added
- Programs to download with each release, so TINVO no longer has to be built: Windows and Linux on x86-64 and ARM, and one for every Mac, with their checksums and signed proof of which commit they were built from.
- Time-stretching: `*` in the clip view makes the clip under the cursor longer or shorter at the same pitch, to so many beats of the song (`8`), from its own tempo to the song's (`96bpm`) or to a percentage of its length (`110%`), between 25 % and 400 %. Attacks stay sharp and in time, tones keep their pitch, and a stereo image stays where it is.
- Transposing: `+` moves a clip's pitch by up to 24 semitones either way at the same length. `2 voice` does it for one voice or instrument without changing its character.
- Pitch correction: `#` tunes a clip of one voice or instrument to a key and a scale (major, minor, harmonic, dorian, mixolydian, pentatonic, minor-pentatonic or chromatic), with a strength and a speed: slow keeps vibrato, `0ms` is the hard effect. What has no pitch is left alone.
- Each of these runs in the background, its progress in the header (the same key stops it), and writes a new WAV file beside the project, which takes the clip's place as one undo step. The recording is never changed, and up to a second on either side of the clip is there too, so its ends can be moved out. A clip moved, faded or turned up or down meanwhile stays so.
- `tinvo stretch`, `tinvo transpose` and `tinvo tune` do the same to a WAV file.

## [0.30.1] - 2026-12-07

Fixes from a review of the whole project after 0.30.0. The project format is unchanged (22).

### Fixed
- Recordings are never lost to a file name:
  - A take's name is kept short (under 160 bytes) whatever the project and track are called, where a 255-byte name could leave it nowhere to go.
  - It is not a name the project, its saved file or its undo history gives a sample, clip or take whose file is gone, also when that name is spelled another way (`sub/../take.wav`). This also holds for the free name a take goes to when another program took its own meanwhile.
  - A recording that cannot be put in place, or whose disk fails, stays in its temporary file, finished as a WAV file where the disk lets it be, and the message names it. `tinvo record` keeps what it captured before the input failed.
- An export or a save writes over no file the undo history or the project's saved file still plays, nor over a sample, clip or take whose file is gone (it may come back), however the path is spelled, also through a link to it. An export or stem whose name another program took meanwhile goes to the next free name none of these has.
- A WAV file under the autosave's name (`song.tvo.autosave` placed as a clip), or anything there that is not a plain readable file, is never written over, deleted, recovered or set aside, and does not stop a save there as an autosave would.
- `tinvo demo` writes over no project another session has open under that name.
- A pattern's export no longer needs the song's clip files. A song's or loop region's export is refused when a clip's file, as loaded, has become shorter than the clip plays to and what is missing would have played there.
- `tinvo render` no longer counts the starts of streamed clips against the project's budget, as it reads every block itself.
- A project path holding a NUL character (on a sample, zone, clip or take line) is refused when the project is read, as no system opens it.
- A WAV file whose extensible format names another codec's GUID is refused, not read as PCM or float.
- Audio an input lost is noticed on every system: an xrun of the JACK server, a jump in CoreAudio's sample times and a loss WASAPI cannot put a length to now count, as ALSA's overruns did. A take onto an audio track that lost some stays unplaced, `tinvo loopback` asks to try again, and `tinvo record` and a sampler's recording say so.
- With JACK periods longer than 1024 frames, takes land where they were played: each period (up to 8192 frames) is now timed once, from when it began. Measure the round trip again there (`tinvo loopback --save`): the one saved is too long.
- A punched-in take no longer plays past the loop region (but for the 3 ms crossfade into a clip after it) where the input's clock runs faster than the output's.
- An ALSA device another program holds is refused at once; the editor used to wait for it.
- A punch no longer takes away what a clip starting inside it plays after it: that plays on there, crossfading in, as a clip from before the punch does. A punch stopped early while such a clip would play on past the loop region is kept but not placed.
- `;` and `:` take a take that ends with the song, or just past where the next clip cuts the clip off; they asked for as much as the clip's own length, heard or not.
- A clip starting on a take's last frame gives way to it.
- Space stops a take that waits for its input or has only just started, which it left running.
- A click in the clip view selects the clip its cell draws, not one picked before that also plays there.
- Undoing or redoing a change to a clip moves the clip view's cursor to it.
- A take that could not be placed says so, and why, before its file's path, which could push that off the line.
- A streamed clip that starts while several at low sample rates play is less likely to wait for the disk reader's buffers: about 6 s of a file are read ahead at most, where a file at 8 kHz held up to half a minute of them.
- The waveform overviews of streamed clip files count against the project's audio budget (one value for each 1024 frames).
- Song starts count for the work they can take in what the audio thread spends on commands in one callback.
- `v` opens no piano roll on an audio track, and the key list's fixed keys name `0`, which adds one.
- README and the usage text say how long a recording may get, when a take is not kept or not placed, which files a project needs beside it, and the ranges of `render`, `slice` and `round_trip`.

## [0.30.0] - 2026-12-05

### Added
- Audio tracks (`track audio`), which play WAV clips placed on the song rather than notes. A clip starts at a song entry and a pulse into it, plays a part of its file (a trim) with a gain and fades, and leaves the file as it is. Mono and stereo files up to 192 kHz play at their own rate, resampled with sinc (a file at a higher rate than the output's through a low-pass first, so little folds back), and the tempo does not stretch them.
  - A track plays one clip at a time, the latest to start. A clip starts on its exact frame at any buffer size. Starting the song partway through a clip, or a loop going back into one, picks it up where it would be, counting the tempo of the entries before; it fades in over 3 ms there, as every cut fades out.
  - Clips play while the song plays, not a single pattern. Inserting or removing a song entry takes its clips with it, also while playing (the clip then under the playhead plays from where it would be), and undo brings them back. New clips that still hold the clip playing, or a tempo change, leave it playing as it is.
  - Export, stems and `tinvo render` include them. Their files share the project's sample budget, are never written over by an export or a save, and a WAV export is refused while one is missing.
  - An audio track takes no steps, parts, MIDI channel or MIDI out.
- The clip view (`'`): the song across in columns (a 16th each by default; `/` steps through 1/32 to a whole note), a row for each audio track, each clip drawn as how loud it plays in each column, in block characters, and where it starts in a colour of its own. The title names the clip under the cursor, its length, where in its file it starts, its gain and fades.
  - `Enter` places a WAV file at the cursor, in place of a clip starting there; `Del` removes the clip under the cursor.
  - `,` `.` move it a column; `[` `]` move its start a column, trimming its file or bringing it back so what it plays stays where it was; `{` `}` move its end by a column's time, up to its file's end; `(` `)` and `<` `>` step its fade-in and fade-out from none through 5 ms to 10 s; `-` `=` turn it down or up to the next whole decibel.
  - Each change is an undo step, and quick repeats of one change on one clip make one step. `PgUp` `PgDn` go from clip to clip, also to one that starts in the same column as another. `Space` plays the song from the cursor's entry, and the mouse moves the cursor.
  - A clip whose file is missing shows as `?` where it starts (unless another starts in the same column); it can be removed, not changed. The title counts the clips past their entry's end, which play nowhere.
  - A settings file that already gives `'` to another action keeps it there, and the clip view has no key until the settings page gives it one.
  - `a` then `0` adds an audio track. The grid's row for one says how many clips it holds.
- Long clip files streamed from disk: a file holding more than 2^22 values (frames times channels, about 44 s of stereo at 48 kHz) is read through once for the clip view's overview and then played from disk, not kept in memory.
  - Each clip on such a file keeps its first 65,536 frames in memory, so it starts on its frame whatever the disk does (unless that start could not be read); only those count against the project's sample budget, once for each file and place in it a clip starts from. The longest sample no longer limits these files.
  - A reader thread reads the rest in blocks of 8192 frames, up to 32 ahead of each clip playing and none past its end (fewer while many play, taking turns, and a few buffers kept for clips just starting, so one that starts does not wait for the others to play on); a clip lengthened while it plays is read on to its new end; the audio thread never touches a file, locks or allocates for it.
  - A block not read when it is due plays as silence: the clip drops out and comes back with a 3 ms fade-in, and the status line counts the dropouts. A clip the song starts partway into, past its first frames, waits for its first block and fades in; that is not counted.
  - The file is kept open from when it was loaded, so another file saved under its name does not change what plays. A read that fails is reported, and an export or `tinvo render` stops with the error.
  - An export reads each block itself as it reaches it, so it plays every frame as a clip in memory would. It reads only the frames around the clips it plays, and stops if those cannot be read.
  - The clip view's title marks such a clip `(streamed)`.
- Recording onto an audio track (`I` on one): the input opens, then the song plays once from the clip view's entry (the first elsewhere), counted in if `count_in` is set. When it stops (`I` again or `Space`), reaches its end or a loop goes back (where it stops), the take is placed on that entry as a clip, in place of the clips that start within it, as one undo step. Nothing of the pass after is played early inside it.
  - The take is aligned the way `tinvo loopback` measures: both streams' callbacks are put on one clock, the engine reports the output frame the song's start is heard on (after the limiter and plugins' delay), and the new `round_trip` option accounts for the devices' delay. The input runs on until the song's end has come back.
  - The take is kept but not placed if input frames were lost (to a full buffer, or an ALSA overrun), the output's delay changed or was more than the engine makes up for (the limiter or a plugin switched on or off, also by automation on its first step), the song changed in time while it played (even if changed back), the input stopped before the song's end came back, its audio does not fit the project's budget, its track went, or the audio output changed. One stopped before the song started leaves no file (quitting during a count-in can keep it, unplaced).
  - Each stream's clock is read from its callbacks within 10 s of where the take starts and ends, along the line their times draw there, so devices whose clocks drift apart are placed by their clocks there; callbacks late by more than a clock drifts are read as late, not as drift. The round trip holds for the devices and buffer settings it was measured with.
  - Punch-in: with a loop region set, `I` on an audio track (outside the song view) plays the song from the entry before the region, when there is one (counted in from there), and ends the take where the region ends, even if the loop region is cleared meanwhile; the song stops right there, so nothing after it plays. Only the region is recorded over: the take is placed from its first entry, the clips starting within it give way, and a clip that started before it and was still playing at its end plays on after it, crossfading in. A take whose loop region changed while it played, that stopped before the punch-in, or that stopped inside the punch while a clip from before plays on past it, is kept but not placed.
- Takes and comps: every take placed on an audio track is kept on it (up to 256; the oldest is forgotten, its file kept), in project format 22 as `take <entry> <pulse> <start> <length> <path>` lines. In the clip view, `|` splits the clip under the cursor at the cursor's column (outside its fades, not within 6 ms of its end) and `;` `:` put in its place the same stretch of the song from the track's next or previous take that holds it whole, passing over takes that would play the same frames or whose file is missing; the title says which take a clip plays. Parts meet in a 3 ms crossfade, each change is an undo step, and only the take taken is loaded (the others' headers are read). An export never writes over a take's file, and a new take never takes the name of a file the project still names.
- `tinvo loopback --save` writes the measured round trip into the settings file as `round_trip` (milliseconds), keeping the rest of it.
- An `audio` bench scenario: 16 audio tracks playing stereo clips resampled through sinc.

### Changed
- Project format 22: `take` lines keep an audio track's takes. Formats 1–21 still load.
- Project format 21: `track audio` and `clip <entry> <pulse> <start> <length> <gain dB> <fade in> <fade out> <path>` lines, the path kept like a sample's. Formats 1–20 still load.

## [0.29.1] - 2026-11-25

### Fixed
- Memory the editor keeps is bounded where it was not:
  - The undo history counts a wavetable built from a sample it keeps against its sample budget.
  - It keeps the plugin states only it holds up to 256 MiB, forgetting the steps farthest back first.
- Inputs are bounded before they are read:
  - A save whose plugin states alone would be over the 256 MiB a project file holds is refused before its text is built.
  - A sample file holding more than four channels' worth of the longest sample is refused from its header, before it is read and mixed down.
  - A project file over its limit is refused without reading it, and an error quotes at most 512 bytes of the line it is about.
  - An SFZ import of many unreadable lines keeps a count and the five it quotes.
  - A MIDI file of more than 65,535 tracks is refused.
  - The plugin cache and a scan's result are refused past the files, plugins and features a scan keeps, and a scan writes no more than it reads back.
- Files are no longer written over or lost without a word:
  - Save As and export ask before replacing another existing file. A file another program creates at the name while an export renders is kept, and the export takes the next free name.
  - `--stems` writes no stem over an existing file and checks every stem's name before rendering. The stems are put in place before the mix, so a stem that fails leaves the mix as it was.
  - A session that cannot lock its project, for a reason other than another session having it, no longer autosaves or offers recovery, as another session may share its autosave. It says so.
  - Opening an autosave as a project is refused, and so is a save onto another project that has a crashed session's autosave, which the save would delete.
  - An unreadable autosave is set aside without replacing one set aside before. One that cannot be moved is kept, and that session does not autosave.
  - A lock file is judged by all of its contents, not only by how it starts.
  - A file whose name is as long as a name can be (255 bytes) can be saved: temporary names no longer grow with it.
- Paths and names are checked before they cause trouble:
  - A save is refused when a sample path, as it would be written, could not be loaded back: a line break, more than 4096 bytes, or whitespace at either end.
  - A project in a folder whose path is not Unicode text is refused on load and on save. The command line refuses arguments that are not Unicode text.
  - A WAV export longer than a WAV file can hold is refused before it renders.
  - The command line's errors name paths on one line, with control characters escaped.
- The engine plays as it should in cases it did not:
  - Sample values too small to hear (subnormals) are stored as silence, so they no longer slow processing. A plugin's output is cleaned the same way and held to the range a sample may take.
  - Removing tracks no longer leaves live notes aimed at a track that is gone: the live track moves to the last one left.
  - A synth whose filter neither the envelope nor the LFO moves sets its cutoff once a chunk instead of every sample, and sounds the same.
  - A sampler note let go inside its sustain loop goes on to the frames after the loop, instead of wrapping into the loop's start at the seam.
  - With audio systems that split one device callback into parts (JACK), one callback takes one share of commands and live notes, not one share per part.
  - An effect bus fed by a send that closes partway through a callback, or by a removed track whose fade ends there, stops being fed there, so what it plays does not depend on the buffer size.
  - A CLAP plugin that asks to go on being processed (`CLAP_PROCESS_CONTINUE`, or `CLAP_PROCESS_CONTINUE_IF_NOT_QUIET` until its output has been quiet for 64 frames) keeps its group running past its hold. A removed group still stops after its hold and its effects' tails.
  - A plugin on a resting group that asks to be processed (`request_process`) wakes the group, before the delays that line the tracks up are planned. A request a call already answered no longer wakes it later.
  - `CLAP_PROCESS_CONTINUE_IF_NOT_QUIET` is judged frame by frame, so where a plugin's tail ends no longer depends on how its calls are split.
  - Live notes reaching samplers of many zones spend a work budget each callback, counted in the zones that the notes they start and let go of look through; what is over waits, in order, for the next callback.
- Each platform's edge cases are handled:
  - Linux: an ALSA device that stays suspended, judged by its error as well as its state, is waited for 5 s, in steps that let the stream stop, and then reported lost, instead of keeping the stream's thread (and quitting) waiting without end.
  - Linux: ALSA streams use the machine's own float byte order, so big-endian machines play and record the right values.
  - Linux and macOS: SIGINT from another program ends the session as SIGTERM does, with an autosave and the terminal given back. A signal ignored when TINVO started, as under `nohup`, stays ignored.
  - Windows: Ctrl+Break, or closing the console window, ends the session the same way. Closing the window waits for the autosave, within the 5 s Windows allows.
  - Linux: losing the X display of an open plugin window gives the terminal back before Xlib ends the process.
  - Linux: when a window manager refuses the size a plugin window asks for, the plugin is told the size it kept, and the same size is not asked for again until the window is resized otherwise.
  - Linux: a JACK server whose sample rate changes while TINVO plays or records reports the stream lost, instead of playing at the wrong pitch and speed.
  - Linux: a MIDI input whose ALSA sequencer source goes away lets go of the notes held on it. Another sender connected to the same port leaving does not.
  - Windows: frames a WASAPI capture device dropped are recorded as silence, so a take stays in time.
  - macOS: a recording whose input stops delivering audio for 2 s, such as an unplugged USB input, or delivers none in its first 5 s, reports the input lost instead of waiting.
  - The plugin cache keeps as many whole entries as fit in its 16 MiB, instead of not being written at all, so a time-limited scan does not read again what it already read.
  - 32-bit Windows builds link the window functions 32-bit Windows has.
- The editor says and does what it should:
  - While the terminal is too small to draw the editor, keys, clicks, pastes and MIDI step entry wait instead of acting on what cannot be seen, from the input that follows a resize on, and the warning says so. A drag the shrink interrupts ends without acting. A start screen too short to show the recovery answers takes only quitting, which keeps the autosave.
  - The wheel no longer moves the settings page's cursor while a key is awaited.
  - The top bar shows that something records, the unsaved mark and swing at every width, swing at 50 % too, so the wheel can raise it. Its labels shorten before they push out the file's name, the short ones without the set tempo beside the playing one; the news beside the name, and what plays, give way to it.
  - A muted group shows: its tracks are tagged `G1×` and dimmed, its page's title says MUTED, and `Q` says what it did. Mute and solo are capitals while on, not only another colour.
  - A synth set to play its own wavetable file, which has none, says how to load one, also when only automation sets it to the file. The step summary beside the panel's title gives way to the title.
  - The piano roll and the automation view take turns, so the key the title names goes back to the grid; from the panel, where `A` gives a lane, the title names `Tab` first.
  - The right button on a song line moves the cursor without opening a pattern, and the wheel on the tempo row selects that row.
  - Help scrolls back at once, by key or wheel, after the terminal grows, and names the keys that close a list as they are set. Its insert-effect and arrow texts match what the keys do.
  - The add-track menu shows all nine choices at 64 columns; the export and MIDI channel prompts keep their hints at 80 columns, on the line above. A long section name is cut in the export prompt, not the repeats after it.
  - A sharp in octave -1 fits its grid cell (`C#-`).
  - Each parameter page names the page `f` opens next, the group's when there is one; on the inserts page first, so 64 columns show it.
  - The README names the mute and solo columns, and says which keys close a list.
- Imports and checks hold to what they promise:
  - A MIDI import is always a project its own export reads back as. One with more tracks than the export has channels for no longer loses another track on its next export; one that would not settle is refused.
  - Synth parameters brought by formats 2 and 3 (glide, the LFO, velocity to cutoff; pulse width, noise, unison, detune) load only from those formats on, and a sampler track needs format 4 or later, which brought it. A value a later format brought names that format.
  - `tinvo fuzz TARGET --check` judges a file as the editor's reader would. It reads at most what that reader takes (16 MiB of MIDI, 8 MiB of SFZ, 256 MiB of a project or WAV file); a larger WAV file, which the sample loader can still load by skipping chunks it does not read, is left to the loader, and the checks do not run on it. A project that is not UTF-8 text or sits where it could not be loaded from is refused. SFZ text is read as the editor reads it, Latin-1 where it is not UTF-8, with includes from the file's own folder, each read once. A WAV file the sample loader refuses no longer counts as accepted. A failure a fuzz run saves is checked again with `--as-fuzzed`, which the printed command includes for SFZ files, so their includes are the fuzzer's own.

- The 0.29.0 notes and the documentation said more than holds:
  - FM: the modulation is turned down where an estimate (Carson's rule) of how high an operator's spectrum reaches passes 45 % of the sample rate, so faint aliases can remain.
  - Wavetables: `o` needs a WAV file at least two samples long, and a longer file's frames are whole ones, a part frame at its end left out. Loading sets the track's table to the file and, where neither oscillator's own wave is `table`, oscillator 1's wave to `table`; a lane on either still decides what plays. The foldback 70 dB down is energy off the harmonics against the whole signal, measured at 48 kHz at eight pitches from 27 Hz to 11 kHz, at three fixed positions of each built-in table.
  - Format 20 also brought `table` as a value of `osc1_wave` and `osc2_wave`, and `WT pos` as one of `wheel`. A format 19 file that uses them, a lane point too, is refused.
  - The README now says, in both languages (and the Turkish usage block's comments are in Turkish):
    - the audio callback's one lock, the MIDI mailbox's, is only tried, and a CLAP plugin's calls are its own;
    - stems come from `tinvo render --stems`, without the master's inserts and limiter;
    - a project whose lock file cannot be made opens with a warning, unlocked and without autosave;
    - autosave writes new edits every 5 seconds at most, and at once when a session ends on an error;
    - chance does not filter a MIDI export;
    - each export reports the mix's loudness and each stem's peak, and a WAV export is refused, not delayed, while a sample is missing or loading;
    - a missing CLAP insert passes its input;
    - the plugin cache follows a file's size and modification time, and a scan has a time limit, past which it counts the files it left;
    - `c` cycles back to a single note;
    - the pitch bend reaches FM synths, and `C` records while the song plays as well as a pattern;
    - inserts can hold CLAP effects, and lanes reach groups, buses, the master, inserts and the parameters a plugin lets be automated;
    - the export prompt takes `Tab` for the format and `↑` `↓` for repeats, at most 32 for MIDI;
    - the Windows binary is `tinvo.exe`, and what `--device` and `--rescan` match and read, and it shows `--help`, `--version` and more options.
  - ARCHITECTURE, ROADMAP and CONTRIBUTING are corrected in the same way:
    - a backend's own capture thread waits on its device, and a take ends at its length limit;
    - the edit summary names group names and the commands that carry built effects;
    - fuzzing plays one accepted input in 16 by default;
    - the bench's measured shares are those of its first four scenarios;
    - a MIDI import keeps up to 32 tracks, not 16;
    - Phase 5b's MIDI limits and Phase 12b's teardown and macOS notes are brought up to date;
    - CI's triggers are pull requests, pushes to `main` and release tags;
    - format 20 is frozen.

## [0.29.0] - 2026-11-23

### Added
- An FM synth: `a` `9` adds a track playing four sine operators per voice, 8 voices. Eight algorithms route them, from a chain of four to four heard side by side; operator 4 can modulate itself (feedback). Each operator has a frequency ratio (0.25 to 16, in quarters), a detune of up to a semitone either way, a level (how loud a heard operator is, or how far a modulator moves what it modulates: up to two cycles), a velocity response and an envelope of its own, and the track bends by its `Bend range`. Where an operator's sidebands would pass 45 % of the sample rate, its modulation is turned down until they do not, so high notes grow duller rather than folding back; a heard operator above that fades out. `tinvo bench` has an FM scenario.
- Wavetables in the synth: either oscillator can play one (`table`, after `sine`). Four are built in: `basic` (sine, triangle, saw, square), `pulse` (a square narrowing to 4 %), `sync` (a saw reset by the cycle while it runs one to eight times faster) and `fold` (a sine folded back on itself ever harder). On a synth track, `o` loads a WAV file as the track's own (`file`): shorter than 2048 samples it is one cycle, otherwise frames of 2048 samples, 64 at most, spread over a longer file. Loading it switches the track to it, and oscillator 1 to the table when neither plays one, as one undo step. `WT pos` moves through the frames, blending neighbours, and the LFO (`LFO>WT pos`), the filter envelope (`Env>WT pos`, either way) and the mod wheel (a new `WT pos` target) move it. Each table is kept at ten bandwidths, and a note blends the two fullest below Nyquist, so brightness follows pitch without a step; at a steady position, what folds back from the built-in tables stays 70 dB down from 27 Hz to 11 kHz. `tinvo bench` has a wavetable scenario.
- Project format 20: FM tracks (`track fm`), and a synth track's wavetable: its file as a `sample` line, and the `wavetable`, `wt_position`, `lfo_position` and `env_position` parameters. Format 19 files still load.

## [0.28.1] - 2026-11-22

### Fixed

- The 0.28.0 notes said a WAV export refused for a missing sample names the track whose sample it is. That holds for a track's own sample in the editor; a missing zone file is named by its path, and `tinvo render` names the files it cannot load.
- The README said the editor follows the system's default output when it changes; on Linux, ALSA's `default` plays wherever it is set to. It also said what you hear is what you export: plugins export as fresh instances rendering offline, and nothing played live is exported. Its stems now say that a track in a group is in its group's stem only, and both languages list `cargo test --release` among the checks a change has to pass, as CONTRIBUTING and the pull request template do.
- `tinvo sfz` counted every region its files' headers let play, even when the files held more than a project does, and gave one total for what would not fit. It now works out from the files' headers what the editor's import would load into a project with no other samples: in order, each file while it fits, later ones still tried, and paths a project cannot keep refused. It names each file left out and why, and its first line says what it assumed.
- An SFZ region with `sw_up`, silenced while its key is held, plays whatever is held, since TINVO holds no key as a keyswitch. The import now says so.
- The 0.28.0 notes said a region whose loop runs past its file plays once. That holds for a WAV file's own loop and for a `loop_start` past the file; an SFZ `loop_end` past the file ends the loop at the file's end.
- On macOS, the HAL's audio thread allocated the first time it called into a plugin (or a plugin asked which thread it was on): macOS gives a thread its thread-local storage from the heap at first use, and the plugin host kept two values there. They now live in slots of pthread keys made before any plugin is called, which need no allocation.
- When a macOS capture device could not take back a buffer mid-stream, the capture callback formatted its message and took a lock. It now records the status code, and the message is made when read.
- Save As kept any extension it was given, so a name such as `kick.wav` wrote the project over a sample it played. Save As now writes `.tvo` files (or the file the project was opened from), and no save writes over a sample the project plays, however its path is spelled.
- Importing an SFZ instrument kept the track's start and end points, so a track trimmed until nothing played stayed silent with its new zones. The import now resets them in the same undo step (the regions' own offsets and ends say where they play), and is refused while a lane has a point for the start or end point, as slicing is.
- An undo or redo that brought back a file no longer there, or too large for what the project has left, said only "Undid" and left the track silent. It now names the file and why it did not load.
- Loading a WAV on a track with zones (after an SFZ import or slicing, say) says that the file plays over the whole keyboard together with them.
- MIDI input ignored All Notes Off (CC 123) and All Sound Off (CC 120), so a controller or sequencer that stopped with them could leave notes held. All Notes Off, and the mode messages after it (124 to 127), now end the channel's keys as their releases would, so the sustain pedal still holds them. All Sound Off stops the instruments of the tracks the channel plays, and of those it played live since, whatever their release: built-in instruments fade to silence within a few milliseconds, one-shot samples, released notes and the notes the pattern is playing on them included, and no release sample starts; a plugin is sent a choke of every note (All Sound Off on a MIDI port). Effects' tails still ring out. A MIDI-out track's keys are released: its receiver, which other tracks may share, is not told to cut its sound. Both messages also end step entry's keys. When the MIDI input's queue is full, a lost All Sound Off is sent again once it has room, after every key is let go.
- A MIDI file cut short, or holding fewer tracks than its header names, imported as if complete. What it has is still read, and the import now says the file is incomplete.
- A WAV file of a little audio and millions of tiny chunks kept the editor, `tinvo sfz` and `tinvo slice` reading headers to its end. A file of more than 4096 chunks is now refused.
- `tinvo fuzz TARGET --check FILE` read any file whole, a pipe or a huge file included. It now reads only a plain file, and no more of it than the target's reader takes (see below).
- A project file with many `parts` lines for one track, or with markers past the longest song, could take gigabytes of memory or minutes of work before it was refused. Such lines are now refused where they stand.

### Verified
- WASAPI on a real endpoint in CI: the Windows jobs install VB-CABLE, so WASAPI's tests, a recording from its input and `tinvo probe` (which now fails if the stream asks for no audio) run there instead of skipping. Rust 1.85 checks every target on Windows and macOS as well as Linux, and the CLI smoke test runs `slice`, `sfz` and the export of a project with zones.
- A benchmark scenario for zones (`zones`): one sampler track whose every key played reaches 1024 zones in velocity layers, round-robin turns and release zones with short loops, with a time and an instruction budget.

## [0.28.0] - 2026-11-21

### Added
- Zones in a sampler track: sample files laid over the keyboard by key and velocity range, each with its own root key, tuning, gain and part of its file. Zones of one range layer, zones can take turns (round robin), and release zones sound when a key comes up, at the velocity it went down with. The track's tune, start and end settings apply to each zone, and its mode and loop settings to the zones that follow the track's mode. Turns start over when playback starts, so a song plays as it exports. A zone whose file is missing is left out; the panel's title counts the zones and the missing files, and a WAV export waits for every file.
- SFZ import: `o` on a sampler track takes an `.sfz` file as well as a WAV file. Its regions become the track's zones, in place of its sample and zones, and its amplitude envelope sets the track's, as one undo step. The reader takes `<control>`, `<global>`, `<master>`, `<group>` and `<region>` headers, `#define` and `#include`, and the opcodes a zone can play: `sample` with `default_path`, `key`, `lokey`/`hikey` (numbers or note names, with `note_offset` and `octave_offset`), `pitch_keycenter` (`sample` takes the file's own), `lovel`/`hivel`, `seq_length`/`seq_position`, `lorand`/`hirand`, `trigger`, `tune`, `transpose`, `volume` and `amplitude`, `offset`/`end`, `loop_mode` (a loop asked for by name, with no points in the SFZ or the WAV file, loops the whole file; a region whose loop points cannot play, reversed or past its file, plays once), `loop_start`/`loop_end` (either alone keeps the file's other point) and the `ampeg_` attack, decay, sustain and release (SFZ's defaults where left out). A keyswitched instrument keeps one articulation: `sw_default`'s, or the first region's, among the keys from `sw_lokey` to `sw_hikey`. `trigger=release_key` plays as `release`, after the sustain pedal. A file already loaded is used as it is, and a file is read only if one of its regions plays. A negative key switches a keyswitch condition off, and `amplitude=0` silences a region. A `//` comment straight after an `=` stays a comment unless a UNC path follows (`//server/share`). What it leaves out is named in the status line: opcodes it does not use, regions it skips and why, files that do not load.
- `tinvo sfz INSTRUMENT.sfz` prints what the sampler would play of an instrument and everything it leaves out.
- The slicer: `%` on a sampler track cuts its sample at its transients (`t`, or `t` and a whole-number sensitivity from 0 to 100) or into 2 to 64 equal parts, in place of the track's sample and zones. Each slice becomes a zone on its own key, up from C2, played at its recorded pitch (the track's tune, fine tune and bend still apply) and in the track's mode, so gate or one-shot and the envelope apply to every slice. Of a sample, the part between the track's start and end points is cut, and the points then take in each whole slice; slices of one file are cut again from the whole of it. It is refused while a lane has a point for the start or end point, in any pattern. One undo step takes it back. A transient is where the energy of the signal's change rises over the 50 ms before, loud enough against the loudest; each slice starts just before its attack, at a zero crossing when one is within a millisecond. The loudest candidates are taken first, each only 40 ms or more from the cuts taken and the ends, up to 64 slices. A settings file that gave `%` to another action keeps it.
- `tinvo slice SAMPLE.wav [N | t [S]]` prints where the slicer would cut a sample.
- Zones that take turns at random (`lorand`/`hirand`), drawn the same way each time playback starts and in an export; a key's release zones draw as its attack did.
- A loop mode of each zone's own: no loop, one-shot, a continuous loop or a loop while the key is held, with loop points of its own or the file's. A zone in the track's mode follows the track's settings as before.
- WAV files' `smpl` chunk: a sample's own forward loop and root key are read.
- `tinvo fuzz sfz` fuzzes the SFZ reader; CI runs it with the other targets. `tinvo fuzz wav` slices every sample that loads, both ways.
- Project format 19: `zone` lines in sampler tracks, with their random range and mode. Files of format 18 (a development format that was never released) and older still load.

### Changed
- A sampler plays 16 voices instead of 8. The sampler scenario of `tinvo bench` keeps all 16 sounding.
- A WAV export refused for a missing sample names the track whose sample it is, as loading it again goes into the selected track.
- A sample path that would start with whitespace relative to the project is saved whole, so it loads back unchanged.
- A loop's interpolation reads its start past its end and, once round, its end before its start, so a loop no longer clicks where the file goes on after it or before it.
- At full polyphony, a release sample playing to its end is no longer the first voice to give way.
- The undo history keeps the samples no track plays only up to the project's sample budget, the steps nearest the present first, undo and redo alike, also after an undo or redo; an undo or redo reads the rest from disk again.

## [0.27.0] - 2026-11-21

### Added
- A CLAP plugin's own window in the editor. `c` on a plugin track's instrument page, on a plugin's page or on its slot on the inserts page opens it: floating where the plugin floats one, otherwise inside a window TINVO opens for it (on Windows; on Linux through X11, with Xlib loaded at run time; on macOS through AppKit). `c` again closes it, as does the window's own close button. Each instance has one window, which closes when its plugin is removed, replaced or given up on after failing twice, when the audio device is lost, and at quit. The title of the plugin's page, or of a plugin track's instrument page, says while its window is open. A change made in the window marks the project unsaved and shows on the panel, unless an automation lane holds that parameter.

### Changed
- A plugin asking for its window to be shown, hidden or resized, or saying it closed it, no longer takes a lock, from whichever thread it asks.
- A settings file that gives `c` to another action of the panel still loads: the new plugin window key is left unbound there instead of the file being refused.

### Fixed
- A plugin's change of its own state just before the audio device was lost or switched, such as a knob turned in its window, was saved with the project's next save but not marked unsaved, so quitting did not ask. It is now an unsaved change.
- An output device that failed to open after a switch dropped the plugins' latest states; they are now kept, as when a device is lost.

## [0.26.0] - 2026-11-20

### Added
- Project format 16: CLAP plugins by id, as a track's instrument (`track plugin <id>`) and in insert slots (`insert 0 plugin <id>`). A plugin that is not installed is kept as written. Format 15 files still load.
- `tinvo render` plays the CLAP plugins a project names, each made for offline rendering. A plugin that is not installed, cannot load or fails while rendering stops the render with its name and the reason, and no file is written; with `--stems`, the mix and the stems are put in place only once all of them rendered.
- CLAP plugins in the editor. `a` `8` adds a track playing an instrument chosen from a list of those installed, and `&` on the inserts page puts an effect in the slot. The installed plugins are read in the background when the editor starts, with the cache `tinvo plugins` keeps, and the plugin list (`&`) also shows what could not play and why. A plugin that asks to be restarted is, and one that fails while playing is restarted once. A plugin is loaded before it is picked, so one that cannot load changes nothing; picking the same plugin again for a slot reloads it. Export from the editor plays the plugins too, through instances of its own.
- Project format 17: each CLAP plugin's state (`state`, `insert_state`, `master_insert_state`, in base64, at most 16 MiB), lanes on a plugin's parameters by stable id (`insert2.plugin.7`) and a lane's base (`lane_base`). Format 16 files still load; project files are read up to 256 MiB, and a project over that is not saved.
- The editor keeps each plugin's state: it is saved with the project, the autosave and exports, kept through undo and redo and a reopened device, and each instance starts from it. A plugin that cannot load its state plays at its defaults and is named, and the state stays in the project. One that cannot save its state is named, and the save leaves the project unsaved. A plugin that changes its state marks the project unsaved; automation played into it does not. A restored plugin starts at its lanes' bases.
- A plugin's parameters on the panel: a plugin track's after its volume and pan on the instrument page, an insert's on a page of its own (`Enter` on its slot on the inserts page, `f` back). Its names and text come from the plugin, those it hides are left out, and one it keeps to itself is not changed. A change is an unsaved change and an undo step (nudges in a row make one), and where a lane holds the parameter it sets the lane's base. `A` gives a parameter a lane, starting with the plugin's value as its base; the automation view shows a plugin lane's values in the plugin's words, ramps in a straight line, and shows only the points while its plugin is not playing. A lane on a parameter its plugin clears is removed, as an undo step, and said.
- The editor names plugins on one path that come later together than the half second it makes up for.
- Plugin latency is made up for on every path, up to half a second for each plugin; a plugin later than that is refused, and an export whose plugins on one path come later together than that is refused too.
- `tinvo plugins` lists the CLAP plugins in CLAP's standard folders and in `CLAP_PATH`: name, version, vendor, what each is for, its id and file. Each new or changed file is read in a child process of its own with a time limit (10 s a file, 2 minutes a scan; files left over are read next time), so a plugin that crashes, hangs or refuses to start is listed as not loaded with the reason, and processes a plugin starts end with the scan where the system allows it. What was read is cached in the state directory (`plugins.txt`) until the file changes (its size and modification time); `--rescan` reads every file again, within the same time limits.

## [0.25.0] - 2026-11-19

### Added
- 32 tracks, up from 16, in the editor, project files and MIDI file import.
- `tinvo bench tracks32`: the demo song's tracks repeated to 32.
- Group buses, up to 8. `i` sends the selected track to the next group (from the last, back to the master), `d` makes a new group for it, and `E`, `Q` and `F` rename, mute and delete its group; deleting sends its tracks to the master and drops the lanes on the group, as one undo step. A change of group crossfades over 10 ms, and a group deleted while playing goes on sounding until its tracks have faded to the master and its strip has rung out.
- A group runs its tracks through a stereo channel strip whose compressor ducks both sides together, then its volume, balance and mute, then sends to the delay, reverb and chorus after its fader. The panel's group page follows the strip page for a track in a group, with the group's level and gain reduction in its title, and any track's lanes can automate a group. A muted group silences its tracks even when soloed. A group with no track runs for two seconds after its last one left, so its strip rings out, then costs nothing and starts afresh. The track list shows a track's group before its name.
- Project format 15: `group` blocks before the tracks, `group 1` in a track, and lanes such as `group1.comp_ratio`. Older files load with no groups.
- Stems: a group is one stem holding all its heard tracks; tracks that go to the master keep one each.
- `tinvo bench groups`: the demo song's tracks repeated to 8, each through a group of its own with every stage on.
- Insert effects: 8 slots on every track (after its strip), every group (after its strip) and the master (after its fader, before the limiter), 64 in a project. A slot holds an EQ, compressor or drive (the strip's stages), or a delay, reverb or chorus with a mix setting. Each slot has a bypass and can be automated. Putting an effect in, replacing, moving, bypassing or removing one crossfades over 10 ms, on the same frame at any buffer size, and a bypassed delay or reverb lets go of its echoes. A group stays on while an effect in it still rings.
- The panel's inserts page, after the buses and master: `,` and `.` pick the selected slot's effect, `<` and `>` move it, `-` empties the slot and `;` shows the track's chain, its group's or the master's. A lane on an effect's setting keeps that effect in its slot until the lane goes.
- Project format 15 gains `insert <slot> <effect>` and `insert_param <slot> <id> <value>` lines in tracks and groups, `master_insert` lines before them, and lanes such as `insert2.mix`, `group1.insert0.comp_ratio` and `master.insert7.bypass`.
- Stems are taken before the master's effects, as before its limiter; a group's stem has the group's effects on it.
- `tinvo bench inserts`: the groups scenario with 64 busy effects.
- Four more insert effects: a multimode filter (low-pass, band-pass, high-pass, notch, with resonance and a gliding cutoff), a six-stage phaser with feedback and a mix, a bit crusher (bits, downsampling and a mix) and a gate (threshold, range, attack, hold, release, and the key bus as its detector).
- Latency compensation: the gate looks 1.5 ms ahead, so it delays its signal, bypassed too; every other track and group is delayed to match, so all paths reach the master equally late. A change crossfades over 10 ms on the same frame at any buffer size. MIDI out, export, stems and the count-in click take the whole delay into account.

### Changed
- An insert's mix at 100 % gives the effect's output exactly.
- The chorus, delay and reverb step through their delay lines without a division per sample, so they cost less, with the same output to the bit.
- A reverb that has gone quiet forgets its tail without clearing its memory, so many going quiet together cost nothing.
- Prompts edit at a cursor: `←` `→` (outside the export prompt), Home, End and Delete; they take up to 4096 bytes, as long as a sample's path, and say so at the limit. `Ctrl+C` leaves a prompt as `Esc` does.
- On Linux and macOS, pasted text arrives in one piece (bracketed paste): it goes into an open prompt without its line breaks and other control characters, and does nothing elsewhere, so a paste never submits a prompt or runs keys. A prompt that is full says so on its line, and a paste cut at 8192 bytes says so too.
- The parameter panel takes at most half the screen below the top bar and pages through its parameters, so the grid, the song and the automation lanes keep their rows on a small screen. The automation view scrolls to the selected lane.
- The top bar's audio, loudness and CPU readouts shorten, then go, when the controls need the room; they never cover a control.
- The bottom line shows whole key hints, always ending with the key list's.
- The key list wraps its descriptions, and the settings page shows the selected entry's in full below its list.
- Names are cut and padded by the columns they take, so a name in wide characters keeps the grid's columns; an accent written as its own character stays on its letter.
- In the light theme, chance steps, song entries and automated values have colours of their own; the key list no longer names the default theme's colours.
- Command-line usage errors are one line; `tinvo devices`, `midi`, `inputs` and `probe` refuse arguments they do not take, and `render` refuses two of `--song`, `--region` and `--pattern`.
- Once neither input nor the screen has changed for two seconds, the editor draws every 50 ms instead of every 16 ms.
- The chorus pulls its sweep back to full size every 256 frames rather than once per audio block, so the sweep is the same at any buffer size.
- In the prompts, the cursor steps over a letter together with an accent written after it, and `Del` takes both.
- An undo or redo that would bring back more sample audio than a project may hold, after a file was loaded again longer, is refused.

### Fixed
- An export could write over the project itself (`song.tvo` typed as the file) or over a sample the project plays; it now writes only `.wav`, `.mid` and `.midi` files and refuses those two, and a folder.
- The editor exported a WAV file with a sampler track silent when its sample was missing; it now says which sample to load again. A MIDI file is still written.
- In the export prompt, choosing the loop region with no loop set showed pattern A and then stuck there; only the sources there are can be chosen.
- In step entry, a chord whose keys were pressed on two steps (the cursor moved between them) was undone as one change that left the second step changed.
- A recording that stopped by itself while a prompt was open moved the selection, so the prompt changed another track.
- A partial escape sequence that came too slowly ran its last bytes as keys (`ESC [` made `[` lower a velocity); it is dropped whole. Alt with a key, sent as ESC and the key, no longer runs the key, and the Linux console's F1 to F5 are read.
- A click in the same batch of input as a key or a resize acted on what the screen showed before them; it is dropped.
- A project file that could not be read hid its autosave; the recovery question now comes first, and quitting keeps both.
- On Linux and macOS, SIGTERM and SIGHUP end the session cleanly: the unsaved edits are autosaved and the terminal is given back.
- A sample path naming a named pipe or a device kept the editor waiting forever; only a file is opened.
- Two sessions closing the settings page at once could lose one's change; a save now holds the settings file's lock. A settings file that would grow past what TINVO reads is not written, a MIDI clock another session turned on is taken up here too, from the next Play, and lines that did not change stay as they were written, with their line ends.
- `tinvo settings` printed the settings file's path unescaped.
- On Windows, a key repeated by the console counted once, and characters outside the Basic Multilingual Plane (most emoji) were lost.
- A busy stream of input no longer holds up the audio recovery, MIDI and drawing.
- A group that came to rest stopped feeding the delay, reverb and chorus at the end of an audio block, not on its own frame, so a chorus it fed sounded different at another buffer size.
- In a song with no tempo points or tempo lane, a change of the tempo did not reach the delay inserts of tracks, groups and the master.
- A take queue filled by passed-step reports could drop the report that its layout had changed; that report keeps room of its own.
- A MIDI release after a reset could end a newer note on the same key.
- In one-shot mode a key let go kept its loop when the mode turned back; it now ends.
- The samples of a project together are limited to 2^27 frames, checked as each loads.
- A file of another program at a project's lock name is no longer emptied; the lock is refused.
- On macOS, a failed stop of the audio input no longer frees what its callback may still use.
- A delay no longer fed could skip part of its own repeats when one came back near the end of its memory, inside an audio block, so the longest delays sounded different at another buffer size.
- A paste whose text ended in the start of an escape sequence stayed open and took in the keys after it.
- A sequence whose bytes came slowly could hold up the editor; it has 25 ms in all.
- A click that waited behind a batch of input that ran out of time acted on what the screen showed before that batch.
- The settings were saved without the lock when a file of another program sat at the lock's name, and a lock file was recognised by its first word only; both are refused.
- SIGTERM or SIGHUP during the recovery question went unheeded, and the message on a signal said the edits were autosaved even when that failed.
- A project file that was a link to nothing counted as a new project, so `n` at the recovery question deleted its autosave.
- An export could write over a sample whose name is a link to a file since gone; a name that cannot be followed is refused.
- A take that lost a report of tracks being added or removed could put notes on the wrong tracks; it is not written.
- A pipe put at a sample's name just after it was checked could still keep the editor waiting.
- In one-shot mode a key let go made its note the first to give way to a new one.
- A settings file with mixed line ends had every line rewritten with one kind, and one with no line end at its end gained one.
- `tinvo render --stems` replaced the mix before finding that a stem's name was a folder, the project or a sample it plays.
- Some usage errors printed what was typed unescaped, over more than one line.
- On Windows, a key record repeating 65 times or more gave one key too many, and half of a surrogate pair stuck to a character after another key.
- In the key list, a wrapped description ran past the screen's edge.
- Writing over the second half of a wide letter left its accent behind.
- A second session that read a lock file while its holder was still writing it took the file for another program's and opened the project unlocked; the file is now read through the lock, so the project is reported as held.
- On Windows, a file of another program put at a lock's name just as a session checked it was emptied and deleted; the file is checked through the handle that holds the lock, and a lock file is deleted only by the session holding it, as it lets go.
- A take recorded into a sampler track that could not load it (its samples over the project's limit) said it was recorded into the track; it now says why it was not loaded.
- In pasted text, an ESC took the character after it with it.
- A project, settings or MIDI file name that was a named pipe could keep TINVO waiting; only a plain file is read, and a pipe is opened without waiting for a writer.
- On Linux and macOS, a session letting go of its lock could delete a lock file another session had put at the name since.
- Two usage errors (`--from` and `--to` naming a marker the song lacks, `bench --count` naming no scenario) printed what was typed unescaped.

## [0.24.1] - 2026-11-16

### Fixed
- A MIDI note-on dropped as late could leave another note on its key sounding past its end, until the dropped note's release; each note sent now carries a tag, and only its own release is skipped.
- With a JACK buffer longer than 1,024 frames, MIDI output placed notes too early and dropped some as late; a callback is now timed as a whole.
- A rawmidi output that took only part of a message had the message sent again from its start, which could leave a release never completed; its end now goes next, with or without another message after it.
- A terminal reporting a huge size could make TINVO try to allocate gigabytes; the screen is at most 1000 × 500.
- Exporting a long song in 1/32 steps many times over to a MIDI file could take seconds and hundreds of MiB for silence; an export that walks more than a million steps of a track is refused.
- A project with a very long sample path made every frame copy it; sample paths are at most 4096 bytes.
- A MIDI source that never paused could keep the input thread from closing and hold the editor in its MIDI loop, and a take recorded from it grew without limit; a take now keeps at most 100,000 keys and says how many it left out, and replacing keeps what a full take holds.
- Two WinMM ports could get the same id when one's name ended in ` #2`, leaving one of them impossible to choose.
- A sampler with no sample queued releases for notes it never played, and an idle synth worked out its LFO every sample.

## [0.24.0] - 2026-11-16

### Added
- Recording notes while the pattern plays (`C`). Each key played on the MIDI keyboard lands on its nearest step of the selected track (a swung step where swing puts it, or the next song entry's first step), with its velocity and its length in steps (measured by the engine, so a key held to the next swung step lasts one step). Its distance from the step is kept as micro-timing, landing where the key was played under a tempo ramp too, or dropped with `record_timing = quantize`. Notes on one step make a chord of up to four. With `record_mode = overdub` (the default) they add to the steps; with `replace` each step the playhead passes keeps only what that pass played. The take is one undo step, written when `C` or Stop ends it, before quitting or when the audio device goes; keys still held then end there, and playback goes on after `C`. Tracks inserted or removed while recording keep each note on the track it was played on.
- A count-in: with `count_in = 1` or `2`, recording from a stop first clicks that many bars of the pattern's time signature, the first beat of each bar higher, then starts on the beat. A key played within half a step before the count-in ends lands on the first step. The top bar shows the beat counted, then `● REC NOTES`.
- The settings page's options tab has the recording options next to the mouse.
- The sustain pedal (CC 64): keys released while it is down sound on until it lifts, and a recorded note lasts as long as it sounds. A key played again while the pedal holds it starts again.
- Pitch bend: synths and samplers bend every note they play by up to their new `Bend range` (0–24 semitones, 2 by default).
- The mod wheel (CC 1) moves the synth parameter its new `Mod wheel` names, from its value up to its maximum: the cutoff by default, or the resonance, envelope amount, oscillator mix, noise, pulse width, or one of the LFO amounts.
- MIDI channels (`H`): a track can have a channel of its own, whose notes and wheels play it whichever track is selected; several tracks on one channel play together, and the other channels play the selected track as before. The track list shows the channel after the track's type. Step entry and recording take only the notes that play the selected track.
- Project format 13: `midi_channel 3` in a track, and the synth's `bend_range` and `wheel` and the sampler's `bend_range`. Older files load with no channels, a 2-semitone bend and the wheel on the cutoff.
- MIDI file export: `tinvo render song.tvo song.mid` (with `--song`, `--region`, `--pattern`, `--from`/`--to` and `--loops`, at most 32), or a `.mid` file name in the editor's export prompt, writes a format 1 Standard MIDI File of the heard tracks' notes as TINVO plays them: swing, micro-timing, ratchets, note lengths, each track's part in each song entry, the time signatures, markers and the tempo of each entry, a ramp as one tempo per 16th note. Drums go to channel 10 as General MIDI notes; other tracks keep their MIDI channel or take the free ones.
- MIDI file import: `tinvo import song.mid song.tvo`, or `tinvo song.mid` to open it unsaved. Format 0 and 1 files with ticks per quarter note are read; each MIDI track and channel becomes a synth track and channel 10's drums become kick, snare, clap and hat tracks. Notes land on the nearest 16th-note step with micro-timing, chords of up to four notes, in patterns of whole bars (four bars of 4/4) reused where the music repeats; the tempo, later tempo changes (as tempo points, an entry starting at each bar line where the tempo changes), the first time signature and markers come along. What does not fit is counted and reported, and exporting an imported file gives the same project back.
- MIDI output: `Z` chooses an output (WinMM, the ALSA sequencer or rawmidi, CoreMIDI), and `V` sends the selected track there instead of sounding it, on its MIDI channel or channel 1, drums as General MIDI notes on channel 10. Notes leave in time with the audio, live notes go too, their releases held by the sustain pedal, and every note sent is released on Stop, when the track goes, is muted or soloed away, or when MIDI out is switched off. If the audio stops (for a quarter of a second beyond a few of its buffers), or the output changes, every note still sounding is released and a running receiver is stopped; a release the output refuses is tried again until it is taken. The track list shows `→` and the channel.
- MIDI clock: with `midi_clock = on`, 24 clocks per quarter note while playing, following tempo points and ramps, with Start, or Song Position and Continue from a later song entry, and Stop. `midi_delay` (up to 50 ms) sends everything later for an output heard sooner than the audio.
- `tinvo midi` lists the MIDI outputs too, and `--midi-out NAME` opens one at start.
- Project format 14: `midi_out true` in a track. Older files load with every track sounding.
- `tinvo fuzz midi` fuzzes the MIDI file reader: every file it accepts must read into a valid project, and exporting that and reading it again must be a fixed point.

### Changed
- Project files are read up to 64 MiB and the settings file up to 1 MiB; TINVO writes a few MiB at most. An action takes up to 8 keys, in the settings file and on the settings page.
- A recording never replaces a file: if another program created one at its name meanwhile, the take goes to the first free `-2.wav`, `-3.wav`, ... beside it, and the status says where.

### Fixed
- A bend or mod wheel message lost to a full mailbox is dropped quietly (the next one makes up for it), while a lost key or pedal message still lets every note go.
- When the ALSA sequencer overran and dropped MIDI events, or a sequencer or raw MIDI input failed, keys held then could sound on forever; every live note is now let go.
- If the terminal closed TINVO's input, the editor spun at full speed instead of ending (Linux and macOS).
- Device names, MIDI port names and paths printed by the command line could carry terminal escape sequences or line breaks; they are now printed escaped, on one line.
- A WAV file that could not be written (too many channels for its format) left its temporary file behind.
- The CoreAudio input callback took a mutable borrow of its whole state while the stopping thread read part of it.
- Kick, snare and clap envelopes could fall into denormal numbers under a long hit, which are slow on some processors.
- Tracks playing one sample file each loaded their own copy; they now share one, and a missing file is reported once.
- Grouped edits (a paste, a recorded take) built their undo step in time growing with the square of their size.

### Removed
- Unused accessors in the engine, the sampler and the mixer.

## [0.23.0] - 2026-11-15

### Added
- A step length per pattern: 1/8, 1/8 triplets, 1/16 (as before), 1/16 triplets or 1/32, set with `b` and `B` or the wheel over the top bar. The grid, the piano roll and the automation view draw beats and bars for it. A track playing its own pattern in a song entry plays it in that pattern's steps, cut where the entry ends. Swing moves the second step of each pair; triplet steps are not swung.
- A time signature per pattern, 1 to 16 beats of /2, /4, /8 or /16 notes, set with `k` `K` (beats) and `J` (the beat's note value) or the wheel over the top bar. It places the beat and bar lines in the grid, the piano roll and the automation view, and leaves playback alone. Copy and paste carry a pattern's step length and time signature.
- The synth's LFO can follow the tempo: `LFO sync` sets one cycle per note value, the delay's values from 1/32 to 1/2 and then 1/1, 2/1 and 4/1. A synced LFO starts its cycle when playback starts, so it lands on the beat in playback and export alike. `free` keeps the rate in Hz.
- Up to 8 ratchets per step.
- Tempo points: a song entry can start at a tempo of its own, set on the song view's tempo row with `{` `}` (or the wheel) and removed with `0`. The tempo holds until the next point, or with `/` ramps to it in a straight line. Steps under a ramp land on the exact integral of the tempo, so playback and export agree at any buffer size, and exports of the song or a region last as long as the song plays. Before the first point the song plays at the set tempo. The top bar shows the tempo playing while it differs from the set one, and the song view's title the tempo of the entry under the cursor.
- Project format 12: `pattern_division B 1/16T` for patterns whose steps are not 16ths and `pattern_meter B 6/8` for patterns not in 4/4, the synth's `lfo_sync`, and `tempo_point 4 128` and `tempo_ramp true` for the song's tempo. Older files load with 16th-note steps in 4/4, a free LFO and one tempo.
- `examples/showcase.tvo`, the song in the README's video: A minor at 118 BPM, an intro and two sections, with sidechained bass, a pad whose filter opens through the intro, a delayed arpeggio and a ratcheted snare fill.

## [0.22.0] - 2026-11-14

### Added
- `tinvo loopback [AUDIO] [--input NAME]` plays five short sweeps on an output and finds them in what an input hears, on either channel: it shows that both work end to end and measures the round-trip latency between them. At least two sweeps must be heard, each across its whole band.
- `tinvo probe` reports the longest gap between callbacks, and warns when it was longer than the device's buffer.
- A project is open in one session at a time. A second session opening it, or saving over it, is refused with the process that has it; the system releases the lock when a session ends, also in a crash.
- Untitled sessions autosave apart (`untitled.tvo.autosave`, `untitled-2.tvo.autosave`, ...), and one left by a crash is offered to the next untitled session.
- The piano roll and the automation view end with a song line: what the track plays in each song entry, the entries playing the edited pattern and the one playing now marked. A click opens the pattern the track plays in that entry.
- A settings page (`F2` or `P`) for keys, colours and the mouse. Changes work at once and are written into the settings file when the page closes, keeping its comments, the lines that did not change and what another session saved there.

### Fixed
- Two sessions on one project, or two untitled ones, no longer write the same autosave, and a session started while another runs is no longer offered the running one's autosave.
- The master limiter's running minimum could overflow its ring during a long release, letting a later peak through and making the next attack scan thousands of entries on the audio thread.
- A delay, reverb or chorus tail could replay old send input after a short audio block.
- Automated bus and master settings changed up to a block early, depending on the buffer size; they now change on their own frame, in playback and export alike.
- Synth noise in a chord depended on the buffer size, so playback and export differed.
- Exports no longer end before a long delay's echo that follows a quiet spell.
- Stems are never limited, even where a lane turns the limiter on.
- A tempo change while a swung step was due moved that step late.
- Loading a changed WAV file again now changes it for every track using it, in playback as in export.
- Turning a MIDI input off or switching it, or a release lost to a full queue, no longer leaves notes held.
- A finished recording that selects its track could leave the parameter cursor out of range and crash on the next key.
- A stepped strip setting (the compressor's key) never settled, so the strip recomputed its filters for good.
- Error messages escape control characters, so a crafted project file cannot send escape sequences to the terminal.
- Wide characters (CJK, emoji) in names take two columns and combining marks none, so the screen stays aligned.
- On a small terminal the parameter panel pages to the selected parameter instead of running off the screen, and a prompt keeps what is typed in view.
- The piano roll and automation titles no longer cut the key back to the grid, bus parameter names are no longer cut, and the settings page no longer shows the last view's message.

## [0.21.0] - 2026-11-14

### Added
- Per-track patterns in the song. In each entry a track follows the entry's pattern, plays a pattern of its own, or rests. A shorter pattern starts over within the entry and a longer one is cut off when the entry ends; automation follows the pattern the track plays. Exports and stems play the parts.
- The song view is a grid of entries and tracks: the song's own row on top, then one row per track showing `·` (the entry's pattern), its own pattern, or `-` (a rest). A click or the wheel works on every cell. Repeating an entry copies its parts.

### Changed
- In the song view `↑` and `↓` move between rows; `,` and `.` change the pattern under the cursor (they used to be `↑` and `↓`). `Del` on a track's row makes the track follow the entry.
- The grid, piano roll and automation view show the play column for each track where it plays the pattern on screen.
- Project format 11, which adds `parts` lines. Older files still load, with every track following.

## [0.20.0] - 2026-11-14

### Added
- Song markers. In the song view, `m` names the entry under the cursor (an empty name removes its marker), `PgUp` and `PgDn` jump to the previous and next marker, and `=` loops the section around the cursor: from the marker before it to the entry before the next one. A line under the title lists the markers (click one to jump there), `|` shows before a marked entry, and the title names the section the cursor is in. Markers move with their entries, and undo covers them.
- `tinvo render --from MARKER --to MARKER` exports part of the song: `--from` alone is that marker's section, `--to` stops where its marker starts. The export prompt names a loop region that matches markers, such as `section 'verse'`.

### Changed
- Project format 10, which adds `marker` lines. Older files still load.
- In the song view `m` names a marker; it did nothing there before.

## [0.19.0] - 2026-11-14

### Changed
- Drum parameters reach a hit that is still ringing: tune, the decays, click, tone and the clap's spread. They used to wait for the next hit.
- ALSA output and input open at a rate the device takes without resampling, 48 kHz when it can, instead of always at 48 kHz through ALSA's linear resampler. CoreAudio input runs at the device's own rate, as output already did. Recordings are written at that rate.

### Fixed
- Removing a track while it sounds, or undoing an added track, no longer cuts it off with a click: it fades out over 10 ms.

## [0.18.0] - 2026-11-13

### Added
- Mouse support in the editor. A click toggles a step, selects a track, mutes or solos it (`M`, `S`), starts and stops playback (the play state in the header), adds or removes a piano-roll note or an automation point, selects a song entry or a parameter, and chooses an entry in the device and MIDI lists. The right button only moves the cursor there, or puts a parameter back to its default. Dragging across a track's steps fills or clears them, and dragging from a piano-roll note sets its length; each drag is one undo step. The wheel changes the value under the pointer (tempo, swing, pattern, pattern length, a parameter, an automation point, a song entry) and scrolls the tracks, steps, piano roll and key list.
- `mouse = off` under a new `[options]` section of the settings file, to leave the mouse to the terminal (for selecting text without Shift).

### Changed
- The piano roll scrolls only when the cursor leaves the view, instead of keeping the cursor in the middle, so what is under the pointer stays put.

### Fixed
- The key list's title was cut off on terminals narrower than about 120 columns; it is shorter now.
- With no audio output, the message pointing to export named `e` even when export was bound to another key.

## [0.17.0] - 2026-11-13

### Added
- A settings file for keys and colours: `tinvo.conf` in `%APPDATA%\tinvo` on Windows, `~/Library/Application Support/tinvo` on macOS, and `$XDG_CONFIG_HOME/tinvo` or `~/.config/tinvo` elsewhere. `--settings FILE` reads another one. Under `[keys]`, a line such as `undo = u ctrl+z` gives an action its keys, and an empty value leaves it with none; under `[theme]`, `base = light` picks a built-in theme and a line such as `cursor = black on 214 bold` sets a role's colour. Anything left out keeps its default. A mistake stops TINVO before it takes over the terminal and names its line; a key given to two actions that are active at the same time is refused, naming both.
- `tinvo settings [FILE]` checks the settings and prints the whole file: every action and colour role, what it does and what it has now.
- A `light` theme for terminals with a light background.
- Colours from the 256-colour palette (`0`–`255`) and 24-bit colours (`#rrggbb`), for terminals that support them.

### Changed
- Hints, status messages and the key list (`?`) show the keys actually bound, so they follow the settings file. The key list scrolls with the arrow keys and `PgUp`/`PgDn`, and any other key closes it.

### Fixed
- The piano roll now draws a note held past the end of the pattern on the pattern's first steps, where it goes on sounding when the pattern repeats; it was cut off at the last step. Steps beyond the pattern's length, kept from when it was longer, no longer draw held notes.

## [0.16.0] - 2026-11-13

### Added
- A test that the audio path does not allocate (`tests/realtime.rs`, part of `cargo test`). A counting allocator watches every call into the engine while songs play, while thousands of random edits, cues, auditions, sample changes and live-track changes arrive between callbacks of 1 to 4096 frames, and while live notes, recorded input and MIDI bytes pass through their queues. An allocation fails the test and prints where it came from.
- A sampler scenario in `tinvo bench`: eight voices resampled through the sinc interpolator, looping, through the filter.
- `tinvo bench --check`, which fails when a scenario's mean cost per callback is over its time budget. CI runs it on Windows, Linux and macOS.
- Instruction budgets: on x86-64 Linux, CI counts each scenario's instructions per second of audio with Valgrind's cachegrind (`tinvo bench --instructions bench/instructions.txt`) and fails when one is more than 10 % over its budget. Unlike time, the count does not depend on how busy the machine is, so it catches small regressions.

### Changed
- `tinvo bench` now plays each scenario in callbacks of 128 frames, as a device would, and reports the mean, 99th percentile and worst callback as a share of the period, next to the real-time factor and the budget.

## [0.15.0] - 2026-11-13

### Added
- `tinvo fuzz project|wav|edits`, a fuzzer for what TINVO reads and keeps, written with `std` alone. It mutates project files, WAV files and scripts of edits, and checks on every input that nothing panics. For projects: an accepted file saves to text that loads back equal, is rebuilt exactly by its own edits, and renders without a non-finite sample. For WAV files: the header reader, the decoder, the block reader and the sample loader agree, and the sample renders finite through a plain and a heavily processed track. For edits: every edit is undone exactly by its inverse. A failing input is reduced and saved, and `tinvo fuzz TARGET --check FILE` replays it. CI fuzzes each target for 60 seconds on every push, and `cargo test` runs a short fuzz of each.

### Fixed
These were all found by the fuzzer.
- Sampler: with the start point after the end point, the next note panicked the audio thread, and so did turning the knob while a note played. Now no note starts, and playing voices stop at the end point. This has been there since the sampler arrived in 0.4.0.
- Sampler: a float WAV holding huge values (up to the largest `f32`) played as infinite output, which then stayed in the filters and effects for the rest of the session. Loaded samples are now limited to ±1024 (+60 dBFS); non-finite values were already replaced by silence.
- A sample path with a folder or file name that starts or ends with whitespace is now refused when loading. Project files trim each line, so such a path came back changed and the sample went missing; a path made only of spaces made the saved project impossible to open.

### Changed
- The WAV reader's documentation now says that 32-bit integer samples at full scale decode to exactly 1.0, since `f32` has 24 bits of precision. It had said every integer sample stays below 1.

## [0.14.0] - 2026-11-12

### Added
- Crash-safe autosave. While a project has unsaved edits, TINVO writes it every 5 seconds to `song.tvo.autosave` next to `song.tvo`, or, for a project that was never saved, to `untitled.tvo.autosave` in TINVO's state directory (`%LOCALAPPDATA%\tinvo` on Windows, `~/Library/Application Support/tinvo` on macOS, `$XDG_STATE_HOME/tinvo` or `~/.local/state/tinvo` elsewhere). Each write is atomic, so the autosave is always a whole project. Saving deletes it, and so does quitting normally.
- Recovery. If TINVO starts and finds an autosave, the last session ended without saving (a crash, a kill, a lost terminal). It asks before anything else: `y` recovers the edits, which stay unsaved until you save; `n` discards them and deletes the autosave; `q` quits and asks again next time. An autosave that cannot be read is renamed to `….autosave.unreadable` and reported, so nothing overwrites it.
- When the session ends on a terminal error or a panic, the unsaved edits are written to the autosave right away rather than at the next interval.

### Fixed
- The `Tab` hint in the output list no longer says low latency is WASAPI-only; it works on macOS too since 0.13.0.

## [0.13.1] - 2026-11-12

A review of the 0.13.0 backends against their documentation and sources (alsa-lib, the kernel's sequencer, `aseqdump`, PipeWire's JACK, Apple's headers and technical notes), with what it found fixed.

### Fixed
- macOS: after a low-latency stream closed, the short period stayed in force for the rest of the session, because the HAL keeps one period per process. Closing the stream now puts the device's period back, so turning low latency off really turns it off.
- Linux: the ALSA sequencer reader stops on an error that would repeat, instead of spinning on `poll`.
- Linux: JACK recording no longer takes PipeWire's monitor ports (`…:monitor_FL`), which carry the playback, for a capture source.

### Changed
- macOS: if stopping the output unit fails, the render state is kept rather than freed, so a callback that might still run cannot touch freed memory. The device-lost flag is never freed, since the HAL does not say when a removed listener has finished.

### Verified
- JACK through PipeWire's own JACK library (PipeWire 0.3.65 on Debian 12, with `pw-jack`): samples go through unchanged. CI now runs the JACK tests against both jackd and PipeWire.

## [0.13.0] - 2026-11-12

### Added
- JACK on Linux, for output and recording: `--device jack` (or `jack` in the `O` list, which shows it while a server runs). It works with jackd and with PipeWire's JACK implementation, so TINVO joins PipeWire's graph directly. The ports are `tinvo:out_L`/`out_R` and `tinvo-in:in_L`/`in_R`, connected to the first two physical ports on start. libjack is loaded at run time, so it is not needed to build or run TINVO.
- MIDI input through the ALSA sequencer on Linux, which also sees software clients (virtual keyboards, other programs). Ports are named `seq:<client>:<port>`. Where there is no sequencer, TINVO falls back to rawmidi as before.
- `tinvo probe --low-latency` and the `Tab` key in the `O` list now work on macOS: the output asks the device for a 64-frame period, or its minimum if that is larger.

### Changed
- macOS output plays through an output audio unit on the HAL instead of an AudioQueue. It renders straight into the device's buffer at the device's own sample rate and period, so there is less latency and no resampling. A chosen device that disappears is reported as lost. Recording still uses an AudioQueue.
- ALSA's own `jack` plugin PCM is no longer listed; the native JACK entry replaces it.

## [0.12.0] - 2026-11-12

### Added
- Audio input and recording: WASAPI capture on Windows, ALSA capture on Linux, an AudioQueue input on macOS. `tinvo inputs` lists the input devices, and `tinvo record OUT.wav [SECONDS] [--input NAME]` records to a file and reports the length, peak and any dropped frames.
- `I` in the editor records into the selected sampler track. The take is written next to the project as `<project>-<track>-NN.wav`, a 32-bit float WAV with the device's sample rate and its first one or two channels, so nothing the device delivered is changed. `I` again stops it and loads it into the track as one undo step; undo keeps the file. If tracks are inserted or removed meanwhile, the take still goes to its own track. A take whose track was deleted is kept as a file.
- The `O` device list has an input page (`←` `→`), and `--input NAME` picks the input from the command line.
- While recording, the header shows `● REC`, the elapsed time and the input level.

### Changed
- A device name that matches nothing says "no device matches" for inputs and outputs alike.

## [0.11.0] - 2026-11-12

### Added
- MIDI input: WinMM on Windows, ALSA rawmidi on Linux, CoreMIDI on macOS. `tinvo midi` lists the inputs. The editor opens the first one it finds. `--midi NAME` picks another (by id or a unique part of its name), `--midi none` turns MIDI off, and `M` in the editor switches inputs.
- Live playing: notes from the keyboard sound on the selected track. They go from the MIDI thread straight to the audio engine through a lock-free mailbox, not through the UI, and start at the beginning of the next audio callback. Drums hit at their own pitch whatever the key. Up to 32 notes can be held at once; one more releases the oldest.
- Step entry: with `R` on, each key writes the step under the cursor (velocity from the key, length and other settings from the track's brush), and the cursor moves on when every key is up. Keys held together write a chord of up to four notes as one undo step. On drum tracks only the velocity is taken.
- The header shows `REC` while step entry is on and a MIDI activity light while an input is open.

## [0.10.0] - 2026-11-12

### Added
- `tinvo devices` lists the output devices (the system default marked), and `--device NAME` plays on one, given by its id or a unique part of its name, in the editor and in `tinvo probe`.
- `O` in the editor opens the output device list: the system default (which follows changes) or a specific device, switched without leaving the session.
- The editor keeps the audio going when devices change. A lost stream (device unplugged, driver reset) is reopened, retrying every 1 s and backing off to 8 s. When the system default changes (WASAPI), the editor moves to the new default. While a chosen device is missing it plays on the default and returns to the chosen one when it reappears. Reconnecting stops playback, and nothing is lost.
- `--low-latency` (and `Tab` in the device list) asks WASAPI for the device's smallest shared-mode period through `IAudioClient3`. Drivers whose smallest period is their default report that low latency is unavailable, and the normal stream is used.
- `tinvo probe` reports the device, the period and the low-latency state.

### Changed
- ALSA lists the PCMs its hints offer for playback and opens the chosen one; CoreAudio lists the devices with output streams and plays on the chosen one by its UID. Both still default to the system default.

## [0.9.0] - 2026-11-12

### Added
- A third effect bus, a stereo chorus (two swept taps per side, a quarter cycle apart between the sides, with rate and depth), fed by a new chorus send on every track.
- Sidechain compression: every track has a key send into a key bus, taken from the instrument before the strip and the fader (so a muted track still keys), and each compressor can listen to the key bus instead of its own input.
- Bus and master settings can be automated: `A` on the buses and master page gives the setting a lane on the current track. One lane in the project can hold each setting; removing the track or stopping playback returns it to its knob value.
- Meters in the editor: compressor gain reduction on the channel-strip page, the limiter's gain reduction and momentary, short-term and integrated loudness (since playback started) on the buses and master page, and short-term loudness in the header.
- The demo ducks its bass under the kick through the key bus and puts chorus on the open hat.

### Changed
- The drive runs at twice the sample rate (polyphase IIR half-band filters, 99 dB stopband) on top of its antiderivative antialiasing: aliasing of a hard-driven 4.5 kHz sine falls from -25 dB (plain waveshaper) to -73 dB, and the top end is kept (-1.1 dB at 15 kHz, was -5.1 dB). Projects that use drive sound slightly different; everything else renders exactly as in 0.8.0.
- The reverb pre-delay glides to a new setting instead of jumping.
- Project files are now format 9 (`comp_key`, `send_chorus` and `send_key` parameters, chorus `mix` lines, lanes on bus and master settings). Formats 1–8 still load.

### Fixed
- Long delay-time glides stalled up to about 37 frames short of the new time (f32 rounding at the slowest tempos) and then kept interpolating; they now land exactly.

## [0.8.0] - 2026-11-06

### Added
- Two effect buses fed by sends on every track: a tempo-synced delay (1/32 to 1/2, straight, dotted and triplet; feedback, a tone low-pass in the feedback path, stereo or ping-pong) and an algorithmic reverb (an eight-line feedback delay network with decay time, damping and pre-delay). Sends are taken after the fader and pan, so mute, solo and fader moves apply to them.
- A true-peak limiter on the master: 1.5 ms look-ahead, ceiling and release, 4× oversampled peak detection. Exports compensate its look-ahead, so they still start on the first beat; with it off, nothing in the signal path changes.
- `tinvo render` and the in-app export report integrated loudness (ITU-R BS.1770-4, gated, in LUFS) and the true peak alongside the sample peak.
- `f` now steps through three panel pages: instrument, channel strip (now with the two sends) and buses and master. Send levels can be automated; bus and master settings cannot yet.
- The demo sends its snare and clap to the reverb and its open hat and clap to the delay, and runs 3 dB hotter into the limiter.

### Changed
- Project files are now format 8, which adds `send_delay` and `send_reverb` parameters and `mix <id> <value>` lines; only settings away from their defaults are written. Formats 1–7 still load and sound exactly as before.
- Stems are taken before the master limiter and carry their own share of the delay and reverb returns.

## [0.7.0] - 2026-11-06

### Added
- A channel strip on every track, between the instrument and the fader: high-pass (12 dB/octave), low shelf, mid bell and high shelf (±18 dB), a compressor (threshold, ratio, attack, release, makeup, 6 dB soft knee) and drive (antialiased `tanh` saturation). At its defaults the strip is bypassed bit-exactly and costs nothing.
- `f` switches the parameter panel between the instrument and the strip. Strip parameters can be automated like any other.
- Strip parameter changes glide over about 20 ms, so turning a knob or a hold point does not click. The high-pass and the drive, which are not transparent even at their lowest settings, crossfade in and out over 10 ms; a compressor turned down to 1:1 releases at its release time; an opened project starts on its strip settings instead of gliding into them, so export and playback match from the first sample.
- `tinvo bench` also measures the demo with every strip stage on and the mid band swept.
- The demo uses the strip: high-passed hats, snare and clap, a low shelf on the kick, a compressed and driven bass.

### Changed
- Project files are now format 7, which adds the strip's `param` lines; only settings away from the neutral defaults are written. Formats 1–6 still load.
- Export streams to disk: memory use no longer grows with the length of the export. A 17-minute song took 771 MB to export before and takes 7 MB now; the files are byte-for-byte the same. Stems are written the same way.
- Exports and saves write to a uniquely named temporary file created with `create_new` (it never opens an existing file or link) and rename it over the target. A failed export leaves nothing behind and does not touch an existing file.
- Loading a sample reads the WAV header first and refuses a file that is too long before reading its audio, which is then read in blocks of at most 64 KiB and mixed to mono as it goes.
- The audio callback spends a fixed work budget on commands; adding or removing a track (which moves whole track slots, about 30 µs) counts as 512 simple edits. The rest wait, in order, for the next callback.
- Samples that no track uses and no undo or redo step can bring back are freed.

### Fixed
- Changing samples faster than the UI collected the released ones could overflow the queue that returns them, and the engine then leaked them on purpose. The UI now counts every sample it has handed to the engine, including those of the project it opened with, and keeps at most as many in flight as that queue holds.

## [0.6.0] - 2026-11-06

### Added
- Automation lanes: up to 4 per track, for volume, pan or any instrument parameter. Points are set per pattern and step. A hold lane keeps each point's value until the next point; a ramp lane glides to it, in the parameter's own scale (frequencies glide geometrically).
- `A` in the parameter panel gives the selected parameter a lane and opens the automation view; `A` in the grid toggles the view. In the view, `Enter`/`x` adds or removes a point, `[` `]` `{` `}` change its value, `/` switches hold and ramp, `-` frees the lane.
- Copy, paste and clear of a pattern include its automation points.
- The demo bass opens its filter across the fill pattern.

### Changed
- Project files are now format 6, which adds `lane` and `point` lines. Formats 1–5 still load.
- While a parameter is automated, turning its knob sets the value it returns to when playback stops and before the first point of a pattern.
- `tinvo bench` renders the demo song instead of pattern A.

## [0.5.0] - 2026-11-06

### Added
- 16 patterns (A–P) per project, each with its own length. `n`/`N` picks the pattern to edit; while a pattern plays, the picked one takes over when the current one ends.
- `y`, `Y` and `X` copy, paste and clear a pattern. A paste or a clear is one undo step.
- Song view (`S`): a chain of up to 256 patterns with a loop region (`[` `]`, `-` removes it). `Space` in the song view plays the song from the cursor.
- Export of the song, the pattern being edited or the loop region (`←`/`→` in the export prompt). `tinvo render` takes `--song`, `--region` and `--pattern A-P`, and by default renders the song if it has entries.
- `tinvo render --stems` also writes one WAV per audible track. The stems are the same length and add up to the mix.
- The demo now has a fill pattern and a song (A A A B).

### Changed
- Project files are now format 5, which adds patterns, `song` and `loop` lines. Formats 1–4 still load, into pattern A.

## [0.4.0] - 2026-11-06

### Added
- Sampler instrument (add-track key `7`): plays a WAV file (16/24/32-bit PCM or 32-bit float, any sample rate) with 8 voices, root note, tune and fine tune, start/end points, a loop with its own start, gate or one-shot mode, ADSR, and a low-pass filter.
- Windowed-sinc interpolation (8 taps, polyphase) by default, with linear as an option. At the root pitch, playback returns the original samples.
- `o` loads a WAV file into the selected sampler track. Loading is one undo step, and deleting a sampler track and undoing brings its sample back.
- `tinvo render` plays sampler tracks and stops with an error if a sample file is missing.

### Changed
- Project files are now format 4, which adds a `sample` line to sampler tracks. A sample inside the project's folder is stored as a relative path, so the folder can be moved. Formats 1–3 still load.
- Sample buffers that the engine releases go back to the UI thread through a queue, so the audio thread never frees memory.

## [0.3.0] - 2026-11-06

### Added
- Chords: up to 4 notes per step. `c` cycles major, minor, 7, m7, maj7 and sus4; chord steps are green in the grid.
- Piano roll (`v`) for melodic tracks: `↑`/`↓` pitch, `PgUp`/`PgDn` octave, `Enter` adds or removes a note.
- Micro-timing: `(` and `)` move a step up to half a step early or late, in 1/24-step ticks.
- Synth pulse width with LFO modulation, a noise source, and unison with detune.
- `tinvo bench` also measures a worst-case synth track.

### Changed
- Project files are now format 3. Formats 1 and 2 still load.
- Pitch keys transpose a whole chord and keep it inside the MIDI range.
- CI runs on pushes to `main`, on tags and on pull requests, instead of on every branch push.

## [0.2.0] - 2026-11-06

### Added
- Undo and redo (`u`/`U`, `Ctrl+Z`/`Ctrl+Y`) with a 1000-step history. Quick repeats of the same adjustment undo as one step.
- Swing from 50 % to 75 % (`g`/`G`).
- Per-step chance (`-`/`=`) and ratchets of 1–4 hits (`/`).
- Synth glide, an LFO (sine, triangle, saw, square, sample & hold) routed to pitch, cutoff and level, and velocity → cutoff.
- The closed hi-hat chokes the open hi-hat.
- Continuous integration on Windows, Linux and macOS.

### Changed
- Project files are now format 2. Format 1 files still load.

## [0.1.0] - 2026-11-06

### Added
- Real-time engine with a sample-accurate step sequencer, mixer and meters.
- 8-voice subtractive synth and five synthesized drums.
- Native audio output through WASAPI, ALSA and CoreAudio.
- Keyboard-driven terminal editor.
- `.tvo` project files and WAV export.
- Command-line tools: `render`, `demo`, `probe` and `bench`.

[Unreleased]: https://github.com/IACBI/tinvo/compare/v0.34.0...HEAD
[0.34.0]: https://github.com/IACBI/tinvo/compare/v0.33.1...v0.34.0
[0.33.1]: https://github.com/IACBI/tinvo/compare/v0.33.0...v0.33.1
[0.33.0]: https://github.com/IACBI/tinvo/compare/v0.32.0...v0.33.0
[0.32.0]: https://github.com/IACBI/tinvo/compare/v0.31.1...v0.32.0
[0.31.1]: https://github.com/IACBI/tinvo/compare/v0.31.0...v0.31.1
[0.31.0]: https://github.com/IACBI/tinvo/compare/v0.30.1...v0.31.0
[0.30.1]: https://github.com/IACBI/tinvo/compare/v0.30.0...v0.30.1
[0.30.0]: https://github.com/IACBI/tinvo/compare/v0.29.1...v0.30.0
[0.29.1]: https://github.com/IACBI/tinvo/compare/v0.29.0...v0.29.1
[0.29.0]: https://github.com/IACBI/tinvo/compare/v0.28.1...v0.29.0
[0.28.1]: https://github.com/IACBI/tinvo/compare/v0.28.0...v0.28.1
[0.28.0]: https://github.com/IACBI/tinvo/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/IACBI/tinvo/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/IACBI/tinvo/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/IACBI/tinvo/compare/v0.24.1...v0.25.0
[0.24.1]: https://github.com/IACBI/tinvo/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/IACBI/tinvo/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/IACBI/tinvo/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/IACBI/tinvo/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/IACBI/tinvo/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/IACBI/tinvo/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/IACBI/tinvo/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/IACBI/tinvo/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/IACBI/tinvo/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/IACBI/tinvo/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/IACBI/tinvo/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/IACBI/tinvo/compare/v0.13.1...v0.14.0
[0.13.1]: https://github.com/IACBI/tinvo/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/IACBI/tinvo/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/IACBI/tinvo/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/IACBI/tinvo/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/IACBI/tinvo/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/IACBI/tinvo/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/IACBI/tinvo/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/IACBI/tinvo/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/IACBI/tinvo/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/IACBI/tinvo/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/IACBI/tinvo/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/IACBI/tinvo/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/IACBI/tinvo/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/IACBI/tinvo/releases/tag/v0.1.0
