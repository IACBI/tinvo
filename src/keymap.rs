//! Which key does what: the editor's actions, the keys they start with, and
//! the user's bindings from the settings file.
//!
//! Every action belongs to a context, the part of the editor where it
//! applies. Contexts that are active at the same time cannot share a key,
//! so a key always means one thing wherever the cursor is. Questions (y/n),
//! the track-type menu after `add_track`, and text prompts keep fixed keys.

use crate::tui::Key;

/// Where an action applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    /// Everywhere in the editor.
    Global,
    /// On the selected track, outside the song view.
    Track,
    /// Moving and acting on the cursor's cell, in every view and list.
    Nav,
    /// On the step under the cursor, in the grid and the piano roll.
    Step,
    Roll,
    Auto,
    Song,
    Clips,
    Params,
}

impl Context {
    pub const ALL: [Context; 9] = [
        Context::Global,
        Context::Track,
        Context::Nav,
        Context::Step,
        Context::Roll,
        Context::Auto,
        Context::Song,
        Context::Clips,
        Context::Params,
    ];

    /// A heading for the help screen and the settings listing.
    pub fn title(self) -> &'static str {
        match self {
            Context::Global => "Anywhere",
            Context::Track => "The selected track",
            Context::Nav => "The cursor (grid, piano roll, automation, song, clips, parameters, lists)",
            Context::Step => "The step under the cursor (grid and piano roll)",
            Context::Roll => "Piano roll",
            Context::Auto => "Automation view",
            Context::Song => "Song view",
            Context::Clips => "Clip view",
            Context::Params => "Parameter panel",
        }
    }
}

/// The sets of contexts that are active together; within one, a key may
/// have only one action.
const TOGETHER: [&[Context]; 5] = [
    &[Context::Global, Context::Track, Context::Nav, Context::Step, Context::Roll],
    &[Context::Global, Context::Track, Context::Nav, Context::Auto],
    &[Context::Global, Context::Track, Context::Nav, Context::Params],
    &[Context::Global, Context::Song, Context::Nav],
    &[Context::Global, Context::Clips, Context::Nav],
];

macro_rules! actions {
    ($($name:ident $id:literal $ctx:ident [$($key:expr),*] $help:literal;)*) => {
        /// Something a key can do.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Action { $($name),* }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$name),*];

            /// The action's name in the settings file.
            pub fn id(self) -> &'static str {
                match self { $(Action::$name => $id),* }
            }

            pub fn context(self) -> Context {
                match self { $(Action::$name => Context::$ctx),* }
            }

            pub fn help(self) -> &'static str {
                match self { $(Action::$name => $help),* }
            }

            /// The keys the action has unless the settings say otherwise.
            pub fn defaults(self) -> &'static [Key] {
                match self { $(Action::$name => const { &[$($key),*] }),* }
            }
        }
    };
}

use Key::{BackTab, Backspace, Ctrl, Delete, Down, End, Enter, F, Home, Left, PageDown, PageUp, Right, Tab, Up};
const fn c(ch: char) -> Key {
    Key::Char(ch)
}

