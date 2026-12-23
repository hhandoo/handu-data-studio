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
    // The whole folder, `.git/modules` included, before anything in it is
    // read.
    check_tree(root, &git)?;
    check_repo_files(root, &git, &|v| worktree_is(root, &git, v, root, true))?;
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
        Ok(_) => return Err(refused(".gitmodules is not a regular file")),
        Err(_) => {}
    }
    Ok(())
}

/// `.gitmodules` (from the working folder, the index or a commit): it may
/// not include other files. Its other settings name submodule paths and
/// addresses, which the app never uses to fetch.
pub(crate) fn check_gitmodules_text(text: &[u8]) -> GitResult<()> {
    check_config_text(
        ".gitmodules",
        text,
        &ConfigRules {
            worktree_ok: &|_| false,
            file_ok: &|_| false,
        },
    )
}

fn shown_in(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .display()
        .to_string()
        .replace('\\', "/")
}

/// Every entry under the Git folder `git`, looked at with `lstat` only
/// (nothing is read and no link is followed): a symbolic link (or, on
/// Windows, a junction) anywhere is refused, because libgit2 reads and
/// writes files all over a Git folder (`info/exclude`, packs, loose objects,
/// reflogs, a submodule's repository in `modules`) and would follow it
/// (links to hook scripts in `hooks` are the exception, see
/// [`is_hook_link`]), and
/// so is anything that is neither a regular file nor a folder: a FIFO or
/// device where Git expects a file blocks the reader for ever. The one
/// exception is the socket of Git's file system monitor, which nothing
/// reads as a file.
fn check_tree(root: &Path, git: &Path) -> GitResult<()> {
    let mut stack = vec![git.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|e| GitError::io(&dir, e))?;
        for entry in entries {
            let entry = entry.map_err(|e| GitError::io(&dir, e))?;
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| GitError::io(&path, e))?;
            if kind.is_symlink() {
                if is_hook_link(&dir) {
                    continue;
                }
                return Err(refused(&format!(
                    "{} is a symbolic link",
                    shown_in(root, &path)
                )));
            }
            if kind.is_dir() {
                stack.push(path);
            } else if !kind.is_file() && !is_monitor_socket(&kind, &entry.file_name()) {
                return Err(refused(&format!(
                    "{} is not a regular file or folder",
                    shown_in(root, &path)
                )));
            }
        }
    }
    Ok(())
}

/// Whether `dir` is the `hooks` folder of a Git folder (one with a regular
/// `HEAD` file). People link hooks to scripts kept in the project; libgit2
/// never reads, writes or runs anything there, and the app runs no hooks.
/// The link is not followed, and a `.git` file, `core.worktree` or ignore
/// file that points through it is refused by [`walk_inside`].
fn is_hook_link(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n == "hooks")
        && dir
            .parent()
            .and_then(|g| std::fs::symlink_metadata(g.join("HEAD")).ok())
            .is_some_and(|m| m.is_file())
}

/// `fsmonitor--daemon.ipc`, the socket `git fsmonitor--daemon` keeps in a
/// Git folder on macOS and Linux.
#[cfg(unix)]
fn is_monitor_socket(kind: &std::fs::FileType, name: &std::ffi::OsStr) -> bool {
    use std::os::unix::fs::FileTypeExt;
    kind.is_socket() && name == "fsmonitor--daemon.ipc"
}

#[cfg(not(unix))]
fn is_monitor_socket(_kind: &std::fs::FileType, _name: &std::ffi::OsStr) -> bool {
    false
}

