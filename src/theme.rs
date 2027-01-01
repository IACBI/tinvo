//! The editor's colours: a style for each role something on screen plays,
//! from a built-in theme and the settings file.

use crate::tui::{Color, Style};

const fn fg(c: Color) -> Style {
    Style::fg(c)
}

const fn bg(c: Color) -> Style {
    Style::DEFAULT.on(c)
}

/// A colour of xterm's palette past the 16 a terminal may set as it likes:
/// every terminal shows the same one.
const fn x(n: u8) -> Color {
    Color::Indexed(n)
}

macro_rules! roles {
    ($($name:ident $id:literal [$dark:expr] [$light:expr] [$terminal:expr] $help:literal;)*) => {
        /// Something on screen that has its own style.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Role { $($name),* }

        impl Role {
            pub const ALL: &'static [Role] = &[$(Role::$name),*];

            /// The role's name in the settings file.
            pub fn id(self) -> &'static str {
                match self { $(Role::$name => $id),* }
            }

            pub fn help(self) -> &'static str {
                match self { $(Role::$name => $help),* }
            }

            fn dark(self) -> Style {
                match self { $(Role::$name => $dark),* }
            }

            fn light(self) -> Style {
                match self { $(Role::$name => $light),* }
            }

            fn terminal(self) -> Style {
                match self { $(Role::$name => $terminal),* }
            }
        }
    };
}

use Color::{
    Black, Blue, BrightCyan, BrightGreen, BrightMagenta, BrightRed, BrightWhite, BrightYellow, Cyan, Gray, Green,
    Magenta, Red, White, Yellow,
};