actions! {
    Play "play" Global [c(' ')] "play / stop";
    Focus "focus" Global [Tab, BackTab] "switch between the grid and the parameters";
    Help "help" Global [c('?'), F(1)] "this list";
    Settings "settings" Global [F(2), c('P')] "settings: keys, colours and the mouse, saved to the settings file";
    Quit "quit" Global [c('q'), Ctrl('c'), Ctrl('q')] "quit (asks if there are unsaved changes)";
    Save "save" Global [Ctrl('s'), c('w')] "save";
    SaveAs "save_as" Global [c('W')] "save under a new name";
    Export "export" Global [c('e')] "export WAV, or MIDI to a .mid file (←→ song / pattern / loop region, Tab format, ↑↓ repeats)";
    Undo "undo" Global [c('u'), Ctrl('z')] "undo";
    Redo "redo" Global [c('U'), Ctrl('y')] "redo";
    AddTrack "add_track" Global [c('a')] "add a track (then 0-9 picks its type: 8 a CLAP plugin, 9 the FM synth, 0 an audio track)";
    Plugins "plugins" Global [c('&')] "CLAP plugins: on the inserts page, one for the slot; elsewhere, a new track playing one; and what could not play";
    TempoDown "tempo_down" Global [c('t')] "tempo down";
    TempoUp "tempo_up" Global [c('T')] "tempo up";
    SwingDown "swing_down" Global [c('g')] "swing down";
    SwingUp "swing_up" Global [c('G')] "swing up (50-75 %)";
    PatternShorter "pattern_shorter" Global [c('l')] "pattern length down";
    PatternLonger "pattern_longer" Global [c('L')] "pattern length up";
    StepsFiner "steps_finer" Global [c('b')] "shorter steps for the pattern: 1/8, 1/8T, 1/16, 1/16T, 1/32";
    StepsCoarser "steps_coarser" Global [c('B')] "longer steps for the pattern";
    BeatsDown "beats_down" Global [c('k')] "fewer beats to the pattern's bar (its time signature, which places beat and bar lines)";
    BeatsUp "beats_up" Global [c('K')] "more beats to the bar (up to 16)";
    TapTempo "tap_tempo" Global [c('j')] "tap the tempo: a key press on each beat; the third sets it, and two seconds' rest start over";
    Scale "scale" Global [c('h')] "the project's key and scale (A minor, F# dorian, off): marks the notes outside it, and pitch and chord keys keep to it";
    BeatUnit "beat_unit" Global [c('J')] "the beat's note value: /4, /8, /16, /2";
    NextPattern "next_pattern" Global [c('n')] "next pattern (A-P); while a pattern plays, it plays next";
    PrevPattern "prev_pattern" Global [c('N')] "previous pattern";
    SongView "song_view" Global [c('S')] "song view / back to the grid";
    ClipView "clip_view" Global [c('\'')] "clip view: the audio tracks' clips along the song / back to the grid";
    Copy "copy" Global [c('y')] "copy the pattern";
    Paste "paste" Global [c('Y')] "paste the pattern";
    ClearPattern "clear_pattern" Global [c('X')] "clear the pattern";
    Page "page" Global [c('f')] "parameter panel page: instrument, channel strip, arpeggiator, the track's group, buses and master, insert effects";
    Devices "devices" Global [c('O')] "audio output and input devices (Tab: low-latency output; ←→: output / input)";
    MidiInputs "midi_inputs" Global [c('M')] "MIDI input";
    MidiOutputs "midi_outputs" Global [c('Z')] "MIDI output: where MIDI-out tracks and the clock go (settings: clock, delay)";
    StepEntry "step_entry" Global [c('R')] "step entry: MIDI notes write the step at the cursor (held together: a chord)";
    Record "record" Global [c('I')] "record into the sampler track, or onto the audio track while the song plays; again stops and loads or places the take";
    RecordNotes "record_notes" Global [c('C')] "record notes played on the MIDI keyboard into the track while it plays (settings: overdub or replace, timing, count-in); again stops";
    Metronome "metronome" Global [c('!')] "metronome: a click on each beat while something plays, on or off for this session (settings: what a session starts with)";
    DeleteTrack "delete_track" Track [c('D')] "delete the track";
    RenameTrack "rename_track" Track [c('r')] "rename the track";
    Mute "mute" Track [c('m')] "mute the track";
    Solo "solo" Track [c('s')] "solo the track";
    MidiChannel "midi_channel" Track [c('H')] "the MIDI channel that plays the track whichever is selected (shown after its type)";
    MidiOut "midi_out" Track [c('V')] "send the track's notes to the MIDI output instead of sounding them (→ before the channel they go on)";
    Preview "preview" Track [c('p')] "preview the track's note";
    LoadSample "load_sample" Track [c('o')] "load a WAV file or an SFZ instrument into a sampler track, or a WAV wavetable into a synth track";
    Slice "slice" Track [c('%')] "slice the sampler track's sample into zones, a key each from C2: at its transients or into equal parts";
    Sounds "sounds" Track [c('$')] "sounds: save the track's instrument, strip and inserts to a file, or put one of yours or TINVO's on the track";
    Automate "automate" Track [c('A')] "in the panel: give the parameter a lane; in the grid: show the lanes";
    PianoRoll "piano_roll" Track [c('v')] "piano roll for a melodic track / back to the grid";
    TrackGroup "track_group" Track [c('i')] "send the track to the next group, or from the last back to the master";
    NewGroup "new_group" Track [c('d')] "a new group for the track (at most 8)";
    RenameGroup "rename_group" Track [c('E')] "rename the track's group";
    MuteGroup "mute_group" Track [c('Q')] "mute the track's group, and every track in it";
    DeleteGroup "delete_group" Track [c('F')] "delete the track's group: its tracks go to the master, its lanes go";
    Left "left" Nav [Left] "step left; in the panel: value down; in lists: other page or group";
    Right "right" Nav [Right] "step right; in the panel: value up; in lists: other page or group";
    Up "up" Nav [Up] "track, pitch, lane or song row above; in the panel: previous parameter";
    Down "down" Nav [Down] "track, pitch, lane or song row below; in the panel: next parameter";
    First "first" Nav [Home] "first step, song entry or column";
    Last "last" Nav [End] "last step, song entry or column";
    Enter "enter" Nav [Enter, c('x')] "toggle the step or note, add a point, repeat a song entry, place a clip, choose in a list, open a plugin insert's parameters";
    Clear "clear" Nav [Delete, Backspace] "clear the step or point, remove the song entry or the clip";
    PitchDown "pitch_down" Step [c(',')] "pitch down a semitone; with a scale set, to its next note, each of a chord's";
    PitchUp "pitch_up" Step [c('.')] "pitch up a semitone, or to the scale's next note";
    OctaveDown "octave_down" Step [c('<')] "pitch down an octave";
    OctaveUp "octave_up" Step [c('>')] "pitch up an octave";
    Chord "chord" Step [c('c')] "cycle the chord: maj, min, 7, m7, maj7, sus4 (a colour of its own in the grid); with a scale set, the chords in it, dim, aug and their sevenths too";
    Earlier "earlier" Step [c('(')] "move the step earlier (1/24 step, up to half a step)";
    Later "later" Step [c(')')] "move the step later";
    VelocityDown "velocity_down" Step [c('[')] "velocity down";
    VelocityUp "velocity_up" Step [c(']')] "velocity up";
    Shorter "shorter" Step [c('{')] "length down";
    Longer "longer" Step [c('}')] "length up";
    ChanceDown "chance_down" Step [c('-')] "chance down (below 100 %, a colour of its own in the grid)";
    ChanceUp "chance_up" Step [c('=')] "chance up";
    Ratchet "ratchet" Step [c('/')] "ratchet: 1-8 hits per step";
    RollOctaveUp "roll_octave_up" Roll [PageUp] "cursor pitch up an octave";
    RollOctaveDown "roll_octave_down" Roll [PageDown] "cursor pitch down an octave";
    PointDown "point_down" Auto [c('[')] "point value down";
    PointUp "point_up" Auto [c(']')] "point value up";
    PointCoarseDown "point_coarse_down" Auto [c('{')] "point value down, coarse";
    PointCoarseUp "point_coarse_up" Auto [c('}')] "point value up, coarse";
    Ramp "ramp" Auto [c('/')] "hold each point or ramp between them";
    RemoveLane "remove_lane" Auto [c('-')] "remove the lane";
    LoopStart "loop_start" Song [c('[')] "start the loop region here";
    LoopEnd "loop_end" Song [c(']')] "end the loop region here";
    NoLoop "no_loop" Song [c('-')] "no loop region";
    SongPrev "song_prev" Song [c(',')] "previous pattern of the entry, or of the track in it (its own, the entry's, or a rest)";
    SongNext "song_next" Song [c('.')] "next pattern of the entry, or of the track in it";
    Marker "marker" Song [c('m')] "name a marker on the song entry (an empty name removes it)";
    PrevMarker "prev_marker" Song [PageUp] "to the previous marker";
    NextMarker "next_marker" Song [PageDown] "to the next marker";
    LoopSection "loop_section" Song [c('=')] "loop the section: from the marker before the entry to the next one";
    TempoPointDown "tempo_point_down" Song [c('{')] "tempo point on the entry down (adds one at the tempo there)";
    TempoPointUp "tempo_point_up" Song [c('}')] "tempo point on the entry up";
    TempoPointClear "tempo_point_clear" Song [c('0')] "remove the entry's tempo point";
    TempoRamp "tempo_ramp" Song [c('/')] "hold each tempo point or ramp from one to the next";
    ClipEarlier "clip_earlier" Clips [c(',')] "move the clip a column earlier";
    ClipLater "clip_later" Clips [c('.')] "move the clip a column later";
    ClipStartEarlier "clip_start_earlier" Clips [c('[')] "start the clip a column earlier, from earlier in its file (what it played stays in place)";
    ClipStartLater "clip_start_later" Clips [c(']')] "start the clip a column later, trimming off its start";
    ClipEndEarlier "clip_end_earlier" Clips [c('{')] "end the clip a column's time earlier";
    ClipEndLater "clip_end_later" Clips [c('}')] "end the clip a column's time later, up to its file's end";
    FadeInShorter "fade_in_shorter" Clips [c('(')] "shorter fade-in (none, 5, 10, 20, 50 ms ... 10 s)";
    FadeInLonger "fade_in_longer" Clips [c(')')] "longer fade-in";
    FadeOutShorter "fade_out_shorter" Clips [c('<')] "shorter fade-out";
    FadeOutLonger "fade_out_longer" Clips [c('>')] "longer fade-out";
    ClipGainDown "clip_gain_down" Clips [c('-')] "clip gain down to the next whole dB";
    ClipGainUp "clip_gain_up" Clips [c('=')] "clip gain up to the next whole dB";
    ClipZoom "clip_zoom" Clips [c('/')] "column length: 1/32, 1/16, 1/8, 1/4, 1/2, a whole note";
    ClipSplit "clip_split" Clips [c('|')] "split the clip at the cursor's column, the two parts crossfading over 3 ms";
    TakeNext "take_next" Clips [c(';')] "play the same span from the track's next take instead";
    TakePrev "take_prev" Clips [c(':')] "play the same span from the track's previous take instead";
    ClipStretch "clip_stretch" Clips [c('*')] "make the clip longer or shorter at the same pitch: to so many beats, from its own tempo to the song's, or to a percentage; again stops the work";
    ClipTranspose "clip_transpose" Clips [c('+')] "move the clip's pitch by semitones, its length kept; again stops the work";
    ClipTune "clip_tune" Clips [c('#')] "tune the clip, one voice, to the notes of a scale; again stops the work";
    PrevClip "prev_clip" Clips [PageUp] "to the start of the clip before";
    NextClip "next_clip" Clips [PageDown] "to the start of the next clip";
    CoarseUp "coarse_up" Params [PageUp] "value up, coarse";
    CoarseDown "coarse_down" Params [PageDown] "value down, coarse";
    Default "default" Params [c('0')] "back to the default value";
    PrevEffect "prev_effect" Params [c(',')] "inserts page: the slot's previous built-in effect, or none; plugins come from the plugin list";
    NextEffect "next_effect" Params [c('.')] "inserts page: the slot's next built-in effect, or none";
    EffectEarlier "effect_earlier" Params [c('<')] "inserts page: move the effect a slot earlier in the chain";
    EffectLater "effect_later" Params [c('>')] "inserts page: move the effect a slot later";
    RemoveEffect "remove_effect" Params [c('-')] "inserts page: empty the slot";
    InsertChain "insert_chain" Params [c(';')] "inserts page: the track's chain, its group's or the master's";
    PluginWindow "plugin_window" Params [c('c')] "the plugin's own window, from a plugin track's instrument page, a plugin's page or its slot on the inserts page; again closes it";
    MidiLearn "midi_learn" Params [c('*')] "give the parameter a knob or fader of the MIDI controller: the next one moved; again takes it off";
}

