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
/// The repositories of submodules kept in `.git/modules` get the same
/// checks, and so does `.gitmodules`, which libgit2 reads as configuration.
/// Submodules in the working folder are checked by [`check_nested_repo`].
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
    check_repo_files(root, &git, &|v| worktree_is(&git, v, root, true))?;
    check_modules(root, &git.join("modules"))?;
    let gitmodules = root.join(".gitmodules");
    match std::fs::symlink_metadata(&gitmodules) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(refused(".gitmodules is a symbolic link"));
        }
        Ok(m) if m.is_file() => {
            let text = std::fs::read(&gitmodules).map_err(|e| GitError::io(&gitmodules, e))?;
            check_gitmodules_text(&text)?;
        }
        _ => {}
    }
    Ok(())
}

/// `.gitmodules` (from the working folder, the index or a commit): it may
/// not include other files. Its other settings name submodule paths and
/// addresses, which the app never uses to fetch.
pub(crate) fn check_gitmodules_text(text: &[u8]) -> GitResult<()> {
    check_config_text(".gitmodules", text, &|_| false)
}

/// The checks of [`check_git_dir`] on one repository folder `git` (the
/// project's `.git`, a submodule's `.git` or a folder in `.git/modules`).
/// `worktree_ok` says which `core.worktree` values are acceptable.
fn check_repo_files(root: &Path, git: &Path, worktree_ok: &dyn Fn(&str) -> bool) -> GitResult<()> {
    let shown = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .display()
            .to_string()
            .replace('\\', "/")
    };
    // Every entry directly in the folder, everything under `refs` and
    // `logs`, and the folders directly in `objects`.
    let mut stack: Vec<(PathBuf, bool)> = vec![(git.to_path_buf(), false)];
    while let Some((dir, recurse)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| GitError::io(&dir, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| GitError::io(&dir, e))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| GitError::io(&path, e))?;
            if kind.is_symlink() {
                return Err(refused(&format!("{} is a symbolic link", shown(&path))));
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
        return Err(refused(&format!(
            "{} has a commondir file, which makes Git use another repository's files",
            shown(git)
        )));
    }
    let alternates = git.join("objects").join("info").join("alternates");
    if let Ok(text) = std::fs::read(&alternates)
        && text.iter().any(|b| !b.is_ascii_whitespace())
    {
        return Err(refused(&format!(
            "it borrows objects from another repository ({})",
            shown(&alternates)
        )));
    }
    for name in ["config", "config.worktree"] {
        let file = git.join(name);
        match std::fs::read(&file) {
            Ok(text) => check_config_text(&shown(&file), &text, worktree_ok)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(GitError::io(&file, e)),
        }
    }
    Ok(())
}

/// The repositories of submodules that Git keeps in `.git/modules/<name>`
/// (names may hold `/`). A folder with a `HEAD` file is a repository; its
/// working folder must be inside the project.
fn check_modules(root: &Path, dir: &Path) -> GitResult<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(refused(&format!(
                "{} is a symbolic link",
                dir.strip_prefix(root).unwrap_or(dir).display()
            )));
        }
        Ok(m) if m.is_dir() => {}
        _ => return Ok(()),
    }
    let entries = std::fs::read_dir(dir).map_err(|e| GitError::io(dir, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| GitError::io(dir, e))?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| GitError::io(&path, e))?;
        if kind.is_symlink() {
            return Err(refused(&format!(
                "{} is a symbolic link",
                path.strip_prefix(root).unwrap_or(&path).display()
            )));
        }
        if !kind.is_dir() {
            continue;
        }
        if std::fs::symlink_metadata(path.join("HEAD")).is_ok() {
            check_repo_files(root, &path, &|v| worktree_is(&path, v, root, false))?;
            check_modules(root, &path.join("modules"))?;
        } else {
            check_modules(root, &path)?;
        }
    }
    Ok(())
}