/// The checks of [`check_git_dir`] on one repository folder `git` (the
/// project's `.git`, a submodule's `.git` or a folder in `.git/modules`),
/// once [`check_tree`] has found only regular files and folders in it.
/// `worktree_ok` says which `core.worktree` values are acceptable.
fn check_repo_files(root: &Path, git: &Path, worktree_ok: &dyn Fn(&str) -> bool) -> GitResult<()> {
    let shown = |p: &Path| shown_in(root, p);
    // libgit2 tries `<folder>/.git` before the folder itself when it opens
    // a submodule's repository: a repository hidden there would escape the
    // checks below. A real Git folder never holds a `.git`.
    if std::fs::symlink_metadata(git.join(".git")).is_ok() {
        return Err(refused(&format!(
            "{} holds a .git of its own, which Git would use instead",
            shown(git)
        )));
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
            Ok(text) => check_config_text(
                &shown(&file),
                &text,
                &ConfigRules {
                    worktree_ok,
                    file_ok: &|v| file_inside(root, v),
                },
            )?,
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
            check_repo_files(root, &path, &|v| worktree_is(root, &path, v, root, false))?;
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
        check_tree(root, &git)?;
        check_repo_files(root, &git, &|v| worktree_is(root, &git, v, &here, true))?;
        return check_modules(root, &git.join("modules"));
    }
    if !meta.is_file() {
        return Err(refused(&format!(
            "{shown}/.git is not a regular file or folder"
        )));
    }
    let text = std::fs::read(&git).map_err(|e| GitError::io(&git, e))?;
    let text = String::from_utf8_lossy(&text);
    let modules = root.join(".git").join("modules");
    let outside = || {
        refused(&format!(
            "{shown}/.git points to a repository outside the project's .git/modules folder"
        ))
    };
    let target = text
        .trim()
        .strip_prefix("gitdir:")
        .map(str::trim)
        .and_then(|v| resolve_relative(&here, root, v));
    let (Some(t), Some(m)) = (target, lexical(&modules)) else {
        return Err(outside());
    };
    if !t.starts_with(&m) || t == m {
        return Err(outside());
    }
    // `.git/modules` was walked by `check_git_dir`, but this runs later
    // (for status, diffs and checkouts): look again, with `lstat` only, at
    // every folder on the way and at the whole target.
    match walk_inside(root, &t) {
        Walk::Link => Err(refused(&format!(
            "{shown}/.git points through a symbolic link"
        ))),
        Walk::NotFolder => Err(refused(&format!(
            "{shown}/.git points to something that is not a repository folder"
        ))),
        Walk::Missing => Ok(()),
        Walk::Found(m) if m.is_dir() => {
            check_tree(root, &t)?;
            check_repo_files(root, &t, &|v| worktree_is(root, &t, v, &here, true))
        }
        Walk::Found(_) => Err(refused(&format!(
            "{shown}/.git points to something that is not a repository folder"
        ))),
    }
}

/// What [`walk_inside`] found.
enum Walk {
    /// A symbolic link on the way or at the end.
    Link,
    /// Something on the way that is not a folder.
    NotFolder,
    /// Nothing at the end, or on the way.
    Missing,
    /// The entry at the end (not a link).
    Found(std::fs::Metadata),
}

/// Look at every component from `root` down to `path` (which must be
/// inside `root`, worked out as text) with `lstat` only, never following a
/// link.
fn walk_inside(root: &Path, path: &Path) -> Walk {
    let (Some(root), Some(path)) = (lexical(root), lexical(path)) else {
        return Walk::Link;
    };
    let Ok(rel) = path.strip_prefix(&root) else {
        return Walk::Link;
    };
    let mut cur = root.clone();
    let mut last = None;
    let count = rel.components().count();
    for (i, c) in rel.components().enumerate() {
        cur.push(c);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => return Walk::Link,
            Ok(m) if i + 1 < count && !m.is_dir() => return Walk::NotFolder,
            Ok(m) => last = Some(m),
            Err(_) => return Walk::Missing,
        }
    }
    match last {
        Some(m) => Walk::Found(m),
        // `path` is `root` itself, which the person chose.
        None => match std::fs::metadata(&cur) {
            Ok(m) => Walk::Found(m),
            Err(_) => Walk::Missing,
        },
    }
}

/// A relative `value` (as Git writes in a `.git` file or `core.worktree`)
/// joined to `base`: `..` only at the start and no further up than `root`,
/// then plain names. A `..` after a name would be resolved by the system
/// through whatever that name is (a link to elsewhere), not as text.
fn resolve_relative(base: &Path, root: &Path, value: &str) -> Option<PathBuf> {
    use std::path::Component;
    if !plain_relative(value) {
        return None;
    }
    let (Some(base), Some(root)) = (lexical(base), lexical(root)) else {
        return None;
    };
    let depth = base.strip_prefix(&root).ok()?.components().count();
    let mut ups = 0usize;
    let mut named = false;
    for c in Path::new(value).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if !named => ups += 1,
            Component::Normal(_) => named = true,
            _ => return None,
        }
    }
    if ups > depth {
        return None;
    }
    lexical(&base.join(value))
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
/// that nothing is looked up first; a relative value may climb with `..`
/// only at its start and no higher than the project folder `root`. Then the
/// folders from `folder` down to the named one are looked at with `lstat`,
/// and a symbolic link among them is refused. Network and device paths
/// never are accepted.
fn worktree_is(root: &Path, git: &Path, value: &str, folder: &Path, exact: bool) -> bool {
    if crate::repo::is_network_or_device_path(value) {
        return false;
    }
    let p = Path::new(value);
    let joined = if p.is_absolute() {
        if p.components().any(|c| c == std::path::Component::ParentDir) {
            return false;
        }
        lexical(p)
    } else {
        // `..` may climb from `git` up to the project folder, not past it.
        resolve_relative(git, root, value)
    };
    let (Some(a), Some(f)) = (joined, lexical(folder)) else {
        return false;
    };
    let fits = if exact { a == f } else { a.starts_with(&f) };
    // No symbolic link between the folder and the working folder named.
    fits && !matches!(walk_inside(&f, &a), Walk::Link | Walk::NotFolder)
}

