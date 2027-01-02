//! The settings file: key bindings, colours and options.
//!
//! ```text
//! # Lines starting with # are comments; a # later in a line is not.
//! [keys]
//! undo = u ctrl+z
//! left = h left
//! pattern_shorter =
//!
//! [theme]
//! base = light
//! cursor = black on bright-cyan bold
//!
//! [options]
//! mouse = off
//! record_mode = replace
//! ```
//!
//! An action listed here keeps only the keys listed (`pattern_shorter`
//! above has none); the others keep their defaults. `base` picks the
//! built-in theme the colours start from. `mouse = off` leaves the mouse
//! to the terminal; the other options ([`OPTIONS`]) set how notes are
//! recorded. `tinvo settings` prints every action and role with
//! what it has, and the editor's settings page changes them in place
//! ([`update_text`]), keeping the file's comments and order.

use crate::engine::Metronome;
use crate::keymap::{self, Action, Context, Keymap};
use crate::theme::{self, Role, Theme};
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "tinvo.conf";
/// The largest settings file read.
pub const MAX_FILE_BYTES: u64 = 1 << 20;

/// Everything the settings file sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub keys: Keymap,
    /// The built-in theme the colours start from.
    pub base: &'static str,
    pub theme: Theme,
    /// Whether the editor takes mouse input. Off, the terminal keeps the
    /// mouse for selecting text.
    pub mouse: bool,
    pub recording: Recording,
    /// When a session starts with the metronome clicking.
    pub metronome: Metronome,
    pub midi_out: MidiOut,
    /// The servers a project's or an instrument's files may be on without
    /// asking ([`crate::servers`]).
    pub trusted_servers: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            keys: Keymap::default(),
            base: theme::BUILT_IN[0],
            theme: Theme::default(),
            mouse: true,
            recording: Recording::default(),
            metronome: Metronome::default(),
            midi_out: MidiOut::default(),
            trusted_servers: Vec::new(),
        }
    }
}

/// How notes played while the pattern plays are recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recording {
    /// Each pass replaces the steps the playhead passes instead of adding
    /// to them.
    pub replace: bool,
    /// Notes land on their step instead of keeping their timing.
    pub quantize: bool,
    /// Bars counted in with a click when recording starts from a stop.
    pub count_in: u8,
    /// The round trip from the output to the input, in microseconds, as
    /// `tinvo loopback` measures it; 0 when not measured. A take recorded
    /// onto an audio track is moved earlier by it.
    pub round_trip_us: u32,
}

/// The option holding [`Recording::round_trip_us`], in milliseconds: a
/// number, so not one of [`OPTIONS`].
pub const ROUND_TRIP: &str = "round_trip";
/// What it says, in the settings file.
const ROUND_TRIP_HELP: &str = "milliseconds from TINVO handing a frame to the output to the input handing it back, as tinvo loopback measures it (tinvo loopback --save sets it); a take recorded onto an audio track is moved that much earlier (0: not measured)";
/// The longest round trip it holds, in milliseconds.
pub const MAX_ROUND_TRIP_MS: u32 = 1000;

/// The option holding [`Settings::trusted_servers`]: names, so not one of
/// [`OPTIONS`].
pub const TRUSTED_SERVERS: &str = "trusted_servers";
/// What it says, in the settings file.
const TRUSTED_SERVERS_HELP: &str = r"Windows: servers whose files a project or an SFZ instrument may name without TINVO asking, such as nas for \\nas\music\kick.wav, with a space between two; opening a file there signs you in to that server";
/// The most servers it names.
pub const MAX_TRUSTED_SERVERS: usize = 64;

/// The servers named in the settings file.
fn parse_servers(value: &str) -> Result<Vec<String>, String> {
    let names: Vec<&str> = value.split_whitespace().take(MAX_TRUSTED_SERVERS + 1).collect();
    if names.len() > MAX_TRUSTED_SERVERS {
        return Err(format!("{TRUSTED_SERVERS} has more than {MAX_TRUSTED_SERVERS} servers"));
    }
    match names.iter().find(|n| !crate::servers::is_name(n)) {
        Some(bad) => Err(format!("{TRUSTED_SERVERS} takes servers' names alone, such as nas, not '{bad}'")),
        None => Ok(names.into_iter().map(str::to_string).collect()),
    }
}

/// `us` microseconds as milliseconds, with no trailing zeros.
pub fn round_trip_text(us: u32) -> String {
    let s = format!("{}.{:03}", us / 1000, us % 1000);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Milliseconds as written in the settings file, in microseconds.
pub fn parse_round_trip(value: &str) -> Result<u32, String> {
    let ms: f64 = value
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| format!("{ROUND_TRIP} is a number of milliseconds, not '{value}'"))?;
    if !(0.0..=f64::from(MAX_ROUND_TRIP_MS)).contains(&ms) {
        return Err(format!("{ROUND_TRIP} is 0 to {MAX_ROUND_TRIP_MS} milliseconds, not '{value}'"));
    }
    Ok((ms * 1000.0).round() as u32)
}

/// What goes to the MIDI output besides the MIDI-out tracks' notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiOut {
    /// MIDI clock and start, stop and continue while playing.
    pub clock: bool,
    /// An index into [`MIDI_DELAYS`].
    pub delay: u8,
}

/// How much later than its frames are heard the MIDI output is sent, in ms.
pub const MIDI_DELAYS: [u16; 6] = [0, 5, 10, 20, 30, 50];

impl MidiOut {
    pub fn delay_ms(self) -> u16 {
        MIDI_DELAYS[usize::from(self.delay).min(MIDI_DELAYS.len() - 1)]
    }
}

/// What the values of the `metronome` option stand for.
const METRONOME: [Metronome; 3] = [Metronome::Off, Metronome::Recording, Metronome::On];