impl Action {
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.id() == id)
    }
}

/// Actions whose default keys came after settings files could give those
/// keys to other actions. A key a file gives another action, where both are
/// active together, is taken from one of these instead of being refused, so
/// a file written for an earlier TINVO still loads.
const LATE: &[Action] = &[
    Action::Marker,
    Action::PrevMarker,
    Action::NextMarker,
    Action::LoopSection,
    Action::SongPrev,
    Action::SongNext,
    Action::Settings,
    Action::StepsFiner,
    Action::StepsCoarser,
    Action::BeatsDown,
    Action::BeatsUp,
    Action::BeatUnit,
    Action::TempoPointDown,
    Action::TempoPointUp,
    Action::TempoPointClear,
    Action::TempoRamp,
    Action::MidiOutputs,
    Action::RecordNotes,
    Action::MidiChannel,
    Action::MidiOut,
    Action::TrackGroup,
    Action::NewGroup,
    Action::RenameGroup,
    Action::MuteGroup,
    Action::DeleteGroup,
    Action::PrevEffect,
    Action::NextEffect,
    Action::EffectEarlier,
    Action::EffectLater,
    Action::RemoveEffect,
    Action::InsertChain,
    Action::Plugins,
    Action::PluginWindow,
    Action::Slice,
    Action::ClipView,
    Action::ClipEarlier,
    Action::ClipLater,
    Action::ClipStartEarlier,
    Action::ClipStartLater,
    Action::ClipEndEarlier,
    Action::ClipEndLater,
    Action::FadeInShorter,
    Action::FadeInLonger,
    Action::FadeOutShorter,
    Action::FadeOutLonger,
    Action::ClipGainDown,
    Action::ClipGainUp,
    Action::ClipZoom,
    Action::PrevClip,
    Action::NextClip,
    Action::ClipSplit,
    Action::TakeNext,
    Action::TakePrev,
    Action::ClipStretch,
    Action::ClipTranspose,
    Action::ClipTune,
    Action::Metronome,
    Action::MidiLearn,
    Action::Sounds,
    Action::TapTempo,
    Action::Scale,
];