roles! {
    Canvas "canvas" [fg(x(252)).on(x(233))] [fg(x(236)).on(x(255))] [Style::DEFAULT] "the screen behind everything, and text with no colour of its own";
    Text "text" [Style::DEFAULT] [Style::DEFAULT] [Style::DEFAULT] "ordinary text";
    Dim "dim" [fg(x(245))] [fg(x(241))] [fg(Gray)] "separators, column heads, empty steps";
    Beat "beat" [fg(x(254))] [fg(x(16))] [fg(White)] "empty steps on a beat, beat numbers, information lines";
    Title "title" [fg(x(231)).bold()] [fg(x(16)).bold()] [fg(BrightWhite).bold()] "the title of a view";
    Header "header" [fg(x(231)).on(x(24))] [fg(x(16)).on(x(153))] [fg(BrightWhite).on(Blue)] "the top bar";
    HeaderPlay "header_play" [fg(x(156)).on(x(24)).bold()] [fg(x(22)).on(x(153)).bold()] [fg(BrightGreen).on(Blue).bold()] "PLAY in the top bar";
    Playhead "playhead" [fg(x(120))] [fg(x(22))] [fg(BrightGreen)] "the marker above the playing step";
    PlayColumn "play_column" [bg(x(18))] [bg(x(228))] [bg(Blue)] "the playing step (background only)";
    Cursor "cursor" [fg(x(16)).on(x(231))] [fg(x(231)).on(x(234))] [fg(Black).on(BrightWhite)] "the cursor";
    CursorIdle "cursor_idle" [fg(x(16)).on(x(247))] [fg(x(231)).on(x(241))] [fg(Black).on(Gray)] "the grid cursor while the panel has the keys";
    CursorColumn "cursor_column" [bg(x(236))] [bg(x(231))] [bg(Black)] "the cursor's step in the piano roll (background only)";
    Selected "selected" [fg(x(221))] [fg(x(25))] [fg(BrightYellow)] "the marker of the selected track or lane";
    SelectedName "selected_name" [fg(x(231)).bold()] [fg(x(16)).bold()] [fg(BrightWhite).bold()] "the name of the selected track or lane";
    ParamSelected "param_selected" [fg(x(221))] [fg(x(25)).bold()] [fg(BrightWhite)] "the selected parameter while the grid has the keys";
    Note "note" [fg(x(213))] [fg(x(90))] [fg(BrightMagenta)] "a step with one note";
    Chord "chord" [fg(x(114)).bold()] [fg(x(22)).bold()] [fg(BrightGreen)] "a step with a chord";
    Drum "drum" [fg(x(80))] [fg(x(24))] [fg(BrightCyan)] "a drum hit";
    Chance "chance" [fg(x(215))] [fg(x(94))] [fg(Yellow)] "a step that plays by chance";
    Held "held" [fg(x(170))] [fg(x(133))] [fg(Magenta)] "a note still sounding, in the piano roll";
    OffScale "off_scale" [fg(x(231)).on(x(124))] [fg(x(231)).on(x(124))] [fg(BrightWhite).on(Red)] "a note outside the project's scale";
    InScale "in_scale" [fg(x(80))] [fg(x(22))] [fg(BrightCyan)] "the rows in the project's scale, in the piano roll";
    Muted "muted" [fg(x(247))] [fg(x(241))] [fg(Gray)] "the steps of a muted track (foreground only)";
    BlackKey "black_key" [fg(x(239))] [fg(x(249))] [fg(Black)] "empty cells on black-key rows of the piano roll; with a scale set, on the rows outside it";
    PitchCursor "pitch_cursor" [fg(x(221)).bold()] [fg(x(25)).bold()] [fg(BrightYellow).bold()] "the cursor's pitch in the piano roll";
    PitchC "pitch_c" [fg(x(231))] [fg(x(16)).bold()] [fg(BrightWhite)] "the C of each octave in the piano roll";
    Point "point" [fg(x(221)).bold()] [fg(x(25)).bold()] [fg(BrightYellow).bold()] "an automation point";
    Value "value" [fg(x(179))] [fg(x(94))] [fg(Yellow)] "an automated value between points";
    Entry "entry" [fg(x(80))] [fg(x(22))] [fg(BrightCyan)] "a song entry";
    EntryLoop "entry_loop" [fg(x(120))] [fg(x(25)).bold()] [fg(BrightGreen)] "a song entry in the loop region";
    Marker "marker" [fg(x(213)).bold()] [fg(x(90)).bold()] [fg(BrightMagenta).bold()] "a song marker and its name";
    Clip "clip" [fg(x(74))] [fg(x(24))] [fg(Cyan)] "an audio clip's waveform in the clip view";
    ClipStart "clip_start" [fg(x(221)).bold()] [fg(x(125)).bold()] [fg(BrightYellow).bold()] "where a clip starts, in the clip view";
    ClipSelected "clip_selected" [fg(x(120))] [fg(x(22)).bold()] [fg(BrightGreen)] "the clip under the cursor, in the clip view";
    Warning "warning" [fg(x(215))] [fg(x(94)).bold()] [fg(Yellow)] "what to do when a view is empty";
    Mute "mute" [fg(x(16)).on(x(203))] [fg(x(231)).on(x(124))] [fg(Black).on(Red)] "M of a muted track";
    Solo "solo" [fg(x(16)).on(x(221))] [fg(x(16)).on(x(178))] [fg(Black).on(Yellow)] "S of a soloed track";
    PanelFocus "panel_focus" [fg(x(221)).bold()] [fg(x(25)).bold()] [fg(BrightYellow).bold()] "the panel's title while it has the keys";
    Panel "panel" [fg(x(254))] [fg(x(16))] [fg(White)] "the panel's title otherwise";
    StatusBar "status_bar" [bg(x(236))] [bg(x(252))] [bg(Black)] "the bottom line (background only)";
    Prompt "prompt" [fg(x(231)).on(x(236)).bold()] [fg(x(16)).on(x(252)).bold()] [fg(BrightWhite).on(Black).bold()] "a question or prompt on the bottom line";
    Input "input" [fg(x(231)).on(x(236))] [fg(x(16)).on(x(252))] [fg(BrightWhite).on(Black)] "text being typed";
    Message "message" [fg(x(221)).on(x(236))] [fg(x(18)).on(x(252)).bold()] [fg(BrightYellow).on(Black)] "news on the bottom line";
    Hint "hint" [fg(x(250)).on(x(236))] [fg(x(237)).on(x(252))] [fg(Gray).on(Black)] "the key hints on the bottom line";
    ListCursor "list_cursor" [fg(x(16)).on(x(80))] [fg(x(231)).on(x(25))] [fg(Black).on(BrightCyan)] "the cursor in a list";
    TabOn "tab_on" [fg(x(16)).on(x(231)).bold()] [fg(x(231)).on(x(234)).bold()] [fg(Black).on(BrightWhite).bold()] "the open page of the device list";
    HelpKey "help_key" [fg(x(221)).bold()] [fg(x(25)).bold()] [fg(BrightYellow).bold()] "keys on the help screen";
    AnswerKey "answer_key" [fg(x(80)).bold()] [fg(x(25)).bold()] [fg(BrightCyan).bold()] "the answers on the recovery screen";
    MeterLow "meter_low" [fg(x(77))] [fg(x(28))] [fg(BrightGreen)] "a level meter below -6 dBFS (foreground only)";
    MeterHigh "meter_high" [fg(x(221))] [fg(x(130))] [fg(BrightYellow)] "a level meter from -6 dBFS (foreground only)";
    MeterClip "meter_clip" [fg(x(210))] [fg(x(160))] [fg(BrightRed)] "a level meter at full scale (foreground only)";
    MeterEmpty "meter_empty" [fg(x(247))] [fg(x(243))] [fg(Gray)] "the empty part of a level meter (foreground only)";
}