/// The settings under `[options]`: a name, its values (the first is the
/// default) and what it does.
pub const OPTIONS: [(&str, &[&str], &str); 7] = [
    (
        "mouse",
        &["on", "off"],
        "on: clicks, drags and the wheel work in the editor (Shift+drag still selects text in most terminals); off: the terminal keeps the mouse",
    ),
    (
        "record_mode",
        &["overdub", "replace"],
        "recording notes: overdub adds them to the steps; replace clears each step the playhead passes, keeping what that pass played",
    ),
    (
        "record_timing",
        &["keep", "quantize"],
        "keep: recorded notes keep their timing as micro-timing; quantize: they land on the step",
    ),
    (
        "count_in",
        &["off", "1", "2"],
        "bars counted in with a click when recording notes starts from a stop, and before a take onto an audio track",
    ),
    (
        "metronome",
        &["off", "record", "on"],
        "a click on each beat, higher on a bar's first: record: while notes or a take onto an audio track are recorded; on: whenever something plays (never in an export)",
    ),
    (
        "midi_clock",
        &["off", "on"],
        "on: the MIDI output also gets clock, start, stop and continue (with the song position) while playing",
    ),
    (
        "midi_delay",
        &["0", "5", "10", "20", "30", "50"],
        "milliseconds the MIDI output is sent later, to line up an external instrument with what TINVO plays",
    ),
];

impl Settings {
    /// The value option `i` of [`OPTIONS`] has, as an index into its values.
    pub fn option(&self, i: usize) -> usize {
        match i {
            0 => usize::from(!self.mouse),
            1 => usize::from(self.recording.replace),
            2 => usize::from(self.recording.quantize),
            3 => usize::from(self.recording.count_in),
            4 => METRONOME.iter().position(|&m| m == self.metronome).unwrap_or(0),
            5 => usize::from(self.midi_out.clock),
            _ => usize::from(self.midi_out.delay),
        }
    }

    pub fn set_option(&mut self, i: usize, value: usize) {
        match i {
            0 => self.mouse = value == 0,
            1 => self.recording.replace = value == 1,
            2 => self.recording.quantize = value == 1,
            3 => self.recording.count_in = value.min(OPTIONS[3].1.len() - 1) as u8,
            4 => self.metronome = METRONOME[value.min(METRONOME.len() - 1)],
            5 => self.midi_out.clock = value == 1,
            _ => self.midi_out.delay = value.min(MIDI_DELAYS.len() - 1) as u8,
        }
    }
}

/// "a or b", "a, b or c" (with `word` "or").
fn listing(values: &[&str], word: &str) -> String {
    match values {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} {word} {last}", rest.join(", ")),
    }
}

/// Where the settings file is looked for: `%APPDATA%\tinvo` on Windows,
/// `~/Library/Application Support/tinvo` on macOS, and
/// `$XDG_CONFIG_HOME/tinvo` (by default `~/.config/tinvo`) elsewhere.
pub fn default_path() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")?
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library").join("Application Support")
    } else {
        // The XDG base directory specification ignores relative paths.
        var("XDG_CONFIG_HOME").filter(|p| p.is_absolute()).or_else(|| Some(var("HOME")?.join(".config")))?
    };
    Some(base.join("tinvo").join(FILE_NAME))
}

/// Reads the settings at `path`; a file that does not exist gives the
/// defaults, and `false` for whether one was read.
pub fn load(path: &Path) -> Result<(Settings, bool), String> {
    match crate::fsutil::read_text(path, MAX_FILE_BYTES) {
        Ok(text) => parse(&text).map(|s| (s, true)).map_err(|e| format!("{}: {e}", crate::fsutil::shown(path))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Settings::default(), false)),
        Err(e) => Err(format!("{}: {e}", crate::fsutil::shown(path))),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Keys,
    Theme,
    Options,
}