/// Whether `a` and `b` are active at the same time somewhere, so cannot
/// share a key.
fn together(a: Action, b: Action) -> bool {
    a == b || TOGETHER.iter().any(|set| set.contains(&a.context()) && set.contains(&b.context()))
}

/// The keys of every action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    keys: Vec<Vec<Key>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap { keys: Action::ALL.iter().map(|a| a.defaults().to_vec()).collect() }
    }
}

/// The most keys one action has.
pub const MAX_KEYS: usize = 8;

impl Keymap {
    fn index(a: Action) -> usize {
        a as usize
    }

    pub fn keys(&self, a: Action) -> &[Key] {
        &self.keys[Self::index(a)]
    }

    /// Gives `a` exactly `keys`; none leaves it without a key.
    pub fn bind(&mut self, a: Action, keys: Vec<Key>) {
        self.keys[Self::index(a)] = keys;
    }

    /// The action `key` starts among those of `contexts`.
    pub fn action(&self, contexts: &[Context], key: Key) -> Option<Action> {
        Action::ALL.iter().copied().find(|&a| contexts.contains(&a.context()) && self.keys(a).contains(&key))
    }

    /// Whether `key` starts `a`.
    pub fn is(&self, a: Action, key: Key) -> bool {
        self.keys(a).contains(&key)
    }

