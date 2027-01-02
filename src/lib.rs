//! TINVO — a terminal-based digital audio workstation.
//!
//! An overview of the main modules (the full list, and how they fit
//! together, is in `docs/ARCHITECTURE.md`):
//!
//! ```text
//!   app        keyboard-driven UI state machine and drawing
//!   tui        terminal I/O (raw mode, key decoding, diffing screen buffer)
//!   audio      native real-time output backends (WASAPI / ALSA / JACK / CoreAudio)
//!   autosave   crash-safe autosave of unsaved edits, and their recovery
//!   clap       CLAP plugin files: finding them and reading what they offer
//!   render     offline rendering, sharing the exact real-time code path
//!   project    document model, edits, persistence
//!   smf        Standard MIDI File export and import
//!   servers    which other computers files may be opened on
//!   sounds     sound files, and the sounds that come with TINVO
//!   engine     real-time audio graph: transport, tracks, mixer
//!   instrument synthesizers, sampler and drum voices
//!   arp        the arpeggiator: which note of a held chord comes when
//!   sample     loaded audio samples and their interpolation
//!   clip       audio clips on audio tracks: their audio and their player
//!   clipview   the clip view's layout: the song in time, and where clips sound
//!   stream     long clip files read from disk ahead of where they play
//!   sfz, slice SFZ instruments and sliced samples, as sampler zones
//!   scale      keys and scales, and steps moved along them
//!   tap        the tempo of a key tapped on the beat
//!   warp       offline time-stretching, transposing and pitch correction
//!   rework     a clip reworked by `warp` into a new file
//!   dsp        allocation-free signal-processing primitives
//!   rt         lock-free primitives for crossing the real-time boundary
//!   wav        WAV encoding/decoding
//! ```

#![deny(unsafe_op_in_unsafe_fn)]

pub mod align;
pub mod app;
pub mod arp;
pub mod audio;
pub mod autosave;
pub mod base64;
pub mod bench;
pub mod clap;
pub mod clip;
pub mod clipview;
pub mod dsp;
pub mod engine;
pub mod fsutil;
pub mod fuzz;
pub mod group;
pub mod insert;
pub mod instrument;
pub mod keymap;
pub mod lock;
pub mod loopback;
pub mod midi;
pub mod mix;
pub mod note_take;
pub mod plugins;
pub mod project;
pub mod record;
pub mod render;
pub mod rework;
pub mod rt;
pub mod sample;
pub mod scale;
pub mod servers;
pub mod settings;
pub mod sfz;
pub mod slice;
pub mod smf;
pub mod sounds;
pub mod stream;
pub mod strip;
pub mod tap;
pub mod theme;
pub mod tui;
pub mod warp;
pub mod wav;
