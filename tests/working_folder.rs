//! A session's files stay where they were opened when the working folder
//! changes, as a plugin's file dialog changes it on Windows. In a process
//! of its own: the working folder is the whole process's.

use tinvo::app::App;
use tinvo::project::Project;
use tinvo::tui::Key;

#[test]
fn a_project_opened_by_a_relative_path_is_saved_where_it_was_opened() {
    let root = std::env::temp_dir().join(format!("tinvo-working-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (a, b) = (root.join("a"), root.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    Project::demo().save(&a.join("song.tvo")).unwrap();
    std::fs::write(b.join("song.tvo"), "theirs").unwrap();

    std::env::set_current_dir(&a).unwrap();
    let project = Project::load("song.tvo".as_ref()).unwrap();
    let mut app = App::new(project, Some("song.tvo".into()), None, 48_000, "none".into());
    std::env::set_current_dir(&b).unwrap();
    app.handle_key(Key::Char('x'));
    app.handle_key(Key::Ctrl('s'));
    let status = app.status_text().map(str::to_string);
    // Save As offers the project's own name, which saves it again.
    app.handle_key(Key::Char('x'));
    app.handle_key(Key::Char('W'));
    app.handle_key(Key::Enter);
    let again = app.status_text().map(str::to_string);
    let edited_twice = app.project.clone();
    // A name typed in a prompt is the start folder's, as statuses name it.
    app.handle_key(Key::Char('W'));
    for _ in 0..40 {
        app.handle_key(Key::Backspace);
    }
    for c in "other".chars() {
        app.handle_key(Key::Char(c));
    }
    app.handle_key(Key::Enter);
    let other = app.status_text().map(str::to_string);
    std::env::set_current_dir(env!("CARGO_MANIFEST_DIR")).unwrap();

    assert_eq!(std::fs::read_to_string(b.join("song.tvo")).unwrap(), "theirs");
    assert_eq!(status.as_deref(), Some("Saved song.tvo"), "named as it was given");
    assert_eq!(again.as_deref(), Some("Saved song.tvo"));
    assert_eq!(Project::load(&a.join("song.tvo")).unwrap(), edited_twice, "both edits are saved");
    assert_eq!(other.as_deref(), Some("Saved other.tvo"));
    assert_eq!(Project::load(&a.join("other.tvo")).unwrap(), edited_twice);
    assert!(!b.join("other.tvo").exists());
    drop(app);
    std::fs::remove_dir_all(&root).unwrap();
}
