# 5. Troubleshooting

What to try when something does not work, roughly in the order people run into it.

## Starting

**Windows says it protected your PC.** The downloads are not signed with a paid certificate. Choose "More info", then "Run anyway". To check the file is the one this repository built, compare it with `SHA256SUMS` on the release page, or run `gh attestation verify FILE --repo IACBI/tinvo`.

**macOS says the developer cannot be verified.** In the unpacked folder, run `xattr -d com.apple.quarantine tinvo`, then start it again.

**Linux: "error while loading shared libraries: libasound.so.2".** Install the ALSA library: `libasound2` (Debian, Ubuntu) or `alsa-lib` (Fedora). The download needs glibc 2.35 or newer; on an older system, build TINVO from source (see the README).

**"TINVO needs at least 64x16".** Make the terminal window larger, or the font smaller. 100×30 or more shows a whole pattern and most of the panel.

**Lines and blocks look broken.** TINVO draws with Unicode box and block characters and ANSI colours. Use a terminal with UTF-8 and a font that has them: Windows Terminal on Windows, and any current terminal on Linux and macOS. The default theme is dark and brings its own background; `light` is for bright rooms, and `terminal` uses your terminal's own colours and is made for a dark background (`F2`, Colours, `base`). Use `terminal` too if the colours look wrong, as in a terminal with only 16 of them.

**"… is open in another TINVO session".** A project is opened by one session at a time. Close it there. If that session is gone (it crashed or the machine restarted), the lock goes with it and the project opens normally.

## Sound

**No sound.** In order:
1. The status line says "No audio output" when TINVO could not open a device. `tinvo probe 3` opens the default device for three seconds and reports what went wrong; `tinvo devices` lists the devices, and `O` in the editor (or `--device NAME`) picks one.
2. A track with `M` or another track with `S` set is silent. `m` and `s` turn them off.
3. `Space` plays the pattern you are editing. If it is empty, press `n` to find the pattern with notes, or play the song from the song view (`S`, then `Space`).
4. Check the track's `Volume`, the system volume, and which device the system plays on.

**Crackles or dropouts.** The header shows how much of each audio callback TINVO uses (`CPU`). As it nears 100 %, the computer cannot keep up: turn off low-latency output (`O`, `Tab`), use fewer voices of unison, fewer plugins or fewer effects. `tinvo bench` measures how fast this machine renders. An export never crackles: it renders offline, as fast as it can.

**Linux: JACK or PipeWire.** TINVO uses ALSA's `default` unless you pick JACK from the device list (`O`), which shows it while its server runs, or start it with `--device jack`. With PipeWire, `pw-jack tinvo --device jack` makes sure PipeWire's JACK library is the one it loads.

**Recorded takes are late.** Measure the round trip (`tinvo loopback --input NAME --save`, chapter 3) with the devices and buffer settings you record with.

**Notes from my MIDI keyboard do nothing.** `tinvo midi` lists the inputs TINVO can see; `M` picks one in the editor. Notes play the selected track, unless a track has a MIDI channel of its own (`H`). On Linux, TINVO reads MIDI through the ALSA sequencer, or the raw MIDI devices when the sequencer is not there.

## Keys

**A key does nothing, or something unexpected.** `?` lists every key as it is now, for the part of the editor you are in; most keys do different things in the grid, the panel, the song view and the clip view. A key needs the cursor in the right place: parameter keys need `Tab` into the panel, clip keys need the clip view (`'`).

**My keyboard layout makes some keys awkward.** On many layouts (Turkish, German, French and others), `[ ] { } | \` need `AltGr`, which works. To move an action to another key, open the settings page (`F2` or `P`), go to the action on the Keys tab, press `Enter` and then the new key; `Del` removes a key and `r` puts back the default. Changes are saved to the settings file:

| System | Settings file |
|---|---|
| Windows | `%APPDATA%\tinvo\tinvo.conf` |
| macOS | `~/Library/Application Support/tinvo/tinvo.conf` |
| Linux | `~/.config/tinvo/tinvo.conf` (or `$XDG_CONFIG_HOME/tinvo`) |

`tinvo settings` checks the file and prints every setting. If it has a mistake, TINVO says which line before it starts.

**Selecting text in the terminal does not work.** TINVO uses the mouse. Hold `Shift` while selecting (in most terminals), or set `mouse = off` on the settings page.

## Files

**A sample or clip is missing.** A project stores the paths of its WAV files, not the audio. Keep them in the project's folder (or below it), and move or share the whole folder; paths there are stored relative to the project. A clip whose file is missing shows as `?` in the clip view, and a WAV export is refused until it is back.

**"This project plays files on another computer" (Windows).** The project names files on a server, such as `\\nas\music\kick.wav`. Opening them makes Windows connect to that server and may sign you in to it, so TINVO asks before it does. Say `y` if you know the server. `n` opens the project without those files; type a file's path yourself to load it after all. A sound or an SFZ instrument you load later goes without such files, with no question. To always allow a server, name it in the settings file under `[options]`, as in `trusted_servers = nas`; `tinvo render` and `tinvo sfz`, which cannot ask, go by that list too.

**TINVO crashed, or the computer did.** Unsaved changes are autosaved every few seconds, beside the project as `NAME.tvo.autosave` (for a project never saved, in TINVO's own folder: `%LOCALAPPDATA%\tinvo` on Windows, `~/Library/Application Support/tinvo` on macOS, `~/.local/state/tinvo` on Linux). The next start asks whether to recover them.

**Saved with a newer TINVO, cannot open with an older one.** A project saved by a newer version can use a newer format. Use the newer version, or keep a copy saved before you upgraded.

## Plugins

**My plugin is not in the list.** TINVO plays CLAP plugins only, not VST, VST3 or AU. It looks in CLAP's standard folders:

| System | Folders |
|---|---|
| Windows | `C:\Program Files\Common Files\CLAP`, `%LOCALAPPDATA%\Programs\Common\CLAP` |
| macOS | `/Library/Audio/Plug-Ins/CLAP`, `~/Library/Audio/Plug-Ins/CLAP` |
| Linux | `~/.clap`, `/usr/lib/clap` |

and in the folders `CLAP_PATH` lists. `tinvo plugins --rescan` reads them all again and says why a file could not load. In the editor, `&` shows what could not play.

## Reporting a problem

Open an issue at [github.com/IACBI/tinvo/issues](https://github.com/IACBI/tinvo/issues) with what you did, what happened, what you expected, `tinvo --version`, your system and your terminal. A project file that shows the problem helps most. Security problems go privately, as [SECURITY.md](../../SECURITY.md) describes.
