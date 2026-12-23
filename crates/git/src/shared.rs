//! Checks for repositories that arrive through a shared or synced folder,
//! whose `.git` folder someone else wrote (security review 2026-12-22: F35,
//! C104). They run before libgit2 opens the repository, because opening it
//! already follows what the configuration names.

use std::path::{Path, PathBuf};

use crate::error::{GitError, GitResult};

fn refused(what: &str) -> GitError {
    GitError::Invalid(format!(
        "this repository is not opened: {what}. A project shared by someone else could use this \
         to make Git read or write files outside the project; remove it with Git outside \
         handuFORGE if it is yours"
    ))
}

/// Refuse a `.git` folder that holds symbolic links where libgit2 writes
/// (it follows them when it appends to reflogs and creates refs, objects and
/// lock files), that points to another repository's files (`commondir`,
/// `objects/info/alternates`), or whose configuration names files elsewhere
/// (see [`check_config_text`]). `root/.git` itself must be a real folder.
pub(crate) fn check_git_dir(root: &Path) -> GitResult<()> {
    let git = root.join(".git");
    let meta = match std::fs::symlink_metadata(&git) {
        Ok(m) => m,
        Err(_) => return Err(GitError::NotARepository),
    };
    if meta.file_type().is_symlink() {
        return Err(refused("its .git folder is a symbolic link"));
    }
    if !meta.is_dir() {
        return Err(GitError::NotARepository);
    }
    // Every entry directly in `.git`, everything under `refs` and `logs`,
    // and the folders directly in `objects`.
    let mut stack: Vec<(PathBuf, bool)> = vec![(git.clone(), false)];
    while let Some((dir, recurse)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| GitError::io(&dir, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| GitError::io(&dir, e))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| GitError::io(&path, e))?;
            let rel = path.strip_prefix(root).unwrap_or(&path);
            if kind.is_symlink() {
                return Err(refused(&format!(
                    "{} is a symbolic link",
                    rel.display().to_string().replace('\\', "/")
                )));
            }
            if !kind.is_dir() {
                continue;
            }
            let top = dir == git;
            let name = entry.file_name();
            if recurse || (top && (name == "refs" || name == "logs")) {
                stack.push((path, true));
            } else if top && name == "objects" {
                stack.push((path, false));
            }
        }
    }
    if std::fs::symlink_metadata(git.join("commondir")).is_ok() {
        return Err(refused(
            "its .git folder has a commondir file, which makes Git use another repository's files",
        ));
    }
    let alternates = git.join("objects").join("info").join("alternates");
    if let Ok(text) = std::fs::read(&alternates)
        && text.iter().any(|b| !b.is_ascii_whitespace())
    {
        return Err(refused(
            "it borrows objects from another repository (objects/info/alternates)",
        ));
    }
    for name in ["config", "config.worktree"] {
        let file = git.join(name);
        match std::fs::read(&file) {
            Ok(text) => check_config_text(&format!(".git/{name}"), &text)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(GitError::io(&file, e)),
        }
    }
    Ok(())
}

/// Settings in a repository's own configuration that make libgit2 read a
/// file the setting names: an absolute path, which may be anywhere or (on
/// Windows) a network share that receives the person's sign-in hash.
const PATH_KEYS: &[(&str, &str)] = &[
    ("excludesfile", "core.excludesFile"),
    ("attributesfile", "core.attributesFile"),
    ("hookspath", "core.hooksPath"),
];

/// Refuse a configuration file that includes other files (`[include]`,
/// `[includeIf]`) or sets one of [`PATH_KEYS`]. The text is read line by
/// line, more strictly than Git does: a line that only looks like one of
/// these (in a continued value, say) is refused too, never the other way
/// round.
pub(crate) fn check_config_text(name: &str, text: &[u8]) -> GitResult<()> {
    let text = String::from_utf8_lossy(text);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut section = String::new();
    for line in text.lines() {
        let mut rest = line.trim_start();
        if let Some(header) = rest.strip_prefix('[') {
            let header = header.trim_start();
            let base: String = header
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                .collect::<String>()
                .to_ascii_lowercase();
            if base == "include" || base == "includeif" {
                return Err(refused(&format!(
                    "{name} includes other configuration files ([include] or [includeIf])"
                )));
            }
            section = base;
            // A setting may follow the header on the same line.
            rest = after_header(header);
        }
        let key: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect::<String>()
            .to_ascii_lowercase();
        if section == "core"
            && let Some((_, shown)) = PATH_KEYS.iter().find(|(k, _)| *k == key)
        {
            return Err(refused(&format!(
                "{name} sets {shown}, which names a file outside the project"
            )));
        }
    }
    Ok(())
}

/// What follows the `]` that closes a section header (outside quotes).
fn after_header(header: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in header.char_indices() {
        if escaped {
            escaped = false;
        } else if quoted && c == '\\' {
            escaped = true;
        } else if c == '"' {
            quoted = !quoted;
        } else if c == ']' && !quoted {
            return header[i + 1..].trim_start();
        }
    }
    ""
}

/// A symbolic link at `rel` (relative to the working folder) for error
/// messages.
pub(crate) fn link_error(rel: &Path, what: &str) -> GitError {
    GitError::Invalid(format!(
        "\"{}\" is a symbolic link in the project folder that Git does not track; {what} could \
         write or read outside the project through it, so it was stopped. Remove the link first",
        rel.display().to_string().replace('\\', "/")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(t: &str) -> bool {
        check_config_text("config", t.as_bytes()).is_ok()
    }

    #[test]
    fn configuration_that_names_files_elsewhere_is_refused() {
        for t in [
            "[include]\npath=/x",
            "[Include]\n",
            "  [ includeIf \"gitdir:/x/\" ]\npath = /y",
            "[includeif.x]\n",
            "[core]\nexcludesFile = /x",
            "[core]\n\tbare = false\n\tEXCLUDESFILE=//h/s",
            "[core \"x\"] attributesfile = a",
            "[core] hooksPath = \\\\h\\s",
            "[remote \"a]b\"] url = x\n[core]excludesfile=y",
            "\u{feff}[include]",
        ] {
            assert!(!ok(t), "{t}");
        }
        for t in [
            "[core]\n\tbare = false\n\trepositoryformatversion = 0",
            "[branch \"include\"]\n\tremote = origin",
            "[alias]\n\tx = \"[include]\"",
            "# [include]\n; [core] excludesFile = x",
            "[user]\n\texcludesfile = not core",
            "[remote \"origin\"]\n\turl = /srv/r.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*",
        ] {
            assert!(ok(t), "{t}");
        }
        assert_eq!(after_header("core] x=1"), "x=1");
        assert_eq!(after_header("remote \"a\\\"]\"] y"), "y");
        assert_eq!(after_header("unclosed"), "");
    }
}
