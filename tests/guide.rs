//! Plays the user's guide in `docs/guide`: every key press a page tells the
//! reader to make goes to a real editor, and every screen a page shows must
//! be the one the editor draws at that point.
//!
//! A page's markup, in HTML comments a reader does not see:
//! - `<!-- start NAME -->` opens the editor as `tinvo NAME` does in a new, empty
//!   folder (`start demo`: as `tinvo` does, with the demo beat);
//! - `<!-- wav NAME tone|drums SECONDS -->` puts a WAV file there to load;
//! - `<!-- wait -->` lets background work (a stretch, say) finish;
//! - `<!-- screen WxH -->`, or `<!-- screen WxH rows A-B -->` for some of its
//!   rows, is followed by a ```text block holding the screen.
//!
//! A line starting with `**Press:**` presses the keys it names in backticks, as
//! the key list (`?`) names them; `×3` after one presses it three times, and
//! one after the word "type" is typed as text.
//!
//! `TINVO_UPDATE_GUIDE=1 cargo test --test guide` writes the screens anew.

use std::path::{Path, PathBuf};
use tinvo::app::App;
use tinvo::keymap::key_label;
use tinvo::project::Project;
use tinvo::tui::{Key, Screen};
use tinvo::wav::{FileWriter, SampleFormat};

const RATE: u32 = 48_000;

/// Every key a page may name, by the name the key list gives it.
fn key_named(name: &str) -> Option<Key> {
    let mut keys: Vec<Key> = (' '..='~').map(Key::Char).collect();
    keys.extend(('a'..='z').map(Key::Ctrl));
    keys.extend((1..=12).map(Key::F));
    keys.extend([
        Key::Up,
        Key::Down,
        Key::Left,
        Key::Right,
        Key::Enter,
        Key::Esc,
        Key::Backspace,
        Key::Tab,
        Key::BackTab,
        Key::Delete,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
    ]);
    keys.into_iter().find(|&k| key_label(k) == name)
}

/// What one `**Press:**` line asks for, in order.
fn presses(line: &str, at: &str) -> Vec<Key> {
    let parts: Vec<&str> = line.split('`').collect();
    assert!(parts.len() % 2 == 1, "{at}: unmatched backtick in {line:?}");
    let mut keys = Vec::new();
    for i in (1..parts.len()).step_by(2) {
        let (before, token, after) = (parts[i - 1].trim_end(), parts[i], parts[i + 1].trim_start());
        if before.ends_with("type") {
            keys.extend(token.chars().map(Key::Char));
            continue;
        }
        let key = key_named(token).unwrap_or_else(|| panic!("{at}: no key is called {token:?}"));
        let times = after
            .strip_prefix('×')
            .map(|n| n.chars().take_while(char::is_ascii_digit).collect::<String>())
            .map_or(1, |n| n.parse().unwrap_or_else(|_| panic!("{at}: a count after ×")));
        keys.extend(std::iter::repeat_n(key, times));
    }
    keys
}

/// A WAV file of `seconds`: a sung-like tone (A3 with vibrato and a few
/// harmonics) or a drum loop (a decaying noise hit on each eighth note).
fn fixture(path: &Path, kind: &str, seconds: f64) {
    let frames = (seconds * f64::from(RATE)) as usize;
    let mut seed = 1u32;
    let mut noise = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    let mut phase = 0.0f64;
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(RATE);
        let v = match kind {
            "tone" => {
                let f = 220.0 * (1.0 + 0.006 * (std::f64::consts::TAU * 5.5 * t).sin());
                phase += f / f64::from(RATE);
                let p = std::f64::consts::TAU * phase;
                let fade = (t / 0.05).min((seconds - t) / 0.05).clamp(0.0, 1.0);
                (0.5 * p.sin() + 0.25 * (2.0 * p).sin() + 0.12 * (3.0 * p).sin()) * 0.6 * fade
            }
            "drums" => {
                let since = t % 0.25;
                let body =
                    (std::f64::consts::TAU * 60.0 * since).sin() * if (t / 0.25) as usize % 2 == 0 { 1.0 } else { 0.0 };
                (body * 0.6 + f64::from(noise()) * 0.4) * (-since * 30.0).exp()
            }
            _ => panic!("no fixture {kind}"),
        } as f32;
        out.extend([v, v]);
    }
    let mut w = FileWriter::create(path, 2, RATE, SampleFormat::Pcm24).unwrap();
    w.write(&out).unwrap();
    w.finish().unwrap();
}

/// The screen the editor draws, `rows` of it (from 1), right-trimmed.
fn screen(app: &App, w: u16, h: u16, rows: (u16, u16)) -> Vec<String> {
    let mut s = Screen::new(w, h);
    app.draw(&mut s);
    (rows.0 - 1..rows.1.min(h)).map(|y| s.row_text(y).trim_end().to_string()).collect()
}

