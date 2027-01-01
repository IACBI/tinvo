//! The command line, run as a user runs it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TINVO: &str = env!("CARGO_BIN_EXE_tinvo");

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tinvo-cmdline-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tinvo(dir: &Path, args: &[&str]) -> Output {
    Command::new(TINVO).args(args).current_dir(dir).output().unwrap()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn import_writes_only_a_project_file() {
    let dir = temp_dir("import");
    assert!(tinvo(&dir, &["demo", "demo.tvo"]).status.success());
    assert!(tinvo(&dir, &["render", "demo.tvo", "demo.mid", "--loops", "1"]).status.success());
    for (name, why) in [
        ("--help", "unknown option '--help'"),
        ("out.wav", "out.wav: give a name ending in .tvo"),
        ("demo.mid", "demo.mid: give a name ending in .tvo"),
        ("demo.tvo", "demo.tvo exists; import writes a new project"),
    ] {
        let out = tinvo(&dir, &["import", "demo.mid", name]);
        assert!(!out.status.success() && stderr(&out).contains(why), "{name}: {}", stderr(&out));
    }
    // Nor under a project a session has open.
    let lock = tinvo::lock::Lock::acquire(&dir.join("held.tvo")).unwrap();
    assert!(!tinvo(&dir, &["import", "demo.mid", "held.tvo"]).status.success());
    drop(lock);
    let out = tinvo(&dir, &["import", "demo.mid", "song.tvo"]);
    assert!(out.status.success(), "{}", stderr(&out));
    tinvo::project::Project::load(&dir.join("song.tvo")).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["demo.mid", "demo.tvo", "song.tvo"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn demo_writes_only_a_project_file() {
    let dir = temp_dir("demo");
    // An option is not a file name.
    let out = tinvo(&dir, &["demo", "--help"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("unknown option '--help'"), "{}", stderr(&out));
    // A file that is not a project is never written over, nor made.
    std::fs::write(dir.join("kick.wav"), "theirs").unwrap();
    for name in ["kick.wav", "demo.wav", "demo"] {
        let out = tinvo(&dir, &["demo", name]);
        assert!(!out.status.success());
        assert!(stderr(&out).contains(&format!("{name}: give a name ending in .tvo")), "{}", stderr(&out));
    }
    assert_eq!(std::fs::read_to_string(dir.join("kick.wav")).unwrap(), "theirs");
    // Nor is a project no session has open.
    std::fs::write(dir.join("song.tvo"), "tinvo 22\n").unwrap();
    let out = tinvo(&dir, &["demo", "song.tvo"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("song.tvo exists; demo writes a new project"), "{}", stderr(&out));
    assert_eq!(std::fs::read_to_string(dir.join("song.tvo")).unwrap(), "tinvo 22\n");
    let out = tinvo(&dir, &["demo", "demo.tvo"]);
    assert!(out.status.success(), "{}", stderr(&out));
    tinvo::project::Project::load(&dir.join("demo.tvo")).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    names.sort();
    assert_eq!(names, ["demo.tvo", "kick.wav", "song.tvo"]);
    std::fs::remove_dir_all(&dir).unwrap();
}
