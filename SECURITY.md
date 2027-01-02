# Security policy

Author: 𝓐.𝓒.𝓑

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it privately through GitHub instead: [open a private vulnerability report](https://github.com/IACBI/tinvo/security/advisories/new). It stays private between you and the maintainers, and the discussion, the fix and the advisory stay in one place.

A useful report says which version you ran (`tinvo --version`), on which system, what you did, and what happened. If a file triggers it, attach the file.

The fix ships in a new release, with an advisory that credits you unless you would rather not be named.

## Supported versions

Only the latest release gets fixes. TINVO is before 1.0, so a fix is not backported to older versions.

## What counts

TINVO reads input it did not write: `.tvo` project files, WAV files, Standard MIDI Files, SFZ instruments and the files they include, the settings file, MIDI bytes and terminal input. Anything one of these can do beyond being refused with an error is a security problem: a crash, a hang, unbounded memory use, reading or writing files it should not, or running code. The project, WAV, MIDI file and SFZ readers and the edit model are fuzzed in CI (`tinvo fuzz`), and a reproducing input is the most helpful thing a report can carry.

TINVO has no network code, but it opens the files a project or an SFZ instrument names. On Windows one of those can be on another computer (`\\server\share\kick.wav`), and touching it makes Windows connect there and may sign you in. So TINVO touches no such file on the word of a project or an instrument alone: the server has to be in `trusted_servers` in the settings, be where the project itself is, where you started TINVO or where you named a file, or be one you said yes to. A way around that is a security problem. What it cannot see is a link or a drive letter on your own computer that leads to another one. The programs it starts are itself, as `tinvo scan-clap`, to read each CLAP plugin file apart from the editor, and `valgrind`, only for `tinvo bench --instructions`. A CLAP plugin is code that runs inside TINVO by design; what a plugin you install does is not TINVO's to contain. It calls operating-system audio, MIDI and terminal APIs through its own FFI; a memory-safety bug in that code counts too.