/// Reads a settings file's text; a mistake is reported with its line.
pub fn parse(text: &str) -> Result<Settings, String> {
    // Notepad and Windows PowerShell 5.1 may start UTF-8 with a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut section = Section::None;
    let mut keys = Keymap::default();
    let mut bound: Vec<Action> = Vec::new();
    let mut base: Option<&'static str> = None;
    let mut settings = Settings::default();
    let mut options_set = [false; OPTIONS.len()];
    let (mut round_trip_set, mut servers_set) = (false, false);
    let mut styles: Vec<(Role, crate::tui::Style)> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let at = |e: String| format!("line {}: {e}", n + 1);
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = match name.trim() {
                "keys" => Section::Keys,
                "theme" => Section::Theme,
                "options" => Section::Options,
                other => {
                    return Err(at(format!("unknown section [{other}] (there are [keys], [theme] and [options])")));
                }
            };
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            return Err(at("expected 'name = value'".into()));
        };
        let (name, value) = (name.trim(), value.trim());
        match section {
            Section::None => return Err(at("a setting must come after [keys], [theme] or [options]".into())),
            Section::Options if name == ROUND_TRIP => {
                if std::mem::replace(&mut round_trip_set, true) {
                    return Err(at(format!("{name} is set twice")));
                }
                settings.recording.round_trip_us = parse_round_trip(value).map_err(at)?;
            }
            Section::Options if name == TRUSTED_SERVERS => {
                if std::mem::replace(&mut servers_set, true) {
                    return Err(at(format!("{name} is set twice")));
                }
                settings.trusted_servers = parse_servers(value).map_err(at)?;
            }
            Section::Options => {
                let mut names: Vec<&str> = OPTIONS.iter().map(|o| o.0).collect();
                names.extend([ROUND_TRIP, TRUSTED_SERVERS]);
                let Some(i) = OPTIONS.iter().position(|o| o.0 == name) else {
                    return Err(at(format!("unknown option '{name}' (there are {})", listing(&names, "and"))));
                };
                if std::mem::replace(&mut options_set[i], true) {
                    return Err(at(format!("{name} is set twice")));
                }
                let values = OPTIONS[i].1;
                let v = values
                    .iter()
                    .position(|&v| v == value)
                    .ok_or_else(|| at(format!("{name} is {}, not '{value}'", listing(values, "or"))))?;
                settings.set_option(i, v);
            }
            Section::Keys => {
                let a = Action::from_id(name).ok_or_else(|| at(format!("unknown action '{name}'")))?;
                if bound.contains(&a) {
                    return Err(at(format!("{name} is set twice")));
                }
                bound.push(a);
                let list = value.split_whitespace().take(keymap::MAX_KEYS + 1);
                let list = list.map(keymap::parse_key).collect::<Result<Vec<_>, _>>().map_err(at)?;
                if list.len() > keymap::MAX_KEYS {
                    return Err(at(format!("{name} has more than {} keys", keymap::MAX_KEYS)));
                }
                keys.bind(a, list);
            }
            Section::Theme if name == "base" => {
                if base.is_some() {
                    return Err(at("base is set twice".into()));
                }
                let found = theme::BUILT_IN.iter().find(|&&b| b == value);
                base = Some(found.ok_or_else(|| {
                    at(format!("unknown theme '{value}' (built in: {})", theme::BUILT_IN.join(", ")))
                })?);
            }
            Section::Theme => {
                let r = Role::from_id(name).ok_or_else(|| at(format!("unknown colour role '{name}'")))?;
                if styles.iter().any(|(o, _)| *o == r) {
                    return Err(at(format!("{name} is set twice")));
                }
                styles.push((r, theme::parse_style(value).map_err(at)?));
            }
        }
    }
    keys.yield_late_defaults(&bound);
    keys.check()?;
    let mut base = base.unwrap_or(theme::BUILT_IN[0]);
    // A full file from before the canvas has the colours that `terminal` has
    // now: as that theme they look as they did, and another theme replaces
    // them.
    if base == "default" && from_before_the_canvas(&styles) {
        base = "terminal";
    }
    let mut theme = Theme::built_in(base).unwrap_or_default();
    for (r, s) in styles {
        theme.set(r, s);
    }
    Ok(Settings { keys, base, theme, ..settings })
}

/// Whether `styles` are the colours `tinvo settings` printed before there
/// was a canvas: that role is not named, and most of all roles (older
/// releases had fewer) have the default theme's colours of then.
fn from_before_the_canvas(styles: &[(Role, crate::tui::Style)]) -> bool {
    let old = Theme::built_in("terminal").unwrap_or_default();
    styles.iter().all(|&(r, _)| r != Role::Canvas)
        && styles.iter().filter(|&&(r, s)| old.get(r) == s).count() > Role::ALL.len() / 2
}

impl Settings {
    /// The whole settings file for these settings, with every action and
    /// role and what each does; [`parse`] reads it back to the same.
    pub fn to_text(&self) -> String {
        let mut out = String::from(
            "# TINVO settings. Lines starting with # are comments; a # later in a line is not.\n\
             # Keys: one character for itself, or space, tab, shift+tab, enter, esc,\n\
             # backspace, delete, up, down, left, right, home, end, pageup, pagedown,\n\
             # f1-f12, ctrl+a-z (not ctrl+h, i, j or m). An action given no key has none.\n\
             # Keys may not repeat where the actions are active together.\n\
             # A setting left out keeps its default, so a settings file needs only the\n\
             # lines that differ; it also keeps defaults that a later TINVO changes.\n\n[keys]\n",
        );
        for ctx in Context::ALL {
            out += &format!("\n# {}\n", ctx.title());
            for a in Action::ALL.iter().filter(|a| a.context() == ctx) {
                let keys: Vec<String> = self.keys.keys(*a).iter().map(|&k| keymap::key_name(k)).collect();
                out += &format!("# {}\n{} = {}\n", a.help(), a.id(), keys.join(" "));
            }
        }
        out += &format!(
            "\n# Colours: a name (default, black, red, green, yellow, blue, magenta, cyan,\n\
             # white, gray, or bright- and one of the colours from red to white),\n\
             # an xterm palette index 0-255, or #rrggbb (needs a terminal with 24-bit colour).\n\
             # A style is [colour] [on colour] [bold]. base is a built-in theme: {}.\n\n[theme]\nbase = {}\n",
            theme::BUILT_IN.join(", "),
            self.base
        );
        for r in Role::ALL {
            out += &format!("# {}\n{} = {}\n", r.help(), r.id(), theme::style_name(self.theme.get(*r)));
        }
        out += "\n[options]\n";
        for (i, (name, values, help)) in OPTIONS.iter().enumerate() {
            out += &format!("# {help} ({}).\n{name} = {}\n", listing(values, "or"), values[self.option(i)]);
        }
        out += &format!("# {ROUND_TRIP_HELP}.\n{ROUND_TRIP} = {}\n", round_trip_text(self.recording.round_trip_us));
        out += &format!("# {TRUSTED_SERVERS_HELP}.\n{}\n", servers_line(&self.trusted_servers));
        out
    }
}

impl Settings {
    /// The colour roles set apart from the base theme.
    fn own_colours(&self) -> Vec<Role> {
        let base = Theme::built_in(self.base).unwrap_or_default();
        Role::ALL.iter().copied().filter(|&r| self.theme.get(r) != base.get(r)).collect()
    }