    /// The first key of `a`, for hints, or "(unbound)".
    pub fn label(&self, a: Action) -> String {
        self.keys(a).first().map_or("(unbound)".to_string(), |&k| key_label(k))
    }

    /// The first key of each action, run together when every one is an
    /// arrow (`←→`), otherwise separated by spaces (`[ ]`).
    pub fn labels(&self, actions: &[Action]) -> String {
        let names: Vec<String> = actions.iter().map(|&a| self.label(a)).collect();
        let arrows = names.iter().all(|n| matches!(n.as_str(), "←" | "→" | "↑" | "↓"));
        names.join(if arrows { "" } else { " " })
    }

    /// Every key of `a`, for the help screen.
    pub fn all_labels(&self, a: Action) -> String {
        let keys = self.keys(a);
        if keys.is_empty() {
            return "(unbound)".to_string();
        }
        keys.iter().map(|&k| key_label(k)).collect::<Vec<_>>().join(" ")
    }

    /// Takes from each action of [`LATE`] that `bound` (the actions a
    /// settings file gives keys) leaves at its defaults the keys an action
    /// in `bound` has where the two are active together. One given keys of
    /// its own keeps them, to clash as any other would.
    pub fn yield_late_defaults(&mut self, bound: &[Action]) {
        for &a in LATE {
            if bound.contains(&a) || !self.at_default(a) {
                continue;
            }
            let taken = |k: &Key| bound.iter().any(|&b| together(a, b) && self.keys(b).contains(k));
            let kept: Vec<Key> = self.keys(a).iter().copied().filter(|k| !taken(k)).collect();
            self.bind(a, kept);
        }
    }

