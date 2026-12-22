//! Sounds: a track's instrument, strip and insert effects in a file of
//! their own, to load into any project. The file is a project of one track
//! with nothing to play, so it reads and writes, and stays readable, as
//! projects do ([`Project::sound`], [`Project::with_sound`]).

use crate::project::Project;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

pub const EXTENSION: &str = "tvs";
/// The folder of sounds, beside the settings file.
pub const FOLDER: &str = "sounds";
/// Files listed at most.
const MAX_LISTED: usize = 4096;
/// How far into a file its track is looked for.
const MAX_HEAD: u64 = 1 << 20;

/// A sound file in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    /// Its `track` line's instrument, or none if it has no track to show.
    pub instrument: Option<String>,
}

/// The sounds in `dir`, by name whatever the case; none if there is no such
/// folder yet.
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let files = match std::fs::read_dir(dir) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found: Vec<Entry> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| is_sound(p) && p.is_file())
        .take(MAX_LISTED)
        .map(|path| Entry {
            name: path.file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned()),
            instrument: instrument(&path),
            path,
        })
        .collect();
    found.sort_by_cached_key(|e| (e.name.to_lowercase(), e.name.clone()));
    Ok(found)
}

fn is_sound(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// The instrument a sound file's track line names, without reading the rest,
/// which can hold a plugin's whole state.
fn instrument(path: &Path) -> Option<String> {
    let head = BufReader::new(std::fs::File::open(path).ok()?.take(MAX_HEAD));
    let line = head.lines().map_while(Result::ok).find_map(|l| l.trim().strip_prefix("track ").map(str::to_string))?;
    Some(line.trim().to_string())
}

/// The file `typed` names: a bare name is a sound in `dir`, anything else a
/// path, which `absolute` completes. The extension is added if missing.
pub fn path_for(typed: &str, dir: Option<&Path>, absolute: impl Fn(&str) -> PathBuf) -> Result<PathBuf, String> {
    let named = if is_sound(Path::new(typed)) { typed.to_string() } else { format!("{typed}.{EXTENSION}") };
    if typed.contains(['/', '\\']) {
        return Ok(absolute(&named));
    }
    // Refused everywhere, so a sound's file can move to any system; on
    // Windows a colon would even name a drive or a stream.
    if let Some(c) = typed.chars().find(|c| "<>:\"|?*".contains(*c) || c.is_control()) {
        return Err(format!("a sound's name cannot have {c:?}"));
    }
    Ok(dir.map_or_else(|| absolute(&named), |d| d.join(&named)))
}

/// `name` as a file name to offer: what [`path_for`] would refuse, or take
/// for a folder, is a dash.
pub fn file_name(name: &str) -> String {
    name.chars().map(|c| if "<>:\"|?*/\\".contains(c) || c.is_control() { '-' } else { c }).collect()
}

/// Reads a sound file.
pub fn load(path: &Path) -> Result<Project, String> {
    let p = Project::load(path)?;
    match p.tracks.len() {
        1 => Ok(p),
        n => Err(format!("{}: not a sound, a project of {n} tracks", crate::fsutil::shown(path))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_name_is_in_the_folder_and_a_path_is_a_path() {
        let dir = Path::new("lib");
        let at = |t: &str| path_for(t, Some(dir), |p| Path::new("home").join(p));
        assert_eq!(at("Fat bass"), Ok(dir.join("Fat bass.tvs")));
        assert_eq!(at("v1.2"), Ok(dir.join("v1.2.tvs")));
        assert_eq!(at("Lead.TVS"), Ok(dir.join("Lead.TVS")));
        assert_eq!(at("mine/Lead"), Ok(Path::new("home").join("mine/Lead.tvs")));
        assert!(at("C:lead").is_err() && at("a?").is_err());
        assert_eq!(path_for("a", None, |p| Path::new("home").join(p)), Ok(Path::new("home").join("a.tvs")));
        assert_eq!(at(&file_name("A/B: 1?")), Ok(dir.join("A-B- 1-.tvs")));
    }
}