/// Settings in a repository's own configuration that make libgit2 read a
/// file the setting names. libgit2 uses the value as it is: an absolute path
/// may be anywhere or (on Windows) a network share that receives the
/// person's sign-in hash, and a relative one is relative to the app's own
/// working folder, not the project. Only an absolute path inside the project
/// is accepted (see [`file_inside`]). `core.hooksPath` is not here: libgit2
/// never reads it, and hook tools such as husky set it in people's own
/// repositories.
const PATH_KEYS: &[(&str, &str)] = &[
    ("excludesfile", "core.excludesFile"),
    ("attributesfile", "core.attributesFile"),
];

/// Whether `value` (of `core.excludesFile` or `core.attributesFile`) is an
/// absolute path inside `root`, worked out as text, with no symbolic link
/// between `root` and the file. Network and device paths never are.
pub(crate) fn file_inside(root: &Path, value: &str) -> bool {
    if crate::repo::is_network_or_device_path(value) || value.contains('\\') {
        return false;
    }
    let p = Path::new(value);
    // A `..` would be resolved by the system through whatever comes before
    // it, not as text.
    if !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir) {
        return false;
    }
    let (Some(file), Some(root)) = (lexical(p), lexical(root)) else {
        return false;
    };
    let Ok(rel) = file.strip_prefix(&root) else {
        return false;
    };
    if rel.as_os_str().is_empty() {
        return false;
    }
    match walk_inside(&root, &file) {
        Walk::Missing => true,
        Walk::Found(m) => m.is_file(),
        Walk::Link | Walk::NotFolder => false,
    }
}

/// Which values of the checked `core` settings a configuration may hold.
pub(crate) struct ConfigRules<'a> {
    /// `core.worktree` (libgit2 resolves it while it opens the repository).
    pub worktree_ok: &'a dyn Fn(&str) -> bool,
    /// `core.excludesFile` and `core.attributesFile`.
    pub file_ok: &'a dyn Fn(&str) -> bool,
}

/// Git's white space (`git__isspace`).
fn git_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

/// libgit2's `strip_comments`: `line` up to a `;` or `#` that is outside
/// quotes and not escaped, without trailing white space, and the number of
/// quotes counted (starting from `in_quotes`) the way libgit2 counts them.
fn strip_comments(line: &str, in_quotes: usize) -> (&str, usize) {
    let mut quotes = in_quotes;
    let mut backslashes = 0usize;
    let mut prev: Option<char> = None;
    let mut end = line.len();
    for (i, c) in line.char_indices() {
        if c == '"' && prev != Some('\\') {
            quotes += 1;
        }
        if matches!(c, ';' | '#') && quotes.is_multiple_of(2) && backslashes.is_multiple_of(2) {
            end = i;
            break;
        }
        if c == '\\' {
            backslashes += 1;
        } else {
            backslashes = 0;
        }
        prev = Some(c);
    }
    (line[..end].trim_end_matches(git_space), quotes)
}

/// Whether libgit2 continues a value that ends with `stripped` on the next
/// line: it ends with an odd number of backslashes.
fn continues(stripped: &str) -> bool {
    stripped.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1
}

