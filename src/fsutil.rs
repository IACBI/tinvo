//! Atomic file replacement, and reading text files of bounded size.
//!
//! A file is written to a fresh temporary file next to it and renamed over
//! it at the end, so a reader never sees a half-written file and a failed
//! write leaves the old one untouched. Each temporary file has a unique name
//! and is created with `create_new`, which refuses to open anything already
//! there, including a symbolic link planted at that name.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// `path` as an error names it: on one line, its control characters escaped,
/// as a name may hold a line break or an escape sequence.
pub fn shown(path: &Path) -> String {
    crate::tui::printable_line(&path.display().to_string())
}

/// Where `path` leads, as a key to compare paths spelled differently: its
/// canonical form, or for a file not there (yet) its nearest existing
/// folder's with the rest of it appended, `..` taken back by name (no
/// link can be among folders not there). A path on a server not allowed
/// ([`crate::servers`]) stays as it is: following it would connect there.
pub fn resolved(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if crate::servers::refusal(&abs).is_some() {
        return abs;
    }
    // A link to a file gone leads where that file was.
    for _ in 0..40 {
        if std::fs::canonicalize(&abs).is_ok() {
            break;
        }
        match std::fs::symlink_metadata(&abs) {
            Ok(m) if m.file_type().is_symlink() => match (std::fs::read_link(&abs), abs.parent()) {
                (Ok(to), Some(dir)) => abs = std::path::absolute(dir.join(to)).unwrap_or(abs),
                _ => break,
            },
            _ => break,
        }
    }
    let mut rest = Vec::new();
    let mut base: &Path = &abs;
    let mut out = loop {
        if let Ok(c) = std::fs::canonicalize(base) {
            break c;
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), _) if parent != base => {
                rest.push(base.components().next_back());
                base = parent;
            }
            _ => break base.to_path_buf(),
        }
    };
    for c in rest.into_iter().rev().flatten() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether `a` and `b` lead to one file, or would once it is there
/// ([`resolved`]). Without case on Windows and macOS, whose usual file
/// systems ignore it.
pub fn same_file(a: &Path, b: &Path) -> bool {
    same_resolved(&resolved(a), &resolved(b))
}

/// [`same_file`] for paths already [`resolved`]. On Unix, two files there
/// are one if the system says so, as a folder on any system may ignore case.
pub fn same_resolved(a: &Path, b: &Path) -> bool {
    let named_alike = if cfg!(any(windows, target_os = "macos")) { same_any_case(a, b) } else { a == b };
    named_alike || same_inode(a, b)
}

/// Whether `a` and `b` are both there and one file (device and inode).
#[cfg(unix)]
fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_inode(_: &Path, _: &Path) -> bool {
    false
}

/// Whether `a` and `b`, [`resolved`], are one path but for case, as
/// Windows and macOS compare names: each character by its one upper case
/// form, where it has one (σ, ς and Σ alike; ß as itself). For names to
/// keep free, as a folder on any system may ignore case.
pub fn same_any_case(a: &Path, b: &Path) -> bool {
    let fold = |p: &Path| -> String {
        p.to_string_lossy()
            .chars()
            .map(|c| {
                let mut u = c.to_uppercase();
                match (u.next(), u.next()) {
                    (Some(one), None) => one,
                    _ => c,
                }
            })
            .collect()
    };
    fold(a) == fold(b)
}

/// Creates a new, empty temporary file in the directory of `path`. Its name
/// does not grow with `path`'s, so a file whose name is as long as a name
/// may be can still be written.
pub fn create_temp_beside(path: &Path) -> io::Result<(File, PathBuf)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    for _ in 0..64 {
        let name = format!(".tinvo-{}-{}.tmp", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed));
        let tmp = path.with_file_name(name);
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => return Ok((f, tmp)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free temporary file name"))
}

/// Renames `from` to `to` unless `to` exists (an `AlreadyExists` error
/// then); a file another program creates at `to` meanwhile is never
/// replaced. Where the file system has hard links this is atomic, since a
/// link to a name already taken fails; elsewhere `from` is copied to `to`.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            // The file is at `to` now; a leftover second name is harmless.
            let _ = std::fs::remove_file(from);
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
        Err(_) => copy_new(from, to),
    }
}

/// Moves `from` to `to` by copying it into a file created with
/// `create_new`, which takes the name only if it is free. Unlike a rename,
/// a reader can see `to` half written, and a failed copy removes it.
fn copy_new(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(to)?;
    let copied = io::copy(&mut source, &mut file).and_then(|_| file.sync_all());
    drop(file);
    drop(source);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    let _ = std::fs::remove_file(from);
    Ok(())
}

