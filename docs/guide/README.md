# The TINVO guide

How to make music with TINVO, from the first beat to a finished mix. The [README](../../README.md) covers installing it; this guide starts once `tinvo` runs.

1. [Your first song](1-first-song.md): a beat, a bass line, chords, a song and an export, step by step.
2. [Sounds](2-sounds.md): the sounds that come with TINVO, the synths, drums, sampler, slicing, plugins and automation.
3. [Recording](3-recording.md): a MIDI keyboard, vocals and guitars on audio tracks, takes and comps, and fitting recordings to the song.
4. [Mixing and export](4-mixing.md): the channel strip, groups, sends and inserts, the master, loudness and stems.
5. [Troubleshooting](5-troubleshooting.md): when something does not work.

## How TINVO thinks

A few words the guide uses throughout:

- **Track**: one instrument (a synth, a drum, a sampler, a plugin) or one row of recordings (an audio track). Up to 32.
- **Step**: one cell of the grid, a 16th note unless the pattern says otherwise. A step holds a note or a chord of up to four notes, with a velocity, a length in steps, a chance, ratchets and a little timing of its own.
- **Pattern**: a loop of 1 to 64 steps for every track at once, `A` to `P`. Each has its own step length and time signature.
- **Song**: a row of up to 256 entries, each playing a pattern. In an entry, a track can play another pattern or rest. Markers name sections; a loop region repeats part of the song.
- **Clip**: a stretch of a WAV file placed on an audio track, at a song entry and a point inside it. A **take** is a recording that became a clip.
- **Panel**: the selected track's parameters, a page at a time (`f`): instrument, channel strip, arpeggiator, group, buses and master, insert effects.
- **Undo**: almost everything is one undo step (`u`), up to 1000 back, and `U` redoes.

## Reading this guide

A line that starts with **Press:** lists keys to press in order; `→` ×4 means four presses, and "type" means typing the text after it. The screens are what TINVO draws at that point, at 100×24. They are not pictures made by hand: a test plays every **Press:** line into the editor and checks that it draws exactly these screens, so the guide always matches the TINVO it ships with. Keys are the defaults; if you changed yours, `?` shows them.