/// `WxH` and the rows of a screen marker.
fn screen_spec(spec: &str, at: &str) -> (u16, u16, (u16, u16)) {
    let mut words = spec.split_whitespace();
    let size = words.next().unwrap_or_else(|| panic!("{at}: a screen needs its size"));
    let (w, h) = size.split_once('x').unwrap_or_else(|| panic!("{at}: size as WxH"));
    let (w, h): (u16, u16) = (w.parse().unwrap(), h.parse().unwrap());
    let rows = match (words.next(), words.next()) {
        (Some("rows"), Some(r)) => {
            let (a, b) = r.split_once('-').unwrap_or_else(|| panic!("{at}: rows as A-B"));
            (a.parse().unwrap(), b.parse().unwrap())
        }
        (None, _) => (1, h),
        _ => panic!("{at}: after the size, only rows A-B"),
    };
    (w, h, rows)
}

/// Plays one page in `dir`; returns the page with its screens as drawn.
fn play(page: &str, name: &str, dir: &Path) -> (String, Vec<String>) {
    let mut app: Option<App> = None;
    let mut out = Vec::new();
    let mut wrong = Vec::new();
    let lines: Vec<&str> = page.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let at = format!("{name}:{}", i + 1);
        out.push(line.to_string());
        i += 1;
        let marker = line.trim().strip_prefix("<!--").and_then(|l| l.strip_suffix("-->")).map(str::trim);
        if let Some(m) = marker {
            let (word, rest) = m.split_once(' ').unwrap_or((m, ""));
            match word {
                "start" => {
                    for f in std::fs::read_dir(dir).unwrap() {
                        let p = f.unwrap().path();
                        if p.is_dir() { std::fs::remove_dir_all(p).unwrap() } else { std::fs::remove_file(p).unwrap() }
                    }
                    app = Some(if rest == "demo" {
                        let mut a = App::new(Project::demo(), None, None, RATE, "Speakers".into());
                        a.set_status("Demo beat loaded. Space plays, ? shows all keys.");
                        a
                    } else {
                        let mut a = App::new(Project::starter(), Some(rest.into()), None, RATE, "Speakers".into());
                        a.set_status(format!("New project; it will be saved to {rest}"));
                        a
                    });
                }
                "wav" => {
                    let w: Vec<&str> = rest.split_whitespace().collect();
                    let [file, kind, secs] = w[..] else { panic!("{at}: wav NAME KIND SECONDS") };
                    fixture(&dir.join(file), kind, secs.parse().unwrap());
                }
                "wait" => {
                    let a = app.as_mut().unwrap_or_else(|| panic!("{at}: nothing started"));
                    let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
                    while a.status_text().is_some_and(|s| s.starts_with("Working")) {
                        assert!(std::time::Instant::now() < until, "{at}: still working after 5 minutes");
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        a.tick();
                    }
                }
                "screen" => {
                    let a = app.as_ref().unwrap_or_else(|| panic!("{at}: nothing started"));
                    let (w, h, rows) = screen_spec(rest, &at);
                    let drawn = screen(a, w, h, rows);
                    assert!(lines.get(i).is_some_and(|l| l.trim() == "```text"), "{at}: a text block follows");
                    let end = (i + 1..lines.len()).find(|&j| lines[j].trim() == "```").expect("the block ends");
                    let shown: Vec<String> = lines[i + 1..end].iter().map(|l| l.trim_end().to_string()).collect();
                    if shown != drawn {
                        wrong.push(format!("{at}: the screen differs:\n{}", drawn.join("\n")));
                    }
                    out.push(lines[i].to_string());
                    out.extend(drawn);
                    out.push(lines[end].to_string());
                    i = end + 1;
                }
                _ => {}
            }
        } else if let Some(rest) = line.trim_start().strip_prefix("**Press:**") {
            let a = app.as_mut().unwrap_or_else(|| panic!("{at}: nothing started"));
            for k in presses(rest, &at) {
                a.handle_key(k);
                a.tick();
            }
        }
    }
    let mut text = out.join("\n");
    if page.ends_with('\n') {
        text.push('\n');
    }
    (text, wrong)
}

#[test]
fn the_guide_does_what_it_says() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("guide");
    let update = std::env::var_os("TINVO_UPDATE_GUIDE").is_some();
    let work: PathBuf = std::env::temp_dir().join(format!("tinvo-guide-{}", std::process::id()));
    let mut pages: Vec<PathBuf> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).collect();
    pages.retain(|p| p.extension().is_some_and(|e| e == "md"));
    pages.sort();
    assert!(!pages.is_empty(), "no pages in {}", root.display());
    let mut wrong = Vec::new();
    for page in &pages {
        let name = page.file_name().unwrap().to_string_lossy().into_owned();
        let dir = work.join(name.trim_end_matches(".md"));
        std::fs::create_dir_all(&dir).unwrap();
        // Saves, exports and takes go where a reader's would: beside the project.
        std::env::set_current_dir(&dir).unwrap();
        let text = std::fs::read_to_string(page).unwrap().replace("\r\n", "\n");
        let (drawn, differs) = play(&text, &name, &dir);
        if update && drawn != text {
            std::fs::write(page, drawn).unwrap();
        } else {
            wrong.extend(differs);
        }
    }
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")).unwrap();
    let _ = std::fs::remove_dir_all(&work);
    assert!(wrong.is_empty(), "{}\n\nTINVO_UPDATE_GUIDE=1 cargo test --test guide draws them anew", wrong.join("\n\n"));
}