    /// Starts the colours from the built-in theme `base`, keeping the roles
    /// set apart from the old one.
    pub fn set_base(&mut self, base: &'static str) {
        let own: Vec<(Role, crate::tui::Style)> =
            self.own_colours().into_iter().map(|r| (r, self.theme.get(r))).collect();
        self.base = base;
        self.theme = Theme::built_in(base).unwrap_or_default();
        for (r, st) in own {
            self.theme.set(r, st);
        }
    }
}

/// `theirs` (the settings file as it is now) with the changes from `base`
/// (as it was loaded) to `ours` (what this session made of it): a setting
/// this session did not change keeps what another session may have written
/// meanwhile. A colour counts as changed only if it differs from what a
/// change of base theme alone gives.
pub fn merge(base: &Settings, ours: &Settings, theirs: &Settings) -> Settings {
    let mut out = theirs.clone();
    let mut rebased = base.clone();
    if ours.base != base.base {
        out.set_base(ours.base);
        rebased.set_base(ours.base);
    }
    let mut changed = Vec::new();
    for &a in Action::ALL.iter() {
        if ours.keys.keys(a) != base.keys.keys(a) {
            out.keys.bind(a, ours.keys.keys(a).to_vec());
            changed.push(a);
        }
    }
    // A later action's default gives way to a key this session gave, as
    // when the file is read.
    out.keys.yield_late_defaults(&changed);
    for &r in Role::ALL.iter() {
        if ours.theme.get(r) != rebased.theme.get(r) {
            out.theme.set(r, ours.theme.get(r));
        }
    }
    for i in 0..OPTIONS.len() {
        if ours.option(i) != base.option(i) {
            out.set_option(i, ours.option(i));
        }
    }
    out
}

/// The line that names the trusted servers.
fn servers_line(names: &[String]) -> String {
    format!("{TRUSTED_SERVERS} = {}", names.join(" ")).trim_end().to_string()
}

/// What a setting's line says, as the file writes it.
fn keys_value(keys: &Keymap, a: Action) -> String {
    keys.keys(a).iter().map(|&k| keymap::key_name(k)).collect::<Vec<_>>().join(" ")
}