    /// Whether `a` has the keys it has by default: its defaults, or for one
    /// of [`LATE`] those of them no action active with it has.
    pub fn at_default(&self, a: Action) -> bool {
        if self.keys(a) == a.defaults() {
            return true;
        }
        let held = |k: &Key| Action::ALL.iter().any(|&b| b != a && together(a, b) && self.keys(b).contains(k));
        LATE.contains(&a) && {
            let free: Vec<Key> = a.defaults().iter().copied().filter(|k| !held(k)).collect();
            self.keys(a) == free.as_slice()
        }
    }

    /// Fails if a key is given twice where the actions it would start are
    /// active together.
    pub fn check(&self) -> Result<(), String> {
        // First, as the checks below take time with the square of the keys.
        if let Some(a) = Action::ALL.iter().find(|&&a| self.keys(a).len() > MAX_KEYS) {
            return Err(format!("{} has more than {MAX_KEYS} keys", a.id()));
        }
        let mut clashes = Vec::new();
        for (i, &a) in Action::ALL.iter().enumerate() {
            for &b in &Action::ALL[i + 1..] {
                if !together(a, b) {
                    continue;
                }
                for &k in self.keys(a) {
                    if self.keys(b).contains(&k) {
                        clashes.push(format!("{} is bound to both {} and {}", key_name(k), a.id(), b.id()));
                    }
                }
            }
            let keys = self.keys(a);
            for (j, k) in keys.iter().enumerate() {
                if keys[..j].contains(k) {
                    clashes.push(format!("{} is given twice to {}", key_name(*k), a.id()));
                }
            }
        }
        if clashes.is_empty() { Ok(()) } else { Err(clashes.join("; ")) }
    }
}

/// How a key is shown on screen.
pub fn key_label(k: Key) -> String {
    match k {
        Key::Char(' ') => "Space".into(),
        Key::Char(ch) => ch.to_string(),
        Key::Ctrl(ch) => format!("Ctrl+{}", ch.to_ascii_uppercase()),
        Key::Up => "↑".into(),
        Key::Down => "↓".into(),
        Key::Left => "←".into(),
        Key::Right => "→".into(),
        Key::Enter => "Enter".into(),
        Key::Esc => "Esc".into(),
        Key::Backspace => "Backspace".into(),
        Key::Tab => "Tab".into(),
        Key::BackTab => "Shift+Tab".into(),
        Key::Delete => "Del".into(),
        Key::Home => "Home".into(),
        Key::End => "End".into(),
        Key::PageUp => "PgUp".into(),
        Key::PageDown => "PgDn".into(),
        Key::F(n) => format!("F{n}"),
    }
}

