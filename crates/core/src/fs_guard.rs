//! Guarded file access inside a project folder.
//!
//! A project folder can come from someone else (a Git clone or pull, a
//! copied or synced folder). On Linux and macOS a checkout recreates
//! committed symbolic links, and on Windows a copied folder can hold
//! junctions. Following such a link would let a project make the app
//! write, move or read files outside the project, or read a device or a
//! pipe (`/dev/zero`, a FIFO) without end.
//!
//! The rules here, used by every store that writes or reads project files:
//!
//! - [`check_within`]: no existing component of a path *below* the trusted
//!   `base` folder may be a symbolic link (or a Windows junction). The base
//!   itself is the user's choice and may be a link.
//! - [`create_dir_all_within`]: creates folders below `base` one by one,
//!   refusing a link at any level instead of following it.
//! - [`rename_within`]: moves a file between two folders under `base`.
//! - [`open_regular`] / [`open_regular_nofollow`]: open without blocking on
//!   a pipe and require a regular file on the opened handle, so a stat-then-
//!   open race cannot swap in a device.
//! - [`read_regular_bounded`]: reads at most `max` bytes of a regular file.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path};

fn refused(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn shown(rel: &[&OsStr]) -> String {
    rel.iter()
        .map(|c| c.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn link_refused(rel: &[&OsStr]) -> io::Error {
    refused(format!(
        "{} is a symbolic link or junction; links inside a project folder are not followed",
        shown(rel)
    ))
}

/// Whether `rel`, a relative path written with `/` (and, when `windows` is
/// set, also `\`) separators, names only plain components below its base.
/// Refused: empty paths and components, `.` and `..`, absolute paths, and,
/// for Windows, drive prefixes (`C:`), UNC and device paths (`\\host\share`,
/// `//host/share`, `\\?\…`, `\\.\…`, `\??\…`) and alternate data streams
/// (`name:stream`). A pure function, so the Windows forms are tested on
/// every platform.
pub fn is_plain_relative(rel: &str, windows: bool) -> bool {
    if rel.is_empty() || rel.starts_with('/') || (windows && rel.starts_with('\\')) {
        return false;
    }
    let mut parts: Box<dyn Iterator<Item = &str>> = if windows {
        Box::new(rel.split(['/', '\\']))
    } else {
        Box::new(rel.split('/'))
    };
    parts.all(|c| {
        !c.is_empty()
            && c != "."
            && c != ".."
            && !c.contains('\0')
            && !(windows && (c.contains(':') || c == "?" || c == "??"))
    })
}

/// The components of `path` below `base`, all plain names.
fn relative_components<'a>(base: &Path, path: &'a Path) -> io::Result<Vec<&'a OsStr>> {
    let rel = path.strip_prefix(base).map_err(|_| {
        refused(format!(
            "{} is not inside {}",
            path.display(),
            base.display()
        ))
    })?;
    let mut out = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(name) => out.push(name),
            _ => {
                return Err(refused(format!(
                    "{} is not a plain path inside {}",
                    path.display(),
                    base.display()
                )));
            }
        }
    }
    if let Some(text) = rel.to_str()
        && !text.is_empty()
        && !is_plain_relative(text, cfg!(windows))
    {
        return Err(refused(format!(
            "{} is not a plain path inside {}",
            path.display(),
            base.display()
        )));
    }
    Ok(out)
}

