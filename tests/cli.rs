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

/// A share this computer does not have, asked for as another's would be.
#[cfg(windows)]
const NOWHERE: &str = r"\\localhost\tinvo-test-no-such-share";

#[test]
#[cfg(windows)]
fn a_file_s_word_alone_does_not_connect_to_a_server() {
    let dir = temp_dir("servers");
    // Settings of the test's own, which the user's must not decide.
    let settings = dir.join("tinvo");
    std::fs::create_dir_all(&settings).unwrap();
    let run = |args: &[&str]| Command::new(TINVO).args(args).current_dir(&dir).env("APPDATA", &dir).output().unwrap();
    let song =
        format!("tinvo 19\ntempo 120\ntrack sampler\nsample {NOWHERE}\\kick.wav\nstep 0 60 100 1 100 1 0 -\nend\n");
    std::fs::write(dir.join("song.tvo"), song).unwrap();
    let refused = "on the server localhost, which is not among the trusted_servers of the settings";
    let out = run(&["render", "song.tvo", "song.wav"]);
    assert!(!out.status.success() && stderr(&out).contains(refused), "{}", stderr(&out));
    assert!(!dir.join("song.wav").exists());
    // Nor what an SFZ instrument plays or includes.
    std::fs::write(dir.join("kit.sfz"), format!("<region> sample={NOWHERE}\\kick.wav\n")).unwrap();
    let out = run(&["sfz", "kit.sfz"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains(refused), "{said}{}", stderr(&out));
    std::fs::write(dir.join("more.sfz"), format!("#include \"{NOWHERE}\\kit.sfz\"\n<region> sample=a.wav\n")).unwrap();
    let out = run(&["sfz", "more.sfz"]);
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), stderr(&out));
    assert!(said.contains(refused), "{said}");
    // Nor in a spelling Windows makes the same path of.
    for prefix in ["//?/C:/../UNC/localhost", r"\\.\C:\..\UNC\localhost", r"\\?\UNC\x\..\localhost"] {
        let share = "tinvo-test-no-such-share";
        let song = format!("tinvo 19\ntempo 120\ntrack sampler\nsample {prefix}/{share}/kick.wav\nend\n");
        std::fs::write(dir.join("odd.tvo"), song).unwrap();
        let out = run(&["render", "odd.tvo", "song.wav"]);
        assert!(stderr(&out).contains("a device's path, not a file's"), "{prefix}: {}", stderr(&out));
        std::fs::write(dir.join("odd.sfz"), format!("#include \"{prefix}/{share}/kit.sfz\"\n")).unwrap();
        let out = run(&["sfz", "odd.sfz"]);
        assert!(stderr(&out).contains("a device's path, not a file's"), "{prefix}: {}", stderr(&out));
    }
    // Trusted, it is asked for, and not found.
    std::fs::write(settings.join("tinvo.conf"), "[options]\ntrusted_servers = LocalHost\n").unwrap();
    let out = run(&["render", "song.tvo", "song.wav"]);
    assert!(!out.status.success() && !stderr(&out).contains(refused), "{}", stderr(&out));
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