/// Refuse a configuration file that includes other files (`[include]`,
/// `[includeIf]`), or sets `core.worktree`, `core.excludesFile` or
/// `core.attributesFile` to a value that `rules` does not accept.
///
/// The text is read as libgit2 1.9 reads it, including a value continued on
/// the next line by a trailing backslash (the next line is then part of the
/// value, even when it looks like a section header) and several headers or
/// a setting on one line. Where a reading could differ, the check is the
/// stricter one: once any value may continue onto the next line, every line
/// after it is also read as if it stood on its own, and a checked key on it
/// is checked whatever section it seems to be in. A file with a NUL byte
/// (libgit2 stops reading the line there) is refused.
pub(crate) fn check_config_text(name: &str, text: &[u8], rules: &ConfigRules<'_>) -> GitResult<()> {
    if text.contains(&0) {
        return Err(refused(&format!("{name} contains a NUL byte")));
    }
    let text = String::from_utf8_lossy(text);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut section = String::new();
    // Some(quotes) while libgit2 reads a continued value.
    let mut continued: Option<usize> = None;
    // Once set, keys are checked in every section and on continued lines.
    let mut strict = false;
    for line in text.lines() {
        if let Some(quotes) = continued {
            let (stripped, quotes) = strip_comments(line, quotes);
            if !stripped.is_empty() {
                continued = continues(stripped).then_some(quotes % 2);
            } else {
                continued = Some(quotes % 2);
            }
            // The same line read on its own, without changing the section.
            let mut ignored = section.clone();
            check_line(name, line, &mut ignored, true, rules)?;
        } else if let Some(quotes) = check_line(name, line, &mut section, strict, rules)? {
            continued = Some(quotes);
            strict = true;
        }
    }
    Ok(())
}

/// One line that starts a new statement for libgit2: any number of section
/// headers, then a comment, a setting or nothing. Returns `Some(quotes)` when
/// the setting's value continues on the next line.
fn check_line(
    name: &str,
    line: &str,
    section: &mut String,
    strict: bool,
    rules: &ConfigRules<'_>,
) -> GitResult<Option<usize>> {
    let mut rest = line;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with([';', '#']) {
            return Ok(None);
        }
        let Some(header) = rest.strip_prefix('[') else {
            break;
        };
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
        *section = base;
        rest = after_header(header);
    }
    // A setting: a name, then nothing or `=` and a value.
    let (stripped, quotes) = strip_comments(rest, 0);
    let more = continues(stripped).then_some(quotes % 2);
    let key: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect::<String>()
        .to_ascii_lowercase();
    if section != "core" && !strict {
        return Ok(more);
    }
    let value = || {
        rest[key.len()..]
            .trim_start()
            .strip_prefix('=')
            .map(|v| v.trim_matches(git_space))
            .filter(|v| {
                more.is_none() && !v.is_empty() && !v.chars().any(|c| matches!(c, '"' | ';' | '#'))
            })
    };
    if let Some((_, shown)) = PATH_KEYS.iter().find(|(k, _)| *k == key)
        && !value().is_some_and(rules.file_ok)
    {
        return Err(refused(&format!(
            "{name} sets {shown} to a file that is not inside the project (only an absolute \
             path inside the project folder is accepted)"
        )));
    }
    if key == "worktree" && !value().is_some_and(rules.worktree_ok) {
        return Err(refused(&format!(
            "{name} sets core.worktree to a folder that is not the project folder"
        )));
    }
    Ok(more)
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
        let rules = ConfigRules {
            worktree_ok: &|v| v == "..",
            file_ok: &|v| v == "/p/ignore",
        };
        check_config_text("config", t.as_bytes(), &rules).is_ok()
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
            "[core]\n\tfoo = a\\\n[alias]\n\texcludesFile = /x",
            "[core]\n\tfoo = \"a ; \\\n[alias] b\"\n\tattributesFile = /x",
            "[core]\n\tfoo = a \\ ; c\n[alias]\n\texcludesFile = /x",
            "[core]\n\tfoo = a\\\n\n# c\n[alias]\n\texcludesFile = /x",
            "[alias]\n\tx = a\\\n[include]\n",
            "[alias] [core] excludesFile = /x",
            "[core]\n\tworktree = ..\\\n/x",
            "[core]\n\texcludesFile = /p/ignore\\\n2",
            "[core]\n\texcludesFile = \"/p/ignore\"",
            "[core]\n\texcludesFile = ignore",
            "[core]\n\tbare = false\0\n[core]excludesfile=/x",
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
            "[core]\n\thooksPath = .husky",
            "[core] hooksPath = \\\\h\\s",
            "[core]\n\texcludesFile = /p/ignore\n\tattributesfile=/p/ignore ",
            "[alias]\n\tlg = log \\\n\t\t--oneline\n[user]\n\tname = A",
            "[core]\n\tfoo = a\\\\\n[alias]\n\texcludesFile = /x",
            "[remote \"origin\"]\n\turl = /srv/r.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*",
        ] {
            assert!(ok(t), "{t}");
        }
        assert_eq!(after_header("core] x=1"), "x=1");
        assert_eq!(after_header("remote \"a\\\"]\"] y"), "y");
        assert_eq!(after_header("unclosed"), "");
    }
}