/// The settings file `old` (its text; empty for none) changed to give
/// `new`: the line of each setting that changes is rewritten in place, a
/// setting with no line that now differs from its default gets one at the
/// end of its section (and the section is added if missing), and every
/// other line, comments included, stays as it was. Fails if `old` does not
/// read (it changed since it was loaded) or, as a safeguard, if the result
/// would not read back as `new`.
pub fn update_text(old: &str, new: &Settings) -> Result<String, String> {
    let was = parse(old).map_err(|e| format!("the settings file has a mistake ({e}); it was not changed"))?;
    let (bom, old) = match old.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", old),
    };
    let base_theme = Theme::built_in(new.base).unwrap_or_default();
    // Each line keeps its own line end; a line added takes Windows ones
    // in a file that has them.
    let eol = if old.contains("\r\n") { "\r\n" } else { "\n" };
    let (mut lines, mut ends_of): (Vec<String>, Vec<&str>) = old
        .split_inclusive('\n')
        .map(|l| {
            let body = l.strip_suffix('\n').map_or(l, |b| b.strip_suffix('\r').unwrap_or(b));
            (body.to_string(), &l[body.len()..])
        })
        .unzip();
    // Which settings have a line, and where each section's lines end.
    let mut has_key = vec![false; Action::ALL.len()];
    let mut has_role = vec![false; Role::ALL.len()];
    let mut has_base = false;
    let mut has_option = [false; OPTIONS.len()];
    let (mut has_round_trip, mut has_servers) = (false, false);
    let mut ends: [Option<usize>; 3] = [None; 3];
    let mut section = Section::None;
    for (i, line) in lines.iter_mut().enumerate() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(name) = t.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = match name.trim() {
                "keys" => Section::Keys,
                "theme" => Section::Theme,
                _ => Section::Options,
            };
        } else if let Some((name, written)) = t.split_once('=') {
            let (name, written) = (name.trim().to_string(), written.trim().to_string());
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            // A line is written again only when its setting changed: one
            // written another way (`left=h left`) stays as it is.
            let value = match section {
                Section::Keys => Action::from_id(&name).and_then(|a| {
                    has_key[a as usize] = true;
                    (was.keys.keys(a) != new.keys.keys(a)).then(|| keys_value(&new.keys, a))
                }),
                Section::Theme if name == "base" => {
                    has_base = true;
                    // By the line, as a file from before the canvas is read
                    // as another theme than it names.
                    (written != new.base).then(|| new.base.to_string())
                }
                Section::Theme => Role::from_id(&name).and_then(|r| {
                    has_role[r as usize] = true;
                    (was.theme.get(r) != new.theme.get(r)).then(|| theme::style_name(new.theme.get(r)))
                }),
                Section::Options if name == ROUND_TRIP => {
                    has_round_trip = true;
                    let (a, b) = (was.recording.round_trip_us, new.recording.round_trip_us);
                    (a != b).then(|| round_trip_text(b))
                }
                Section::Options if name == TRUSTED_SERVERS => {
                    has_servers = true;
                    (was.trusted_servers != new.trusted_servers).then(|| new.trusted_servers.join(" "))
                }
                Section::Options => OPTIONS.iter().position(|o| o.0 == name).and_then(|i| {
                    has_option[i] = true;
                    (was.option(i) != new.option(i)).then(|| OPTIONS[i].1[new.option(i)].to_string())
                }),
                Section::None => None,
            };
            if let Some(v) = value {
                *line = if v.is_empty() { format!("{indent}{name} =") } else { format!("{indent}{name} = {v}") };
            }
        }
        let slot = match section {
            Section::Keys => 0,
            Section::Theme => 1,
            Section::Options => 2,
            Section::None => continue,
        };
        ends[slot] = Some(i + 1);
    }
    // Lines for settings without one that now differ from their default.
    let mut add: [Vec<String>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for &a in Action::ALL {
        if !has_key[a as usize] && !new.keys.at_default(a) {
            let v = keys_value(&new.keys, a);
            add[0].push(if v.is_empty() { format!("{} =", a.id()) } else { format!("{} = {v}", a.id()) });
        }
    }
    if !has_base && new.base != theme::BUILT_IN[0] {
        add[1].push(format!("base = {}", new.base));
    }
    for &r in Role::ALL {
        if !has_role[r as usize] && new.theme.get(r) != base_theme.get(r) {
            add[1].push(format!("{} = {}", r.id(), theme::style_name(new.theme.get(r))));
        }
    }
    for (i, (name, values, _)) in OPTIONS.iter().enumerate() {
        if !has_option[i] && new.option(i) != 0 {
            add[2].push(format!("{name} = {}", values[new.option(i)]));
        }
    }
    if !has_round_trip && new.recording.round_trip_us != 0 {
        add[2].push(format!("{ROUND_TRIP} = {}", round_trip_text(new.recording.round_trip_us)));
    }
    if !has_servers && !new.trusted_servers.is_empty() {
        add[2].push(servers_line(&new.trusted_servers));
    }
    // From the last section in the file back, so earlier positions hold.
    let mut order: Vec<usize> = (0..3).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(ends[i]));
    for i in order {
        let new_lines = std::mem::take(&mut add[i]);
        if new_lines.is_empty() {
            continue;
        }
        let at = match ends[i] {
            Some(at) => at,
            None => {
                let mut head = Vec::new();
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    head.push(String::new());
                }
                head.push(["[keys]", "[theme]", "[options]"][i].to_string());
                let at = lines.len();
                let n = head.len();
                lines.splice(at..at, head);
                ends_of.splice(at..at, std::iter::repeat_n(eol, n));
                at + n
            }
        };
        let n = new_lines.len();
        lines.splice(at..at, new_lines);
        ends_of.splice(at..at, std::iter::repeat_n(eol, n));
    }
    // A last line that had no line end gets one only with lines after it.
    let last = ends_of.len().saturating_sub(1);
    let mut text = String::from(bom);
    for (i, (line, end)) in lines.iter().zip(&ends_of).enumerate() {
        text.push_str(line);
        text.push_str(if end.is_empty() && i < last { eol } else { end });
    }
    // Larger, the next start would refuse to read it.
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("the settings file would be larger than {MAX_FILE_BYTES} bytes"));
    }
    match parse(&text) {
        Ok(read) if read == *new => Ok(text),
        Ok(_) => Err("the settings could not be written so that they read back the same".into()),
        Err(e) => Err(format!("the settings could not be written ({e})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{Color, Key, Style};

    #[test]
    fn trusted_servers_are_read_kept_and_written() {
        let old = "[options]\n# ours\ntrusted_servers = nas studio.local\nmouse = on\n";
        let s = parse(old).unwrap();
        assert_eq!(s.trusted_servers, ["nas", "studio.local"]);
        assert_eq!(parse(&s.to_text()).unwrap(), s);
        assert_eq!(parse(&Settings::default().to_text()).unwrap(), Settings::default());
        // Another setting saved leaves them, and another session's, alone.
        let ours = Settings { mouse: false, ..Settings::default() };
        let merged = merge(&Settings::default(), &ours, &s);
        assert_eq!(update_text(old, &merged).unwrap(), old.replace("mouse = on", "mouse = off"));
        // Changed, added and taken away.
        let with = |names: &[&str]| Settings {
            trusted_servers: names.iter().map(|n| n.to_string()).collect(),
            ..Settings::default()
        };
        assert_eq!(update_text("", &with(&["nas"])).unwrap(), "[options]\ntrusted_servers = nas\n");
        assert_eq!(
            update_text("[options]\ntrusted_servers = nas\n", &with(&[])).unwrap(),
            "[options]\ntrusted_servers =\n"
        );
        for (line, why) in [
            (r"trusted_servers = \\nas\music", "line 2: trusted_servers takes servers' names alone"),
            ("trusted_servers = nas\ntrusted_servers = b", "line 3: trusted_servers is set twice"),
        ] {
            assert!(parse(&format!("[options]\n{line}\n")).unwrap_err().starts_with(why), "{line}");
        }
        let many = "nas ".repeat(MAX_TRUSTED_SERVERS + 1);
        assert!(parse(&format!("[options]\ntrusted_servers = {many}\n")).unwrap_err().contains("more than 64"));
    }

    #[test]
    fn a_byte_order_mark_before_the_settings_is_not_part_of_them() {
        // As Notepad's "UTF-8 with BOM" and PowerShell 5.1 write them.
        let old = "\u{feff}[options]\r\nmouse = on\r\n";
        let mut new = parse(old).unwrap();
        assert!(new.mouse);
        new.mouse = false;
        assert_eq!(update_text(old, &new).unwrap(), "\u{feff}[options]\r\nmouse = off\r\n");
        assert_eq!(parse("\u{feff}").unwrap(), Settings::default());
    }

    #[test]
    fn lines_of_settings_that_stay_are_kept_as_written() {
        let old = "[keys]\r\nleft=h left\r\n# mine\r\n[options]\r\nmouse = on\r\n";
        let mut new = parse(old).unwrap();
        new.mouse = false;
        assert_eq!(update_text(old, &new).unwrap(), "[keys]\r\nleft=h left\r\n# mine\r\n[options]\r\nmouse = off\r\n");
        new.keys.bind(Action::Redo, vec![Key::F(9)]);
        let text = update_text(old, &new).unwrap();
        assert_eq!(text, "[keys]\r\nleft=h left\r\nredo = f9\r\n# mine\r\n[options]\r\nmouse = off\r\n");
        // Each line keeps its own end, a last one none.
        let mixed = "[keys]\nleft=h left\r\n[options]\nmouse = on";
        let mut new = parse(mixed).unwrap();
        new.mouse = false;
        assert_eq!(update_text(mixed, &new).unwrap(), "[keys]\nleft=h left\r\n[options]\nmouse = off");
        new.keys.bind(Action::Redo, vec![Key::F(9)]);
        assert_eq!(update_text(mixed, &new).unwrap(), "[keys]\nleft=h left\r\nredo = f9\r\n[options]\nmouse = off");
        // A file that would be too large to read back is not written.
        let big = format!("{}\n", "#".repeat(MAX_FILE_BYTES as usize - 1));
        let e = update_text(&big, &new).unwrap_err();
        assert!(e.contains("larger than 1048576 bytes"), "{e}");
    }

    #[test]
    fn changes_are_written_in_place_keeping_the_rest() {
        let old = "# my settings\n[keys]\n# moving\n  left = z left\nundo = u\n\n[theme]\nbase = light\n# warm\ncursor = black on 214 bold\n";
        let mut new = parse(old).unwrap();
        new.keys.bind(Action::Left, vec![Key::Char('~')]);
        new.keys.bind(Action::Redo, vec![]);
        new.theme.set(Role::Title, Style::fg(Color::Red));
        new.mouse = false;
        let text = update_text(old, &new).unwrap();
        assert_eq!(
            text,
            "# my settings\n[keys]\n# moving\n  left = ~\nundo = u\nredo =\n\n[theme]\nbase = light\n# warm\ncursor = black on 214 bold\ntitle = red\n\n[options]\nmouse = off\n"
        );
        assert_eq!(parse(&text), Ok(new.clone()));
        // Nothing changed, nothing moves.
        assert_eq!(update_text(&text, &new).unwrap(), text);
        // Back to a default: the line stays, saying the default.
        let mut back = new.clone();
        back.keys.bind(Action::Left, Action::Left.defaults().to_vec());
        assert!(update_text(&text, &back).unwrap().contains("\n  left = left\n"));
    }

    #[test]
    fn a_new_file_holds_only_what_differs() {
        assert_eq!(update_text("", &Settings::default()).unwrap(), "");
        let mut s = Settings::default();
        s.keys.bind(Action::Undo, vec![Key::Char('z'), Key::Ctrl('z')]);
        s.set_base("light");
        let text = update_text("", &s).unwrap();
        assert_eq!(text, "[keys]\nundo = z ctrl+z\n\n[theme]\nbase = light\n");
        assert_eq!(parse(&text), Ok(s));
    }

    #[test]
    fn a_full_file_from_before_the_canvas_keeps_its_look() {
        // As 0.33.0, 0.30.0 and 0.25.0 printed it, with one colour of the
        // user's own.
        let old = Settings { base: "terminal", theme: Theme::built_in("terminal").unwrap(), ..Settings::default() };
        let printed = |missing: &[&str]| {
            let text =
                old.to_text().replace("base = terminal", "base = default").replace("drum = bright-cyan", "drum = red");
            let named = |l: &&str| !missing.iter().any(|m| l.starts_with(&format!("{m} = ")));
            text.lines().filter(named).map(|l| format!("{l}\n")).collect::<String>()
        };
        let text = printed(&["canvas"]);
        for missing in [
            &["canvas"][..],
            &["canvas", "off_scale", "in_scale"],
            &["canvas", "off_scale", "in_scale", "clip", "clip_start", "clip_selected"],
        ] {
            let mut s = parse(&printed(missing)).unwrap();
            assert_eq!(s.base, "terminal", "without {missing:?}");
            assert_eq!(s.theme.get(Role::Title), old.theme.get(Role::Title));
            s.set_base("light");
            let light = Theme::built_in("light").unwrap();
            for &r in Role::ALL.iter().filter(|&&r| r != Role::Drum) {
                assert_eq!(s.theme.get(r), light.get(r), "{}", r.id());
            }
            assert_eq!(s.theme.get(Role::Drum), theme::parse_style("red").unwrap());
        }
        // Whatever changes, the file still reads back as it was set.
        let mut changed = vec![parse(&text).unwrap(); 5];
        changed[0].mouse = false;
        changed[1].theme.set(Role::Canvas, theme::parse_style("white on black").unwrap());
        changed[2].set_base("default");
        changed[3].set_base("light");
        for s in &changed {
            assert_eq!(parse(&update_text(&text, s).unwrap()).as_ref(), Ok(s));
        }
        // A file that names some colours keeps its base.
        assert_eq!(parse("[theme]\nbase = default\ntitle = red\n").unwrap().base, "default");
    }

    #[test]
    fn a_new_base_keeps_the_colours_set_apart() {
        let mut s = Settings::default();
        s.theme.set(Role::Cursor, Style::fg(Color::Green));
        s.set_base("light");
        let light = Theme::built_in("light").unwrap();
        assert_eq!(s.theme.get(Role::Cursor), Style::fg(Color::Green));
        assert_eq!(s.theme.get(Role::Title), light.get(Role::Title));
        let text = update_text("[theme]\ncursor = green\n", &s).unwrap();
        assert_eq!(parse(&text), Ok(s.clone()));
        s.set_base("default");
        assert_eq!(s.theme, {
            let mut t = Theme::default();
            t.set(Role::Cursor, Style::fg(Color::Green));
            t
        });
    }

    #[test]
    fn a_merge_keeps_what_another_session_saved() {
        let base = Settings::default();
        let mut ours = base.clone();
        ours.keys.bind(Action::Undo, vec![Key::Char('z')]);
        ours.set_base("light");
        ours.theme.set(Role::Cursor, Style::fg(Color::Red));
        let mut theirs = base.clone();
        theirs.mouse = false;
        theirs.keys.bind(Action::Redo, vec![Key::Char('Z')]);
        theirs.theme.set(Role::Title, Style::fg(Color::Green));
        theirs.keys.bind(Action::Undo, vec![Key::Char('y')]);
        let out = merge(&base, &ours, &theirs);
        assert!(!out.mouse, "untouched here, so theirs");
        assert_eq!(out.keys.keys(Action::Redo), [Key::Char('Z')]);
        assert_eq!(out.keys.keys(Action::Undo), [Key::Char('z')], "changed here, so ours");
        assert_eq!(out.base, "light");
        assert_eq!(out.theme.get(Role::Cursor), Style::fg(Color::Red));
        assert_eq!(out.theme.get(Role::Title), Style::fg(Color::Green), "their own colour survives the new base");
        let light = Theme::built_in("light").unwrap();
        assert_eq!(out.theme.get(Role::Header), light.get(Role::Header));
        assert_eq!(merge(&base, &base, &theirs), theirs, "no change here leaves theirs");
        assert_eq!(merge(&base, &ours, &base), ours, "no change there gives ours");
    }

    #[test]
    fn a_file_that_no_longer_reads_is_left_alone() {
        let err = update_text("[keys]\nundoo = u\n", &Settings::default()).unwrap_err();
        assert!(err.contains("line 2: unknown action 'undoo'") && err.contains("not changed"), "{err}");
    }

    #[test]
    fn an_empty_file_gives_the_defaults() {
        assert_eq!(parse(""), Ok(Settings::default()));
        assert_eq!(parse("# only a comment\n\n[keys]\n[theme]\n"), Ok(Settings::default()));
    }

    #[test]
    fn keys_and_colours_are_set() {
        let s = parse(
            "[keys]\nleft = h Left\npattern_shorter =\n  undo = ctrl+z  \n\n\
             [theme]\nbase = light\ncursor = black on 214 bold\n",
        )
        .unwrap();
        assert_eq!(s.keys.keys(Action::Left), [Key::Char('h'), Key::Left]);
        assert!(s.keys.keys(Action::PatternShorter).is_empty());
        assert_eq!(s.keys.keys(Action::Undo), [Key::Ctrl('z')]);
        assert_eq!(s.keys.keys(Action::Redo), Action::Redo.defaults());
        assert_eq!(s.base, "light");
        assert_eq!(s.theme.get(Role::Cursor), Style::fg(Color::Black).on(Color::Indexed(214)).bold());
        assert_eq!(s.theme.get(Role::Title), Theme::built_in("light").unwrap().get(Role::Title));
        assert!(s.mouse);
        assert!(!parse("[options]\nmouse = off\n").unwrap().mouse);
    }

    #[test]
    fn mistakes_name_their_line() {
        for (text, want) in [
            ("undo = u", "line 1: a setting must come after [keys], [theme] or [options]"),
            ("[options]\nmouse = yes", "line 2: mouse is on or off, not 'yes'"),
            (
                "[options]\nmice = on",
                "line 2: unknown option 'mice' (there are mouse, record_mode, record_timing, count_in, metronome, midi_clock, midi_delay, round_trip and trusted_servers)",
            ),
            ("[options]\ncount_in = 3", "line 2: count_in is off, 1 or 2, not '3'"),
            ("[options]\nround_trip = fast", "line 2: round_trip is a number of milliseconds, not 'fast'"),
            ("[options]\nround_trip = 1000.5", "line 2: round_trip is 0 to 1000 milliseconds, not '1000.5'"),
            ("[options]\nround_trip = -1", "line 2: round_trip is 0 to 1000 milliseconds, not '-1'"),
            ("[options]\nround_trip = 1\nround_trip = 2", "line 3: round_trip is set twice"),
            ("[options]\nrecord_mode = keep", "line 2: record_mode is overdub or replace, not 'keep'"),
            ("[options]\nmouse = on\nmouse = off", "line 3: mouse is set twice"),
            ("[colors]", "line 1: unknown section [colors]"),
            ("[keys]\n\nundoo = u", "line 3: unknown action 'undoo'"),
            ("[keys]\nundo = u\nundo = z", "line 3: undo is set twice"),
            ("[keys]\nundo = ctrl+m", "line 2: ctrl+m cannot be told apart"),
            ("[keys]\nundo", "line 2: expected 'name = value'"),
            ("[keys]\nundo = n", "n is bound to both undo and next_pattern"),
            ("[keys]\nundo = u # comment", "line 2: unknown key 'comment'"),
            ("[theme]\nbase = dark", "line 2: unknown theme 'dark'"),
            ("[theme]\ncursor = pink", "line 2: unknown colour 'pink'"),
            ("[theme]\ncursr = red", "line 2: unknown colour role 'cursr'"),
            ("[theme]\nbase = light\nbase = light", "line 3: base is set twice"),
            ("[keys]\nundo = 1 2 3 4 5 6 7 8 9", "line 2: undo has more than 8 keys"),
        ] {
            let err = parse(text).unwrap_err();
            assert!(err.contains(want), "{text:?}: {err}");
        }
    }

    #[test]
    fn a_file_from_before_a_new_key_still_loads() {
        // Written when `c` was free in the panel: the new default gives way.
        let s = parse("[keys]\ndefault = c\n").unwrap();
        assert_eq!(s.keys.keys(Action::Default), [Key::Char('c')]);
        assert!(s.keys.keys(Action::PluginWindow).is_empty());
        let err = parse("[keys]\ndefault = c\nplugin_window = c\n").unwrap_err();
        assert!(err.contains("c is bound to both default and plugin_window"), "{err}");
        // Written when `%` was free: the slicer gives way.
        let s = parse("[keys]\nundo = %\n").unwrap();
        assert_eq!(s.keys.keys(Action::Undo), [Key::Char('%')]);
        assert!(s.keys.keys(Action::Slice).is_empty());
    }

    #[test]
    fn a_new_key_given_way_stays_implicit_when_saved_and_merged() {
        let base = parse("[keys]\ndefault = c\n").unwrap();
        let mut new = base.clone();
        new.mouse = !new.mouse;
        let text = update_text("[keys]\ndefault = c\n", &new).unwrap();
        assert!(!text.contains("plugin_window"), "{text}");
        assert_eq!(parse(&text).unwrap(), new);
        // `c` moved to another action here while another session put
        // `default` back: the window's default still gives way.
        let mut ours = base.clone();
        ours.keys.bind(Action::Default, vec![Key::Char('0')]);
        ours.keys.bind(Action::InsertChain, vec![Key::Char('c')]);
        let merged = merge(&base, &ours, &Settings::default());
        merged.keys.check().unwrap();
        assert_eq!(merged.keys.keys(Action::InsertChain), [Key::Char('c')]);
        assert!(merged.keys.keys(Action::PluginWindow).is_empty());
        // A key of its own another session gave it is kept, and clashes.
        let mut theirs = Settings::default();
        theirs.keys.bind(Action::PluginWindow, vec![Key::F(11)]);
        let mut ours = Settings::default();
        ours.keys.bind(Action::Undo, vec![Key::F(11)]);
        let merged = merge(&Settings::default(), &ours, &theirs);
        assert_eq!(merged.keys.keys(Action::PluginWindow), [Key::F(11)]);
        assert!(merged.keys.check().unwrap_err().contains("f11 is bound to both undo and plugin_window"));
    }

    #[test]
    fn a_settings_file_too_large_is_refused() {
        let dir = std::env::temp_dir().join(format!("tinvo-conf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let mut text = "[keys]\nundo = u\n".to_string();
        text.push_str(&"#".repeat(MAX_FILE_BYTES as usize - text.len()));
        std::fs::write(&path, &text).unwrap();
        assert!(load(&path).unwrap().1);
        text.push('#');
        std::fs::write(&path, &text).unwrap();
        assert!(load(&path).unwrap_err().ends_with("larger than 1 MiB"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_written_file_reads_back_the_same() {
        let defaults = Settings::default();
        assert_eq!(parse(&defaults.to_text()), Ok(defaults));
        let custom = parse(
            "[keys]\nleft = h left\nright = l right\npattern_shorter = ctrl+l\nchance_up = = +\nplay = space f5\n\
             [theme]\nbase = light\nplay_column = on #203040\n[options]\nmouse = off\n",
        )
        .unwrap();
        let text = custom.to_text();
        assert!(text.contains("\nmouse = off\n"), "{text}");
        assert!(text.contains("\nchance_up = = +\n"), "{text}");
        assert!(text.contains("\nplay = space f5\n"), "{text}");
        assert!(text.contains("\nplay_column = default on #203040\n"), "{text}");
        assert_eq!(parse(&text), Ok(custom));
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = std::env::temp_dir().join(format!("tinvo-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        let _ = std::fs::remove_file(&path);
        assert_eq!(load(&path), Ok((Settings::default(), false)));
        std::fs::write(&path, "[keys]\nundo = z\n").unwrap();
        let (s, found) = load(&path).unwrap();
        assert!(found && s.keys.is(Action::Undo, Key::Char('z')));
        std::fs::write(&path, "[keys]\nundo = zz\n").unwrap();
        let err = load(&path).unwrap_err();
        assert!(err.starts_with(&path.display().to_string()) && err.contains("line 2: unknown key 'zz'"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_round_trip_is_kept_in_milliseconds() {
        let s = parse("[options]\nround_trip = 12.5\n").unwrap();
        assert_eq!(s.recording.round_trip_us, 12_500);
        assert_eq!(parse("[options]\nround_trip = 0.0004\n").unwrap().recording.round_trip_us, 0);
        assert_eq!(parse(&s.to_text()).unwrap(), s, "written and read back");
        assert!(Settings::default().to_text().contains("\nround_trip = 0\n"));
        assert_eq!(
            (round_trip_text(23_456), round_trip_text(7_000), round_trip_text(0)),
            ("23.456".into(), "7".into(), "0".into())
        );
        // Set in place, or added under [options], keeping the rest.
        let mut new = Settings::default();
        new.recording.round_trip_us = 9_750;
        assert_eq!(update_text("[options]\nmouse = on\n", &new).unwrap(), "[options]\nmouse = on\nround_trip = 9.75\n");
        assert_eq!(
            update_text("# mine\n[options]\nround_trip = 1\n", &new).unwrap(),
            "# mine\n[options]\nround_trip = 9.75\n"
        );
        assert_eq!(update_text("[keys]\n", &new).unwrap(), "[keys]\n\n[options]\nround_trip = 9.75\n");
    }

    #[test]
    fn a_file_giving_the_comp_keys_away_still_loads() {
        // Written before the clip view could split and take: ':' and '|'
        // went to actions that work beside it (';' was the inserts' already).
        let s = parse("[keys]\nredo = :\nleft = | left\n").unwrap();
        for a in [Action::ClipSplit, Action::TakePrev] {
            assert!(s.keys.keys(a).is_empty(), "{a:?} yields its key");
        }
        assert_eq!(s.keys.keys(Action::Redo), [crate::tui::Key::Char(':')]);
        let d = Settings::default();
        assert_eq!(d.keys.keys(Action::TakeNext), [crate::tui::Key::Char(';')]);
    }
}