/// Where the symbolic links at `path` lead, one to the next; `path`
/// itself if it is no link. A link's target is found from its folder.
pub(crate) fn link_target(path: &Path) -> io::Result<PathBuf> {
    let mut at = path.to_path_buf();
    // As many as Linux follows.
    for _ in 0..40 {
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => {
                let to = std::fs::read_link(&at)?;
                at = match at.parent() {
                    Some(dir) => dir.join(to),
                    None => to,
                };
            }
            _ => return Ok(at),
        }
    }
    Err(io::Error::other(format!("{}: too many levels of symbolic links", shown(path))))
}

/// The file `path` stands for: where its symbolic links lead, or `path` as
/// it is. What goes beside a project or by its folder (its lock, its
/// autosave, its samples' paths) goes by this, as a save writes there.
pub fn through_links(path: &Path) -> PathBuf {
    match link_target(path) {
        Ok(to) if to != path => match (to.parent().map(std::fs::canonicalize), to.file_name()) {
            // Without the `..` a link's target may hold, by which paths in
            // its folder would not be seen as there. Windows' own form of
            // a path takes them out, and its canonical one is not a user's.
            (Some(Ok(dir)), Some(name)) if cfg!(unix) => dir.join(name),
            _ => to,
        },
        _ => path.to_path_buf(),
    }
}

/// Replaces `path` with `bytes` atomically. Through a symbolic link, the
/// file it leads to is replaced and the link stays; on Unix the file keeps
/// its permissions.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let path = &link_target(path)?;
    let (mut file, tmp) = create_temp_beside(path)?;
    #[cfg(unix)]
    let kept = match std::fs::metadata(path) {
        Ok(old) => file.set_permissions(old.permissions()),
        Err(_) => Ok(()),
    };
    #[cfg(not(unix))]
    let kept = Ok(());
    let result = kept.and_then(|()| file.write_all(bytes)).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// The `O_NONBLOCK` flag of each platform's <fcntl.h>, where it is known;
/// elsewhere a named pipe opens waiting for a writer.
#[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd"))]
const NONBLOCK: Option<i32> = Some(0x0004);
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64"
    )
))]
const NONBLOCK: Option<i32> = Some(0o4000);
#[cfg(not(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "arm",
            target_arch = "aarch64",
            target_arch = "riscv64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "s390x",
            target_arch = "loongarch64"
        )
    )
)))]
#[cfg_attr(not(unix), allow(dead_code))]
const NONBLOCK: Option<i32> = None;

/// Whether [`open_without_waiting`] opens a named pipe without waiting on
/// this platform.
#[cfg(test)]
pub const OPENS_WITHOUT_WAITING: bool = NONBLOCK.is_some();

/// Opens `path` for reading without waiting for a writer, were it a named
/// pipe (`O_NONBLOCK`, which reading a plain file ignores). Callers check
/// what was opened, since the name may have changed since they last looked.
pub fn open_without_waiting(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    if let Some(flag) = NONBLOCK {
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, flag);
    }
    options.open(path)
}

