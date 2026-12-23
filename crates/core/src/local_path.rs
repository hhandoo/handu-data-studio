//! The one rule for paths that come from content other people can write.
//!
//! A project, a pipeline, a recipe, a connection export or a database file
//! can name a file path. On Windows, opening (or even asking whether a file
//! exists at) a network path such as `\\server\share\x.csv` makes Windows
//! connect to that server over SMB or WebDAV and send the user's sign-in
//! (NTLM) hash, which can be cracked or relayed (HDS-088). A path from
//! shared content must therefore be checked here **before any filesystem
//! call**: [`check`] refuses every form that can leave this computer's own
//! disks, on every platform, so a project made on Linux is refused the same
//! way it would be on Windows.
//!
//! The check is purely lexical: it never touches the filesystem, so calling
//! it on a hostile path is always safe.

use std::fmt;
use std::path::Path;

/// Why a path was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NonLocalKind {
    /// `\\server\share`, `//server/share`, `\\?\…`, `\\.\…`, `\??\…` and
    /// mixed-slash forms of them.
    NetworkOrDevice,
    /// `scheme://…` or `file:…`.
    Url,
}

/// A path that is not a plain path on this computer's own disks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonLocalPath {
    pub path: String,
    pub kind: NonLocalKind,
}

impl fmt::Display for NonLocalPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            NonLocalKind::NetworkOrDevice => "a network or device path",
            NonLocalKind::Url => "a URL",
        };
        write!(
            f,
            "{} is {what}; only files on this computer's own disks can be opened",
            self.path
        )
    }
}

impl std::error::Error for NonLocalPath {}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Refuse `path` unless it is a plain path on this computer's own disks.
///
/// Refused, with either slash and in any mix of slashes:
/// - UNC paths: `\\server\share\x`, `//server/share/x`, `\\server@SSL@443\x`
///   (WebDAV), and every other path that starts with two separators;
/// - Win32 file and device namespaces: `\\?\C:\x`, `\\?\UNC\server\share`,
///   `\\.\pipe\x`, `\\.\PhysicalDrive0`, `\\?\GLOBALROOT\Device\Mup\…`;
/// - the NT object namespace: `\??\UNC\server\share`, `\??\C:\x`, `/??/…`;
/// - URLs: `scheme://…` (a one-letter "scheme" is a drive, `C://x`) and `file:`.
///
/// Accepted: absolute and relative paths on a local disk (`/data/x.csv`,
/// `C:\data\x.csv`, `C:/data/x.csv`, `data\x.csv`, `x.csv`).
pub fn check(path: &Path) -> Result<(), NonLocalPath> {
    check_str(&path.to_string_lossy())
}

/// [`check`] for a path held as text.
pub fn check_str(path: &str) -> Result<(), NonLocalPath> {
    let refuse = |kind| {
        Err(NonLocalPath {
            path: path.to_string(),
            kind,
        })
    };
    // Leading spaces are not part of a Windows path prefix, but be strict:
    // judge the path as a tool that trims them would see it.
    let text = path.trim_start();
    let mut chars = text.chars();
    let first = chars.next();
    let second = chars.next();
    if first.is_some_and(is_sep) && second.is_some_and(is_sep) {
        return refuse(NonLocalKind::NetworkOrDevice);
    }
    // `\??\` (and `/??/`): the NT namespace, passed through unchanged by
    // the Win32 path conversion, so `\??\UNC\server\share` is a share.
    if first.is_some_and(is_sep) {
        let rest: Vec<char> = text.chars().skip(1).take(3).collect();
        if rest.len() == 3 && rest[0] == '?' && rest[1] == '?' && is_sep(rest[2]) {
            return refuse(NonLocalKind::NetworkOrDevice);
        }
    }
    if let Some((scheme, _)) = text.split_once("://")
        // One letter is a Windows drive (`C://data`), not a scheme.
        && scheme.len() > 1
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return refuse(NonLocalKind::Url);
    }
    if text
        .get(..5)
        .is_some_and(|p| p.eq_ignore_ascii_case("file:"))
    {
        return refuse(NonLocalKind::Url);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_network_device_and_nt_paths_are_refused_everywhere() {
        for bad in [
            r"\\attacker\share\orders.csv",
            r"\\203.0.113.5\s\orders.csv",
            r"\\attacker.example@SSL@443\DavWWWRoot\x.csv",
            "//attacker/share/orders.csv",
            r"\/attacker/share",
            r"/\attacker\share",
            r"\\?\C:\data\orders.csv",
            r"\\?\UNC\attacker\share\x.csv",
            r"//?/UNC/attacker/share/x.csv",
            r"\\?\GLOBALROOT\Device\Mup\attacker\share\x",
            r"\\.\pipe\x",
            r"\\.\PhysicalDrive0",
            r"//./C:/x.csv",
            r"\??\UNC\attacker\share\x.csv",
            r"\??\C:\data\x.csv",
            "/??/UNC/attacker/share/x.csv",
            r"\??/UNC/attacker/share",
            r"  \\attacker\share\x.csv",
        ] {
            let e = check_str(bad).expect_err(bad);
            assert_eq!(e.kind, NonLocalKind::NetworkOrDevice, "{bad}");
            assert!(
                e.to_string().contains("only files on this computer"),
                "{bad}: {e}"
            );
            assert!(check(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn urls_are_refused() {
        for bad in [
            "http://example.com/orders.csv",
            "https://example.com/orders.csv",
            "s3://bucket/orders.parquet",
            "file://attacker/share/x.csv",
            "file:///C:/x.csv",
            r"FILE:\\attacker\share",
            "file:x.csv",
            "git+ssh://host/x",
        ] {
            let e = check_str(bad).expect_err(bad);
            assert_eq!(e.kind, NonLocalKind::Url, "{bad}");
        }
    }

    #[test]
    fn local_paths_are_accepted() {
        for good in [
            "/data/orders.csv",
            "/home/me/??/x.csv",
            r"C:\data\orders.csv",
            "C:/data/orders.csv",
            "C://data/orders.csv",
            r"data\orders.csv",
            "orders.csv",
            "a:b.csv",
            r"\data\orders.csv",
            r"\?\x.csv",
            "./x.csv",
            "../x.csv",
            "profile.csv",
        ] {
            check_str(good).expect(good);
            check(Path::new(good)).expect(good);
        }
    }
}