impl Role {
    pub fn from_id(id: &str) -> Option<Role> {
        Role::ALL.iter().copied().find(|r| r.id() == id)
    }
}

/// The built-in themes, by name.
pub const BUILT_IN: [&str; 3] = ["default", "light", "terminal"];

/// A style for every role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    styles: Vec<Style>,
}

impl Default for Theme {
    fn default() -> Self {
        Theme { styles: Role::ALL.iter().map(|r| r.dark()).collect() }
    }
}

impl Theme {
    /// A built-in theme: `default`, which is dark, `light`, or `terminal`.
    /// The first two paint their own background and use colours every
    /// terminal shows alike, so their contrast is known; `terminal` keeps to
    /// the terminal's background and its own 16 colours, whatever they are.
    pub fn built_in(name: &str) -> Option<Theme> {
        let style: fn(Role) -> Style = match name {
            "default" => Role::dark,
            "light" => Role::light,
            "terminal" => Role::terminal,
            _ => return None,
        };
        Some(Theme { styles: Role::ALL.iter().map(|&r| style(r)).collect() })
    }

    pub fn get(&self, r: Role) -> Style {
        self.styles[r as usize]
    }

    pub fn set(&mut self, r: Role, s: Style) {
        self.styles[r as usize] = s;
    }
}

const COLORS: [(&str, Color); 17] = [
    ("default", Color::Default),
    ("black", Black),
    ("red", Red),
    ("green", Green),
    ("yellow", Yellow),
    ("blue", Blue),
    ("magenta", Magenta),
    ("cyan", Cyan),
    ("white", White),
    ("gray", Gray),
    ("bright-red", BrightRed),
    ("bright-green", BrightGreen),
    ("bright-yellow", BrightYellow),
    ("bright-blue", Color::BrightBlue),
    ("bright-magenta", BrightMagenta),
    ("bright-cyan", BrightCyan),
    ("bright-white", BrightWhite),
];

/// Reads a colour: a name such as `bright-cyan`, an xterm palette index
/// (0-255), or `#rrggbb`.
pub fn parse_color(s: &str) -> Result<Color, String> {
    let lower = s.to_ascii_lowercase();
    if let Some(&(_, c)) = COLORS.iter().find(|(n, _)| *n == lower || (lower == "grey" && *n == "gray")) {
        return Ok(c);
    }
    if let Some(hex) = lower.strip_prefix('#') {
        if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
            return Ok(Color::Rgb(byte(0), byte(2), byte(4)));
        }
    } else if !lower.is_empty() && lower.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(n) = lower.parse::<u8>() {
            return Ok(Color::Indexed(n));
        }
    }
    Err(format!("unknown colour '{s}' (a name, 0-255 or #rrggbb)"))
}