/// Reads at most `max` bytes from the plain file `path`. A longer file is
/// an error once `max + 1` bytes are read, so a huge file cannot take all
/// memory; anything else (a folder, a FIFO, a device) is refused, opened
/// without waiting for it where the platform allows.
pub fn read_bytes(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    // Checked by name before opening too: where a pipe cannot be opened
    // without waiting, and for a device, opening it could wait.
    if !std::fs::metadata(path)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    let mut file = open_without_waiting(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    let too_large = || {
        let size = if max >= 1 << 20 { format!("{} MiB", max >> 20) } else { format!("{max} bytes") };
        io::Error::new(io::ErrorKind::InvalidData, format!("larger than {size}"))
    };
    // Known too large, it is not read; the reading stays bounded too, as
    // the file may grow meanwhile.
    if meta.len() > max {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file).take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Reads the plain file `path` as UTF-8 text of at most `max` bytes, as
/// [`read_bytes`] does.
pub fn read_text(path: &Path, max: u64) -> io::Result<String> {
    String::from_utf8(read_bytes(path, max)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not UTF-8 text"))
}

/// Temporary folders for tests, gone when the test is.
#[cfg(test)]
pub(crate) mod test_dir {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Dir(String, PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    thread_local! {
        // Each test runs on a thread of its own, which drops these as it
        // ends, after all the test held and also when it failed.
        static DIRS: RefCell<Vec<Dir>> = const { RefCell::new(Vec::new()) };
    }

    /// This test's folder for `name`: empty the first time it asks, then
    /// the same one.
    pub(crate) fn test_dir(name: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        DIRS.with_borrow_mut(|dirs| {
            if let Some(d) = dirs.iter().find(|d| d.0 == name) {
                return d.1.clone();
            }
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("tinvo-{name}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            dirs.push(Dir(name.into(), path.clone()));
            path
        })
    }

    #[test]
    fn a_folder_lasts_as_long_as_its_test_even_a_failed_one() {
        let made = |fails: bool| {
            let (tx, rx) = std::sync::mpsc::channel();
            let test = std::thread::spawn(move || {
                let d = test_dir("own");
                std::fs::write(d.join("a"), "a").unwrap();
                assert_eq!(test_dir("own"), d, "the same one again");
                assert!(d.join("a").exists(), "with what it held");
                tx.send(d).unwrap();
                if fails {
                    // As a failed assertion does, without its message.
                    std::panic::resume_unwind(Box::new(()));
                }
            });
            assert_eq!(test.join().is_err(), fails);
            rx.recv().unwrap()
        };
        let (passed, failed) = (made(false), made(true));
        assert_ne!(passed, failed, "each test has its own");
        assert!(!Path::new(&passed).exists() && !Path::new(&failed).exists());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_path_is_named_on_one_line() {
        assert_eq!(shown(Path::new("a\nb\u{1b}[2J.wav")), "a\\nb\\u{1b}[2J.wav");
    }

    /// 192.0.2.1 is set aside for examples (RFC 5737). Without the check
    /// Windows tries to connect there for some 20 seconds.
    #[test]
    #[cfg(windows)]
    fn comparing_a_path_on_a_server_not_allowed_does_not_ask_for_it() {
        let path = Path::new(r"\\192.0.2.1\music\kick.wav");
        let start = std::time::Instant::now();
        assert_eq!(resolved(path), path);
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
    }

    #[test]
    fn a_file_with_a_name_as_long_as_names_go_is_written() {
        let dir = std::env::temp_dir().join(format!("tinvo-fsutil-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 255 bytes, the most a name may be on most file systems.
        let path = dir.join(format!("{}.tvo", "a".repeat(251)));
        write_atomic(&path, b"tinvo 20\n").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"tinvo 20\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn text_is_read_up_to_its_limit() {
        let dir = std::env::temp_dir().join(format!("tinvo-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.txt");
        std::fs::write(&path, "çok").unwrap();
        assert_eq!(read_text(&path, 4).unwrap(), "çok");
        let e = read_text(&path, 3).unwrap_err();
        assert_eq!((e.kind(), e.to_string()), (io::ErrorKind::InvalidData, "larger than 3 bytes".into()));
        std::fs::write(&path, [0xff, b'a']).unwrap();
        assert_eq!(read_text(&path, 4).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(read_text(&dir.join("none"), 4).unwrap_err().kind(), io::ErrorKind::NotFound);
        // Only a plain file is read; a pipe opens without waiting for a
        // writer, where the platform allows. (Windows refuses to open a
        // folder at all.)
        assert!(read_text(&dir, 4).is_err());
        #[cfg(unix)]
        assert_eq!(read_text(&dir, 4).unwrap_err().to_string(), "not a file");
        #[cfg(windows)]
        assert!(read_text(Path::new("NUL"), 4).is_err(), "a device");
        #[cfg(unix)]
        if OPENS_WITHOUT_WAITING {
            let fifo = dir.join("pipe");
            assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
            assert!(!open_without_waiting(&fifo).unwrap().metadata().unwrap().is_file());
            assert_eq!(read_text(&fifo, 4).unwrap_err().to_string(), "not a file");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replaces_atomically_and_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("tinvo-fsutil-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        // Two temporary files for one target never share a name.
        let (_, a) = create_temp_beside(&path).unwrap();
        let (_, b) = create_temp_beside(&path).unwrap();
        assert_ne!(a, b);
        std::fs::remove_file(a).unwrap();
        std::fs::remove_file(b).unwrap();
        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("a.txt")]);
        // A failed rename (the target is a directory) cleans up.
        let sub = dir.join("sub");
        std::fs::create_dir(&sub).unwrap();
        assert!(write_atomic(&sub, b"x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Makes `link` a symbolic link to the file `to`, or says why it cannot
    /// (Windows allows it only in developer mode or to an administrator).
    pub(crate) fn symlink_file(to: &Path, link: &Path) -> io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(to, link);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(to, link);
        #[cfg(not(any(unix, windows)))]
        return Err(io::Error::other("no symbolic links"));
    }

    #[test]
    fn writing_through_a_symbolic_link_writes_the_file_it_leads_to() {
        let dir = std::env::temp_dir().join(format!("tinvo-fsutil-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("real")).unwrap();
        let real = dir.join("real").join("song.tvo");
        std::fs::write(&real, "old").unwrap();
        // A link to a link, each relative to its folder.
        let (link, outer) = (dir.join("link.tvo"), dir.join("outer.tvo"));
        if let Err(e) = symlink_file(Path::new("real/song.tvo"), &link) {
            eprintln!("skipped: no symbolic links here ({e})");
            std::fs::remove_dir_all(&dir).unwrap();
            return;
        }
        symlink_file(Path::new("link.tvo"), &outer).unwrap();
        write_atomic(&outer, b"new").unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"new");
        for l in [&link, &outer] {
            assert!(std::fs::symlink_metadata(l).unwrap().file_type().is_symlink(), "{}", l.display());
        }
        // A link to a file not there yet makes it.
        std::fs::remove_file(&real).unwrap();
        write_atomic(&link, b"again").unwrap();
        assert_eq!(std::fs::read(&real).unwrap(), b"again");
        assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        // Nothing is left beside the link or the file.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        assert_eq!(std::fs::read_dir(dir.join("real")).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_written_again_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("tinvo-fsutil-mode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.conf");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&path, dir.join("link")).unwrap();
        write_atomic(&dir.join("link"), b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_name_is_taken_only_while_it_is_free() {
        let dir = std::env::temp_dir().join(format!("tinvo-rename-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("from"), dir.join("to"));
        for publish in [rename_new, copy_new] {
            std::fs::write(&from, "new").unwrap();
            std::fs::write(&to, "theirs").unwrap();
            assert_eq!(publish(&from, &to).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
            assert_eq!(std::fs::read_to_string(&to).unwrap(), "theirs");
            std::fs::remove_file(&to).unwrap();
            publish(&from, &to).unwrap();
            assert_eq!(std::fs::read_to_string(&to).unwrap(), "new");
            assert!(!from.exists());
            std::fs::remove_file(&to).unwrap();
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn names_of_one_file_are_one_file_whatever_the_names() {
        let dir = std::env::temp_dir().join(format!("tinvo-inode-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // As a folder ignoring case gives one file two names; a hard link
        // does the same on any file system.
        let (kick, other) = (dir.join("kick.wav"), dir.join("Kick.wav"));
        std::fs::write(&kick, b"x").unwrap();
        if std::fs::symlink_metadata(&other).is_err() {
            std::fs::hard_link(&kick, &other).unwrap();
        }
        assert!(same_file(&kick, &other));
        // Two files, or one not there, are told apart by name.
        std::fs::write(dir.join("snare.wav"), b"x").unwrap();
        assert!(!same_file(&kick, &dir.join("snare.wav")));
        assert!(!same_file(&kick, &dir.join("gone.wav")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn paths_spelled_differently_lead_to_one_file_whether_or_not_it_is_there() {
        let dir = std::env::temp_dir().join(format!("tinvo-resolved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let plain = dir.join("take.wav");
        // Not there: by the folders that are and the names that are not.
        assert!(same_file(&plain, &dir.join("sub").join("..").join("take.wav")));
        assert!(same_file(&plain, &dir.join("gone").join("..").join(".").join("take.wav")));
        assert!(!same_file(&plain, &dir.join("sub").join("take.wav")));
        // There, and once it is gone again.
        std::fs::write(&plain, b"x").unwrap();
        assert!(same_file(&dir.join("sub").join("..").join("take.wav"), &plain));
        std::fs::remove_file(&plain).unwrap();
        assert_eq!(same_file(&plain, &dir.join("TAKE.wav")), cfg!(any(windows, target_os = "macos")));
        // Folded as those file systems fold: one upper case form each.
        let folds = cfg!(any(windows, target_os = "macos"));
        assert_eq!(same_file(&dir.join("aσ.wav"), &dir.join("AΣ.wav")), folds);
        assert_eq!(same_file(&dir.join("aς.wav"), &dir.join("AΣ.wav")), folds);
        assert!(!same_file(&dir.join("\u{212A}.wav"), &dir.join("K.wav")));
        // A link to a file gone leads where it was.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("sub").join("gone.wav"), dir.join("link.wav")).unwrap();
            assert!(same_file(&dir.join("link.wav"), &dir.join("sub").join("gone.wav")));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