const NAMED: [(&str, Key); 15] = [
    ("space", Key::Char(' ')),
    ("up", Key::Up),
    ("down", Key::Down),
    ("left", Key::Left),
    ("right", Key::Right),
    ("enter", Key::Enter),
    ("esc", Key::Esc),
    ("backspace", Key::Backspace),
    ("tab", Key::Tab),
    ("shift+tab", Key::BackTab),
    ("delete", Key::Delete),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
];

/// How a key is written in the settings file; [`parse_key`] reads it back.
pub fn key_name(k: Key) -> String {
    match k {
        Key::Char(ch) if ch != ' ' => ch.to_string(),
        Key::Ctrl(ch) => format!("ctrl+{ch}"),
        Key::F(n) => format!("f{n}"),
        _ => NAMED.iter().find(|(_, key)| *key == k).map_or("?".into(), |(n, _)| n.to_string()),
    }
}

/// Reads a key as the settings file writes it: one character for itself,
/// or a name such as `space`, `pageup`, `ctrl+z` or `f5`, in any case.
pub fn parse_key(s: &str) -> Result<Key, String> {
    let mut chars = s.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return if ch.is_control() || ch.is_whitespace() {
            Err(format!("'{}' cannot be bound; write the key's name", ch.escape_default()))
        } else {
            Ok(Key::Char(ch))
        };
    }
    let lower = s.to_ascii_lowercase();
    if let Some(&(_, k)) = NAMED.iter().find(|(n, _)| *n == lower) {
        return Ok(k);
    }
    if let Some(rest) = lower.strip_prefix("ctrl+") {
        return match rest.as_bytes() {
            // These arrive as Backspace, Tab and Enter.
            [b'h' | b'i' | b'j' | b'm'] => Err(format!("{s} cannot be told apart from another key")),
            [l @ b'a'..=b'z'] => Ok(Key::Ctrl(char::from(*l))),
            _ => Err(format!("unknown key '{s}' (ctrl+ takes a letter)")),
        };
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=12).contains(&n) {
            return Ok(Key::F(n));
        }
    }
    Err(format!("unknown key '{s}'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_have_no_clashes_and_unique_names() {
        Keymap::default().check().unwrap();
        for (i, a) in Action::ALL.iter().enumerate() {
            assert_eq!(Action::from_id(a.id()), Some(*a));
            assert!(Action::ALL[..i].iter().all(|b| b.id() != a.id()), "{} twice", a.id());
            assert!(!a.help().is_empty() && !a.defaults().is_empty(), "{}", a.id());
            assert_eq!(Keymap::index(*a), i);
        }
    }

    #[test]
    fn a_key_finds_the_action_of_its_context() {
        let k = Keymap::default();
        let step = [Context::Global, Context::Track, Context::Nav, Context::Step];
        assert_eq!(k.action(&step, Key::Char('[')), Some(Action::VelocityDown));
        assert_eq!(k.action(&[Context::Song, Context::Nav], Key::Char('[')), Some(Action::LoopStart));
        assert_eq!(k.action(&[Context::Auto], Key::Char('[')), Some(Action::PointDown));
        assert_eq!(k.action(&[Context::Global], Key::Ctrl('z')), Some(Action::Undo));
        assert_eq!(k.action(&[Context::Global], Key::Char('[')), None);
    }

    #[test]
    fn rebinding_replaces_the_keys_and_clashes_are_refused() {
        let mut k = Keymap::default();
        k.bind(Action::Left, vec![Key::Char('z'), Key::Left]);
        k.check().unwrap();
        assert_eq!(k.action(&[Context::Nav], Key::Char('z')), Some(Action::Left));
        // l is the pattern length, which is active wherever the cursor is.
        k.bind(Action::Right, vec![Key::Char('l')]);
        let err = k.check().unwrap_err();
        assert!(err.contains("l is bound to both pattern_shorter and right"), "{err}");
        k.bind(Action::PatternShorter, vec![Key::Char('z')]);
        assert!(k.check().unwrap_err().contains("z is bound to both pattern_shorter and left"));
        k.bind(Action::PatternShorter, vec![]);
        k.check().unwrap();
        assert_eq!(k.label(Action::PatternShorter), "(unbound)");
        // The song view and the grid are never active together.
        k.bind(Action::LoopStart, vec![Key::Char('(')]);
        k.check().unwrap();
        k.bind(Action::Undo, vec![Key::Char('u'), Key::Char('u')]);
        assert!(k.check().unwrap_err().contains("u is given twice to undo"));
    }

    #[test]
    fn a_key_bound_in_settings_wins_over_a_later_default() {
        let mut k = Keymap::default();
        k.bind(Action::Default, vec![c('c')]);
        assert!(k.check().is_err(), "a clash before yielding");
        k.yield_late_defaults(&[Action::Default]);
        k.check().unwrap();
        assert!(k.keys(Action::PluginWindow).is_empty());
        // Only where both are active, and only for a late action left at its
        // defaults.
        let mut k = Keymap::default();
        k.bind(Action::Chord, vec![c('c'), c('q')]);
        k.bind(Action::Quit, vec![c('Q')]);
        k.yield_late_defaults(&[Action::Chord, Action::Quit]);
        assert_eq!(k.keys(Action::PluginWindow), [c('c')], "the step's chord is never active with the panel");
        let mut k = Keymap::default();
        k.bind(Action::Default, vec![c('c')]);
        k.yield_late_defaults(&[Action::Default, Action::PluginWindow]);
        assert!(k.check().is_err(), "both given by the file");
        // Keys to move with as in vi leave the scale and the taps none.
        let mut k = Keymap::default();
        k.bind(Action::Left, vec![c('h'), Key::Left]);
        k.bind(Action::Down, vec![c('j'), Key::Down]);
        k.yield_late_defaults(&[Action::Left, Action::Down]);
        k.check().unwrap();
        assert!(k.keys(Action::Scale).is_empty() && k.keys(Action::TapTempo).is_empty());
        // As do keys whose default came right after settings files did.
        for (key, late) in
            [('d', Action::NewGroup), ('V', Action::MidiOut), ('J', Action::BeatUnit), ('C', Action::RecordNotes)]
        {
            let mut k = Keymap::default();
            k.bind(Action::SaveAs, vec![c(key)]);
            k.yield_late_defaults(&[Action::SaveAs]);
            k.check().unwrap();
            assert!(!k.keys(late).contains(&c(key)), "{key}");
        }
    }

    #[test]
    fn keys_are_named_and_read_back() {
        for a in Action::ALL {
            for &key in a.defaults() {
                assert_eq!(parse_key(&key_name(key)), Ok(key), "{key:?}");
            }
        }
        for n in 1..=12 {
            assert_eq!(parse_key(&key_name(Key::F(n))), Ok(Key::F(n)));
        }
        assert_eq!(parse_key("Ctrl+K"), Ok(Key::Ctrl('k')));
        assert_eq!(parse_key("PageUp"), Ok(Key::PageUp));
        assert_eq!(parse_key("ö"), Ok(Key::Char('ö')));
        assert_eq!(parse_key("U"), Ok(Key::Char('U')));
        assert_eq!(parse_key("esc"), Ok(Key::Esc));
        for bad in ["ctrl+m", "ctrl+i", "ctrl+1", "f13", "f0", "pgup", "\t", "spacebar"] {
            assert!(parse_key(bad).is_err(), "{bad}");
        }
        assert_eq!(key_label(Key::Ctrl('z')), "Ctrl+Z");
        let k = Keymap::default();
        assert_eq!(k.labels(&[Action::Left, Action::Right]), "←→");
        assert_eq!(k.labels(&[Action::VelocityDown, Action::VelocityUp]), "[ ]");
        assert_eq!(k.all_labels(Action::Undo), "u Ctrl+Z");
    }
}