/// A submodule (or any repository) at `rel` in the working folder, which
/// libgit2 opens for status, diffs and checkouts when the index or a commit
/// has a gitlink there. Its `.git` is a folder that gets the checks of
/// [`check_git_dir`], or a `.git` file that points into the project's
/// `.git/modules`. A symbolic link on the way, or at `.git`, is refused.
/// Nothing at `rel` is fine.
pub(crate) fn check_nested_repo(root: &Path, rel: &Path) -> GitResult<()> {
    let shown = rel.display().to_string().replace('\\', "/");
    let mut cur = root.to_path_buf();
    for c in rel.components() {
        let std::path::Component::Normal(name) = c else {
            return Err(refused(&format!(
                "{shown} is not a path inside the project"
            )));
        };
        cur.push(name);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(refused(&format!(
                    "the submodule at {shown} is reached through a symbolic link"
                )));
            }
            Ok(m) if m.is_dir() => {}
            _ => return Ok(()),
        }
    }
    let here = root.join(rel);
    let git = here.join(".git");
    let Ok(meta) = std::fs::symlink_metadata(&git) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() {
        return Err(refused(&format!("{shown}/.git is a symbolic link")));
    }
    if meta.is_dir() {
        check_repo_files(root, &git, &|v| worktree_is(&git, v, &here, true))?;
        return check_modules(root, &git.join("modules"));
    }
    if !meta.is_file() {
        return Ok(());
    }
    let text = std::fs::read(&git).map_err(|e| GitError::io(&git, e))?;
    let text = String::from_utf8_lossy(&text);
    let modules = root.join(".git").join("modules");
    let target = text
        .trim()
        .strip_prefix("gitdir:")
        .map(str::trim)
        .filter(|v| plain_relative(v))
        .and_then(|v| lexical(&here.join(v)));
    match (target, lexical(&modules)) {
        (Some(t), Some(m)) if t.starts_with(&m) && t != m => {
            // Checked with `.git/modules` by `check_git_dir`; checked here
            // again with the stricter working-folder rule.
            if t.is_dir() {
                check_repo_files(root, &t, &|v| worktree_is(&t, v, &here, true))?;
            }
            Ok(())
        }
        _ => Err(refused(&format!(
            "{shown}/.git points to a repository outside the project's .git/modules folder"
        ))),
    }
}

/// A relative path made of plain names, `.` and `..`, written with `/`
/// (as Git writes them on every platform): no drive, root, `~`, `\`,
/// quote or comment character.
fn plain_relative(v: &str) -> bool {
    !v.is_empty()
        && !v.starts_with('/')
        && !v.starts_with('~')
        && !v
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '"' | ';' | '#'))
}

/// `path` with `.` and `..` worked out as text (no file system access);
/// `None` when `..` would go above the start.
fn lexical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    let mut depth = 0usize;
    for c in path.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c),
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::Normal(n) => {
                out.push(n);
                depth += 1;
            }
        }
    }
    Some(out)
}

/// Whether `core.worktree = value` in the repository folder `git` names
/// `folder` (or, unless `exact`, a folder inside it), worked out as text so
/// that nothing is looked up first. Network and device paths never are.
fn worktree_is(git: &Path, value: &str, folder: &Path, exact: bool) -> bool {
    if crate::repo::is_network_or_device_path(value) {
        return false;
    }
    let p = Path::new(value);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else if plain_relative(value) {
        git.join(p)
    } else {
        return false;
    };
    match (lexical(&joined), lexical(folder)) {
        (Some(a), Some(f)) => {
            if exact {
                a == f
            } else {
                a.starts_with(&f)
            }
        }
        _ => false,
    }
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
/// `[includeIf]`), sets one of [`PATH_KEYS`], or sets `core.worktree` to a
/// value `worktree_ok` does not accept (libgit2 resolves that path while it
/// opens the repository). The text is read line by line, more strictly than
/// Git does: a line that only looks like one of these (in a continued value,
/// say) is refused too, never the other way round.
pub(crate) fn check_config_text(
    name: &str,
    text: &[u8],
    worktree_ok: &dyn Fn(&str) -> bool,
) -> GitResult<()> {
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
        if section != "core" {
            continue;
        }
        if let Some((_, shown)) = PATH_KEYS.iter().find(|(k, _)| *k == key) {
            return Err(refused(&format!(
                "{name} sets {shown}, which names a file outside the project"
            )));
        }
        if key == "worktree" {
            let value = rest[key.len()..]
                .trim_start()
                .strip_prefix('=')
                .map(str::trim)
                .filter(|v| !v.is_empty() && !v.chars().any(|c| matches!(c, '"' | ';' | '#')));
            if !value.is_some_and(worktree_ok) {
                return Err(refused(&format!(
                    "{name} sets core.worktree to a folder that is not the project folder"
                )));
            }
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
        check_config_text("config", t.as_bytes(), &|v| v == "..").is_ok()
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