/// Refuse `path` unless it is lexically inside `base` (plain names only)
/// and no existing component below `base`, `path` itself included, is a
/// symbolic link or junction. Every existing component but the last must be
/// a folder. Components that do not exist yet are allowed: they are what a
/// write is about to create.
pub fn check_within(base: &Path, path: &Path) -> io::Result<()> {
    let rel = relative_components(base, path)?;
    let mut cur = base.to_path_buf();
    for (i, name) in rel.iter().enumerate() {
        cur.push(name);
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => return Err(link_refused(&rel[..=i])),
            Ok(m) if i + 1 < rel.len() && !m.is_dir() => {
                return Err(refused(format!("{} is not a folder", shown(&rel[..=i]))));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Create `dir` and any missing folders between `base` and it, refusing a
/// symbolic link or junction at any level below `base` instead of following
/// it (as [`fs::create_dir_all`] would). `base` itself is created if needed.
pub fn create_dir_all_within(base: &Path, dir: &Path) -> io::Result<()> {
    let rel = relative_components(base, dir)?;
    fs::create_dir_all(base)?;
    let mut cur = base.to_path_buf();
    for (i, name) in rel.iter().enumerate() {
        cur.push(name);
        match fs::create_dir(&cur) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let m = fs::symlink_metadata(&cur)?;
        if m.file_type().is_symlink() {
            return Err(link_refused(&rel[..=i]));
        }
        if !m.is_dir() {
            return Err(refused(format!("{} is not a folder", shown(&rel[..=i]))));
        }
    }
    Ok(())
}

/// Move `from` to `to`, both inside `base`. The folders on both paths must
/// be real folders (no links); `to`'s folder is created the same way as
/// [`create_dir_all_within`]. `from` itself may be a link: a rename moves
/// the link, never what it points to.
pub fn rename_within(base: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let from_dir = from
        .parent()
        .ok_or_else(|| refused(format!("{} has no folder", from.display())))?;
    let to_dir = to
        .parent()
        .ok_or_else(|| refused(format!("{} has no folder", to.display())))?;
    check_within(base, from_dir)?;
    create_dir_all_within(base, to_dir)?;
    check_within(base, to)?;
    fs::rename(from, to)
}

fn require_regular(file: File, path: &Path) -> io::Result<File> {
    let m = file.metadata()?;
    if m.file_type().is_symlink() {
        return Err(refused(format!(
            "{} is a symbolic link or junction",
            path.display()
        )));
    }
    if !m.is_file() {
        return Err(refused(format!("{} is not a regular file", path.display())));
    }
    Ok(file)
}

fn open_with(path: &Path, nofollow: bool) -> io::Result<File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Non-blocking, so opening a FIFO with no writer returns at once
        // (and is then refused as not a regular file); it has no effect on
        // reads of a regular file.
        let mut flags = libc::O_NONBLOCK;
        if nofollow {
            flags |= libc::O_NOFOLLOW;
        }
        opts.custom_flags(flags);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: open a link itself, so the handle's
        // metadata shows it as a link and it is refused.
        if nofollow {
            opts.custom_flags(0x0020_0000);
        }
    }
    match opts.open(path) {
        Ok(f) => require_regular(f, path),
        #[cfg(unix)]
        Err(e) if nofollow && e.raw_os_error() == Some(libc::ELOOP) => Err(refused(format!(
            "{} is a symbolic link; links inside a project folder are not followed",
            path.display()
        ))),
        Err(e) => Err(e),
    }
}

/// Open `path` for reading, following links, and require a regular file on
/// the opened handle. A FIFO does not block the open; a device, a pipe or a
/// folder is refused.
pub fn open_regular(path: &Path) -> io::Result<File> {
    open_with(path, false)
}

/// [`open_regular`], but a symbolic link as the last component is refused
/// instead of followed.
pub fn open_regular_nofollow(path: &Path) -> io::Result<File> {
    open_with(path, true)
}

/// Read at most `max` bytes from `file`: `None` when it holds more.
pub fn read_bounded(file: File, max: u64) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

/// Read at most `max` bytes of a regular file (`None` when it is larger).
/// A symlink to a device or a pipe (`/dev/zero`, a FIFO) is refused instead
/// of read without end.
pub fn read_regular_bounded(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    read_bounded(open_regular(path)?, max)
}

/// [`read_regular_bounded`] for a file of a project: `path` must pass
/// [`check_within`] for `base` and must not itself be a link.
pub fn read_regular_bounded_within(
    base: &Path,
    path: &Path,
    max: u64,
) -> io::Result<Option<Vec<u8>>> {
    check_within(base, path)?;
    read_bounded(open_regular_nofollow(path)?, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_relative_paths_refuse_windows_forms() {
        for bad in [
            r"\\host\share\x",
            "//host/share/x",
            r"\\?\UNC\host\share\x",
            r"\\?\C:\x",
            r"\\.\pipe\x",
            r"\\.\COM1",
            r"\??\UNC\host\share",
            r"\??\C:\x",
            r"C:\x",
            "C:x",
            "a/b:stream",
            r"a\..\..\x",
            "a/../x",
            "./a",
            "a//b",
            "",
            "/abs",
            r"\abs",
        ] {
            assert!(!is_plain_relative(bad, true), "{bad:?} must be refused");
        }
        for good in ["models/m1.hdm.json", r"models\.history\m1", "a b/c-d_e.f"] {
            assert!(is_plain_relative(good, true), "{good:?}");
        }
        // Outside Windows a backslash and a colon are ordinary name bytes.
        assert!(is_plain_relative(r"a\b:c", false));
        assert!(!is_plain_relative("a/../b", false));
        assert!(!is_plain_relative("//host/share", false));
    }

    #[test]
    fn paths_outside_or_not_plain_are_refused() {
        let dir = tempfile::tempdir().expect("tmp");
        let base = dir.path().join("p");
        fs::create_dir(&base).expect("mkdir");
        assert!(check_within(&base, &base.join("a").join("b")).is_ok());
        assert!(check_within(&base, &base).is_ok());
        assert!(check_within(&base, dir.path()).is_err());
        assert!(check_within(&base, &base.join("..").join("x")).is_err());
        assert!(create_dir_all_within(&base, &base.join("..").join("x")).is_err());
        assert!(!dir.path().join("x").exists());
    }

    #[test]
    fn folders_are_created_and_files_read_bounded() {
        let dir = tempfile::tempdir().expect("tmp");
        let base = dir.path().join("p");
        let deep = base.join("a").join(".history").join("x");
        create_dir_all_within(&base, &deep).expect("create");
        create_dir_all_within(&base, &deep).expect("again");
        assert!(deep.is_dir());
        let f = deep.join("f.json");
        fs::write(&f, b"0123456789").expect("write");
        assert_eq!(
            read_regular_bounded(&f, 10).expect("read").as_deref(),
            Some(&b"0123456789"[..])
        );
        assert_eq!(read_regular_bounded(&f, 9).expect("read"), None);
        assert!(
            read_regular_bounded_within(&base, &f, 10)
                .expect("read")
                .is_some()
        );
        assert!(
            open_regular(&deep).is_err(),
            "a folder is not a regular file"
        );
        // A file where a folder is expected.
        assert!(create_dir_all_within(&base, &f.join("sub")).is_err());
        assert!(check_within(&base, &f.join("sub")).is_err());
        let to = base.join("b").join("g.json");
        rename_within(&base, &f, &to).expect("rename");
        assert!(to.is_file() && !f.exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_below_the_base_are_refused_not_followed() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tmp");
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).expect("mkdir");
        let base = dir.path().join("p");
        fs::create_dir_all(base.join("models")).expect("mkdir");
        symlink(&outside, base.join("models").join(".history")).expect("link");

        let target = base.join("models").join(".history").join("m1");
        let e = create_dir_all_within(&base, &target).expect_err("link");
        assert!(e.to_string().contains("models/.history"), "{e}");
        assert!(check_within(&base, &target.join("x.json")).is_err());
        assert_eq!(fs::read_dir(&outside).expect("ls").count(), 0);

        let file = base.join("models").join("m1.hdm.json");
        fs::write(&file, "{}").expect("write");
        assert!(rename_within(&base, &file, &target.join("x.json")).is_err());
        assert!(file.is_file(), "nothing was moved");
        assert_eq!(fs::read_dir(&outside).expect("ls").count(), 0);

        // A link as the last component of a read is refused too.
        let real = dir.path().join("real.txt");
        fs::write(&real, "secret").expect("write");
        let link = base.join("models").join("link.hdm.json");
        symlink(&real, &link).expect("link");
        assert!(read_regular_bounded_within(&base, &link, 100).is_err());
        assert!(open_regular_nofollow(&link).is_err());
        // Without the project rule, a link to a regular file is followed.
        assert!(read_regular_bounded(&link, 100).expect("read").is_some());

        // The base itself may be a link (the user's choice).
        let base_link = dir.path().join("p-link");
        symlink(&base, &base_link).expect("link");
        create_dir_all_within(&base_link, &base_link.join("recipes")).expect("create");
    }

    #[cfg(unix)]
    #[test]
    fn devices_and_pipes_are_refused_without_blocking() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().expect("tmp");
        let zero = dir.path().join("zero.json");
        symlink("/dev/zero", &zero).expect("link");
        assert!(read_regular_bounded(&zero, 1024).is_err());
        assert!(open_regular(Path::new("/dev/zero")).is_err());

        let fifo = dir.path().join("pipe.csv");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(made.success());
        // Opening a FIFO with no writer would block for ever without
        // O_NONBLOCK; here it returns at once and is refused.
        let (tx, rx) = std::sync::mpsc::channel();
        let p = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(open_regular(&p).is_err());
        });
        let refused = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("open_regular blocked on a FIFO");
        assert!(refused);
    }
}