/// How a colour is written in the settings file.
pub fn color_name(c: Color) -> String {
    match c {
        Color::Indexed(n) => n.to_string(),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        c => COLORS.iter().find(|(_, k)| *k == c).map_or("default".into(), |(n, _)| n.to_string()),
    }
}

/// Reads a style: `[FG] [on BG] [bold]`, such as `black on bright-white`.
pub fn parse_style(s: &str) -> Result<Style, String> {
    // A style has at most four words: a fifth is all an error needs.
    let words: Vec<&str> = s.split_whitespace().take(5).collect();
    let mut style = Style::DEFAULT;
    let mut rest = &words[..];
    if let [first, tail @ ..] = rest {
        if !first.eq_ignore_ascii_case("on") && !first.eq_ignore_ascii_case("bold") {
            style.fg = parse_color(first)?;
            rest = tail;
        }
    }
    if let [on, tail @ ..] = rest {
        if on.eq_ignore_ascii_case("on") {
            let [color, tail @ ..] = tail else { return Err("'on' needs a colour".into()) };
            style.bg = parse_color(color)?;
            rest = tail;
        }
    }
    if let [b, tail @ ..] = rest {
        if b.eq_ignore_ascii_case("bold") {
            style.bold = true;
            rest = tail;
        }
    }
    match rest {
        [] if !words.is_empty() => Ok(style),
        [] => Err("a style needs a colour, 'on' and a colour, or 'bold'".into()),
        [extra, ..] => Err(format!("unexpected '{extra}' (a style is [colour] [on colour] [bold])")),
    }
}

