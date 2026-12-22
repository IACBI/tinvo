//! What the commands print, to a reader that does not wait for all of it.

use std::process::{Command, Stdio};

#[test]
fn a_reader_that_left_does_not_fail_a_command() {
    for args in [["--help"], ["--version"], ["settings"]] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_tinvo"))
            .args(args)
            // Where no settings file of the user's is.
            .env("APPDATA", env!("CARGO_TARGET_TMPDIR"))
            .env("XDG_CONFIG_HOME", env!("CARGO_TARGET_TMPDIR"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // Closed well before the process has started and printed.
        drop(child.stdout.take());
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.is_empty(), "{args:?}: {:?}, {said}", out.status);
    }
}
