//! Which other computers TINVO may open files on.
//!
//! On Windows a path can name a file on another computer
//! (`\\server\share\kick.wav`). Touching such a path in any way, even asking
//! whether it is there, makes Windows connect to that computer and may sign
//! the user in to it. A project or an SFZ instrument from someone else can
//! name any computer, so what such a file names is touched only once its
//! server is allowed: by the user naming a file there themselves, by the
//! project being there too, by the settings (`trusted_servers`) or by the
//! answer to the question the editor asks. Elsewhere no path connects
//! anywhere by itself, and every path is allowed.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{PoisonError, RwLock};

/// Where a path leads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    /// On this computer, as far as the path says (a drive letter can stand
    /// for a server the user connected themselves).
    Here,
    /// On the server of this name.
    Server(String),
    /// By Windows' internal names, or in a form no one types, to where the
    /// text does not say: a server can be reached without being named.
    Device,
}

/// The servers allowed, in lower case, and the device paths the user named.
static ALLOWED: RwLock<BTreeSet<String>> = RwLock::new(BTreeSet::new());

fn place(path: &Path) -> Place {
    if cfg!(windows) { windows_place(&path.to_string_lossy()) } else { Place::Here }
}

/// Where Windows takes `path`, by its text alone. Both slashes count, as
/// they do there.
fn windows_place(path: &str) -> Place {
    let slash = |c: char| c == '\\' || c == '/';
    // `.`, `..` and what Windows may read as one.
    let dots = |p: &str| trimmed(p).is_empty();
    // `\\;LanmanRedirector\nas`: the server comes after the first name.
    let server = |p: &str| match trimmed(p) {
        "" => Place::Device,
        p if p.starts_with(';') || p.contains('?') => Place::Device,
        p => Place::Server(p.to_string()),
    };
    let mut parts = path.split(slash).filter(|p| !p.is_empty());
    let mut start = path.chars();
    let rooted = start.next().is_some_and(slash);
    let Some(first) = parts.next().filter(|_| rooted) else { return Place::Here };
    let double = start.next().is_some_and(slash);
    // The internal names' own root, and a server with no name: no file's
    // path starts so.
    if first == "??" || (double && start.next().is_some_and(slash)) {
        return Place::Device;
    }
    // `\\?\` and `\\.\` lead there too.
    if !(double && matches!(first, "?" | ".")) {
        return match parts.next() {
            _ if !double => Place::Here,
            Some(share) if dots(share) => Place::Device,
            _ => server(first),
        };
    }
    // Windows takes `..` back past the drive and past the server here:
    // `\\.\C:\..\UNC\nas` is on `nas`. After `\\?\` it takes nothing back,
    // but a `/` is part of a name there, not the end of one.
    if parts.clone().any(dots) || (path.starts_with(r"\\?\") && path.contains('/')) {
        return Place::Device;
    }
    let name = parts.next().unwrap_or_default();
    let drive = name.len() == 2 && name.ends_with(':') && name.as_bytes()[0].is_ascii_alphabetic();
    let volume = name.get(..7).is_some_and(|v| v.eq_ignore_ascii_case("volume{"));
    if drive || volume {
        return Place::Here;
    }
    match parts.next() {
        Some(s) if name.eq_ignore_ascii_case("unc") => server(s),
        _ => Place::Device,
    }
}

/// A name without the dots and spaces at its end, which Windows drops.
fn trimmed(name: &str) -> &str {
    name.trim_end_matches(['.', ' '])
}

fn is_allowed(key: &str) -> bool {
    ALLOWED.read().unwrap_or_else(PoisonError::into_inner).contains(&trimmed(key).to_lowercase())
}

/// Allows the server called `name` until the program ends.
pub fn allow(name: &str) {
    ALLOWED.write().unwrap_or_else(PoisonError::into_inner).insert(trimmed(name).to_lowercase());
}

/// Allows the server `path` is on, if it is on one: for a path the user
/// named, never for one a file names.
pub fn allow_named(path: &Path) {
    match place(path) {
        Place::Here => {}
        Place::Server(name) => allow(&name),
        Place::Device => allow(&path.to_string_lossy()),
    }
}

/// Why `path`, which a file names, may not be touched, if it may not.
pub fn refusal(path: &Path) -> Option<String> {
    match place(path) {
        Place::Here => None,
        Place::Server(name) => (!is_allowed(&name)).then(|| {
            let name = crate::tui::printable_line(&name);
            format!("on the server {name}, which is not among the trusted_servers of the settings")
        }),
        Place::Device => (!is_allowed(&path.to_string_lossy())).then(|| "a device's path, not a file's".to_string()),
    }
}

/// The servers `paths` lead to that are not allowed, each once, in order.
pub fn not_allowed<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let (mut seen, mut out) = (BTreeSet::new(), Vec::new());
    for path in paths {
        if let Place::Server(name) = place(Path::new(path)) {
            if seen.insert(name.to_lowercase()) && !is_allowed(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// Whether `name` can be a server's: what stands between `\\` and the next
/// slash of a path there.
pub fn is_name(name: &str) -> bool {
    !name.starts_with(';')
        && !trimmed(name).is_empty()
        && !name.contains(|c: char| matches!(c, '\\' | '/' | '?') || c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_to_other_computers_are_told_from_those_here() {
        let server = |p: &str, name: &str| assert_eq!(windows_place(p), Place::Server(name.into()), "{p}");
        for p in [
            r"\\nas\music\kick.wav",
            "//nas/music/kick.wav",
            r"\/nas\music",
            r"\\nas",
            r"\\nas.\music",
            r"\\?\UNC\nas\music\kick.wav",
            r"\\?\unc\nas\music",
            "//?/UNC/nas/music",
            r"\\.\UNC\nas\music",
            // No way out of the share, this way.
            r"\\nas\music\..\..\other\kick.wav",
        ] {
            server(p, "nas");
        }
        // WebDAV over the web: another server than `nas`.
        server(r"\\nas@SSL@8443\music\kick.wav", "nas@SSL@8443");
        for p in [
            "",
            "kick.wav",
            r"kits\kick.wav",
            r"C:\kits\kick.wav",
            "C:/kits//kick.wav",
            "C:kick.wav",
            r"\kits\kick.wav",
            "/home/u/kick.wav",
            r"\\?\C:\kits\kick.wav",
            r"\\.\C:\kits\kick.wav",
            r"\\?\Volume{b75e2c83-0000-0000-0000-602f00000000}\kick.wav",
        ] {
            assert_eq!(windows_place(p), Place::Here, "{p}");
        }
        for p in [
            r"\\?\GLOBALROOT\Device\Mup\nas\music\kick.wav",
            r"\\.\pipe\x",
            r"\\.\GLOBAL\UNC\nas\music",
            r"\\?\UNC",
            r"\\?\",
            r"\\?\é",
            // `..` leads from the drive, or the server named, to another.
            "//?/C:/../UNC/nas/music/kick.wav",
            r"\\?\C:\..\UNC\nas\music",
            r"\\.\C:\..\UNC\nas\music",
            r"\\.\C:\kits\..\.. \UNC\nas\music",
            r"\\.\UNC\other\..\nas\music",
            "//?/UNC/other/../nas/music",
            r"\??\C:\kick.wav",
            r"\\\nas\music",
            r"\??\UNC\nas\music",
            r"\\other\..\nas\music",
            // The server's name, to Windows: `nas/x.example`.
            r"\\?\UNC\nas/x.example\music\kick.wav",
            r"\\..\nas\music",
            // The name that connects, before the server's.
            r"\\;LanmanRedirector\nas\music",
            r"\\?\UNC\;LanmanRedirector\nas\music",
        ] {
            assert_eq!(windows_place(p), Place::Device, "{p}");
        }
    }

    /// Every path of a few pieces, as Windows itself writes it out before
    /// opening it: it leads where its text was taken to, or was not trusted.
    /// (One that starts with `\\?\` it opens as written.)
    #[test]
    #[cfg(windows)]
    fn windows_makes_no_path_lead_elsewhere_than_its_text_says() {
        let starts =
            ["", r"\\", "//", r"\\.\", "//?/", r"\\.\C:\", "//?/C:/", r"\\.\UNC\", "//?/UNC/", r"\\?\", r"\??\"];
        let pieces =
            ["\\", "/", "?", ".", "..", ".. ", "...", " ", "C:", "UNC", "nas", ";Lanman", r"\..\", "/UNC/other/"];
        let mut servers = 0;
        for n in 0..starts.len() * pieces.len().pow(5) {
            let (mut n, mut path) = (n / starts.len(), starts[n % starts.len()].to_string());
            for _ in 0..5 {
                path.push_str(pieces[n % pieces.len()]);
                n /= pieces.len();
            }
            let said = windows_place(&path);
            servers += usize::from(matches!(said, Place::Server(_)));
            let Ok(full) = std::path::absolute(&path) else { continue };
            let full = full.to_str().unwrap();
            assert!(said == Place::Device || windows_place(full) == said, "{path:?} ({said:?}) is {full:?}");
        }
        assert!(servers > 1000, "{servers}");
    }

    #[test]
    fn a_server_is_refused_until_it_is_allowed() {
        // Names no other test uses: what is allowed holds for the process.
        let path = Path::new(r"\\Refused-Here\music\kick.wav");
        let device = Path::new(r"\\?\GLOBALROOT\Device\Mup\refused-here\music\kick.wav");
        if !cfg!(windows) {
            assert_eq!((refusal(path), refusal(device)), (None, None));
            assert!(not_allowed([r"\\refused-here\music\kick.wav"]).is_empty());
            return;
        }
        assert!(refusal(path).unwrap().contains("Refused-Here"));
        assert!(refusal(device).is_some());
        let named = [r"\\refused-here\a.wav", r"C:\a.wav", r"\\REFUSED-HERE\b.wav", r"\\refused-too\a.wav"];
        assert_eq!(not_allowed(named), ["refused-here", "refused-too"]);
        allow_named(Path::new(r"\\REFUSED-here\other\song.tvo"));
        assert_eq!(refusal(path), None);
        assert_eq!(not_allowed(named), ["refused-too"]);
        // A server allowed is no way in for the device that leads there.
        assert!(refusal(device).is_some());
        allow_named(device);
        assert_eq!(refusal(device), None);
    }

    #[test]
    fn server_names() {
        for name in ["nas", "nas.local", "192.168.1.5", "nas@SSL@8443"] {
            assert!(is_name(name), "{name}");
        }
        for name in ["", "?", ".", "..", "??", ";LanmanRedirector", r"\\nas", "nas/music", "my nas", "nas\u{7}"] {
            assert!(!is_name(name), "{name:?}");
        }
    }
}