/// How a style is written in the settings file; [`parse_style`] reads it
/// back.
pub fn style_name(s: Style) -> String {
    let mut out = color_name(s.fg);
    if s.bg != Color::Default {
        out += " on ";
        out += &color_name(s.bg);
    }
    if s.bold {
        out += " bold";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_seen_side_by_side_differ_in_every_theme() {
        // Each group is drawn in one view, where its roles must tell apart.
        let groups: [&[Role]; 6] = [
            &[Role::Dim, Role::Beat, Role::Note, Role::Chord, Role::Drum, Role::Chance],
            &[Role::Dim, Role::Beat, Role::Point, Role::Value],
            &[Role::Dim, Role::Entry, Role::EntryLoop, Role::Marker],
            &[Role::Dim, Role::Beat, Role::Entry, Role::Clip, Role::ClipStart, Role::ClipSelected, Role::Warning],
            &[Role::OffScale, Role::Note, Role::Chord, Role::Drum, Role::Chance, Role::Held, Role::Muted, Role::Cursor],
            &[Role::InScale, Role::Dim, Role::PitchC, Role::PitchCursor],
        ];
        for name in BUILT_IN {
            let theme = Theme::built_in(name).unwrap();
            for group in groups {
                for (i, &a) in group.iter().enumerate() {
                    for &b in &group[i + 1..] {
                        assert_ne!(theme.get(a), theme.get(b), "{name}: {} and {}", a.id(), b.id());
                    }
                }
            }
        }
    }

    /// The red, green and blue of a colour a theme with its own palette uses.
    fn rgb(c: Color) -> [f64; 3] {
        let Color::Indexed(n @ 16..) = c else { panic!("{c:?} is the terminal's to choose") };
        if n >= 232 {
            return [f64::from(8 + 10 * u16::from(n - 232)); 3];
        }
        let n = n - 16;
        [n / 36, n / 6 % 6, n % 6].map(|k| if k == 0 { 0.0 } else { 55.0 + 40.0 * f64::from(k) })
    }

    /// The contrast ratio of WCAG 2.2.
    fn contrast(a: Color, b: Color) -> f64 {
        let luminance = |c: Color| {
            let [r, g, b] = rgb(c)
                .map(|v| v / 255.0)
                .map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_and_marks_stand_out_in_the_themes_with_their_own_palette() {
        use Role::*;
        // Shapes, not text: WCAG asks 3:1 of them, and 4.5:1 of text.
        let shapes =
            [Playhead, Drum, Held, Point, Value, Clip, ClipStart, ClipSelected, MeterLow, MeterHigh, MeterClip];
        // Faint on purpose: empty cells and the rest of a meter, which say
        // nothing on their own.
        let faint = [BlackKey, MeterEmpty];
        let backgrounds = [PlayColumn, CursorColumn, StatusBar];
        // Text the playing step's background, or the cursor's column, can be
        // under: a role with a background of its own keeps that.
        let played = [Note, Chord, Chance, Muted, Entry, EntryLoop, Marker];
        let on_cursor_column = [Note, Chord, Chance, Entry, EntryLoop, Marker];
        for name in ["default", "light"] {
            let t = Theme::built_in(name).unwrap();
            let canvas = t.get(Canvas);
            let or = |c: Color, otherwise: Color| if c == Color::Default { otherwise } else { c };
            let check = |r: Role, bg: Color, on: &str| {
                let least = if shapes.contains(&r) { 3.0 } else { 4.5 };
                let got = contrast(or(t.get(r).fg, canvas.fg), bg);
                assert!(got >= least, "{name}: {} on {on} is {got:.2}:1", r.id());
            };
            for &r in Role::ALL.iter().filter(|r| !faint.contains(r) && !backgrounds.contains(r)) {
                check(r, or(t.get(r).bg, canvas.bg), "its background");
            }
            for r in played.into_iter().chain([Drum, Held, Point, Value, Clip, ClipStart, ClipSelected]) {
                check(r, t.get(PlayColumn).bg, "the play column");
            }
            for r in on_cursor_column.into_iter().chain([Held]) {
                check(r, t.get(CursorColumn).bg, "the cursor's column");
            }
            for r in [MeterLow, MeterHigh, MeterClip] {
                check(r, t.get(Header).bg, "the top bar");
            }
            // The boxes that say where the keys go stand out from what is
            // round them.
            for r in [Cursor, CursorIdle, ListCursor, TabOn] {
                let got = contrast(t.get(r).bg, canvas.bg);
                assert!(got >= 3.0, "{name}: the box of {} is {got:.2}:1", r.id());
            }
        }
    }

    #[test]
    fn roles_are_named_once_and_themes_cover_them() {
        for (i, r) in Role::ALL.iter().enumerate() {
            assert_eq!(Role::from_id(r.id()), Some(*r));
            assert_eq!(*r as usize, i);
            assert!(Role::ALL[..i].iter().all(|o| o.id() != r.id()), "{} twice", r.id());
        }
        for name in BUILT_IN {
            let t = Theme::built_in(name).unwrap();
            assert_eq!(t.styles.len(), Role::ALL.len());
        }
        assert!(Theme::built_in("dark").is_none());
        assert_ne!(Theme::built_in("light"), Theme::built_in("default"));
    }

    #[test]
    fn styles_are_read_and_written_back() {
        for name in BUILT_IN {
            let t = Theme::built_in(name).unwrap();
            for r in Role::ALL {
                assert_eq!(parse_style(&style_name(t.get(*r))), Ok(t.get(*r)), "{name} {}", r.id());
            }
        }
        let s = parse_style("Black on #FF8000 bold").unwrap();
        assert_eq!(s, Style::fg(Black).on(Color::Rgb(255, 128, 0)).bold());
        assert_eq!(style_name(s), "black on #ff8000 bold");
        assert_eq!(parse_style("on 236"), Ok(Style::DEFAULT.on(Color::Indexed(236))));
        assert_eq!(parse_style("bold"), Ok(Style::DEFAULT.bold()));
        assert_eq!(parse_style("grey"), Ok(Style::fg(Gray)));
        let long = format!("red on blue bold extra {}", "x ".repeat(100_000));
        assert_eq!(parse_style(&long), Err("unexpected 'extra' (a style is [colour] [on colour] [bold])".into()));
        for bad in ["", "on", "pink", "256", "#12345", "red bold blue", "red on", "#gg0000"] {
            assert!(parse_style(bad).is_err(), "{bad:?}");
        }
    }
}
