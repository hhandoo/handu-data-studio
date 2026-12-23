# Source control (`hds-git`)

A project folder can be put under Git version control from the Source Control workspace (Ctrl+7). The engine is the `hds-git` crate over vendored libgit2. The bridge API is `crates/bridge/src/api/git.rs`; the UI is `apps/desktop/lib/src/source_control/`. Decision record: [ADR-0023](../adr/0023-source-control-with-git.md).

## What is versioned

The repository is the project folder itself (`<name>.hdw/`). `init` writes this `.gitignore` when the folder has none (its comments are shortened here):

```
history/            # the project's local file history (deleted files, old versions)
.history/
backups/
*.tmp
metadata.sqlite     # the project database: local state, rebuilt from the files
metadata.sqlite-wal
metadata.sqlite-shm
.env
.env.*
!.env.example
*.key
*.p12
*.pfx
```

What gets versioned:

- the project manifest;
- models (`models/*.json`);
- recipes, pipelines, queries and notebooks.

Credentials are never in the project (connections are named by profile id), so cloning a project needs the person to set up their own connections.

## Operations

| Area | What it does | Safeguards |
| --- | --- | --- |
| Status | Staged, unstaged and conflicted files; branch, upstream, ahead/behind; merge state | — |
| Stage / unstage | Index updates, including deletions | — |
| Discard | Restores tracked files from the index | UI confirmation; untracked files are refused, never deleted |
| Commit | Commits the index; finishes a merge (two parents) | Needs a name and email; refuses an empty commit and unresolved conflicts; secret scanner |
| History | Paged log, a commit's files, a file's diff in a commit | — |
| Branches | Create (optionally from a revision), switch, delete | Switching never overwrites uncommitted changes; deleting an unmerged branch needs `force` (not offered in the UI) |
| Merge | Fast-forward, merge commit, or stop with conflicts | Requires no uncommitted changes to tracked files |
| Conflicts | Ancestor/ours/theirs text; resolve with ours, theirs, or the edited file | Marking the edited file resolved is refused while conflict markers remain |
| Abort merge | Hard reset to HEAD and clear the merge state | UI confirmation |
| Stashes | Save (with new files), list, apply, pop, drop | Drop asks first |
| Remotes | Add/remove; folder paths or `https://` | `http://`, SSH and passwords in URLs are refused |
| Fetch / pull | `+refs/heads/*:refs/remotes/<remote>/*` with prune, no tags; pull merges the upstream | Network only for HTTPS, through the policy |
| Push | The current branch, after the review dialog | Non-fast-forward refused ("pull first"); scanner on every file the commits change |
| Clone | Into a new folder, then opened as a project if it is one | — |

## Diffs

- Text: Patience line diff with three lines of context, shown as hunks with old and new line numbers.
- Notebooks (`.ipynb`):
  - cells are matched by id when every cell has one, otherwise by type and source;
  - each cell is shown as added, removed, modified or unchanged, with line hunks of its source;
  - outputs that changed are flagged rather than diffed, and notebook metadata changes are flagged;
  - a notebook that is not valid JSON falls back to a text diff.
- Binary files (a NUL byte in the first 8 KB) and files over 2 MB are summarised by size.

## Secret scanner

The scanner runs on the staged files before a commit, and on the files each commit a push would send adds or changes (each commit, not only the end result: a secret added in one commit and removed in the next is still pushed). Names are compared in lower case. Files over 5 MB are reported as not scanned, binary files are skipped, and UTF-16 text with a byte-order mark is read as text.

| Rule | Kind | Blocks |
| --- | --- | --- |
| `credential-vault` | file name: `credentials.vault.json`, `.git-credentials` | yes |
| `env-file` | `.env`, `.env.*` (not `.example`, `.sample`, `.template`) | yes |
| `private-key-file` | `id_rsa`, `id_ed25519`…, `*.key`, `.p12`, `.pfx`, `.jks`, `.keystore`, `.kdbx` | yes |
| `password-file` | `.netrc`, `.pgpass`, `.my.cnf` | yes |
| `project-database` | `metadata.sqlite`, `metadata.sqlite-wal`, `-shm` and backups: this computer's history and approvals | yes |
| `private-key` | `-----BEGIN … PRIVATE KEY-----` | yes |
| `aws-access-key`, `github-token`, `slack-token`, `google-api-key`, `stripe-key` | known token formats | yes |
| `url-with-password` | `scheme://user:password@host` | warning |
| `assigned-secret` | `password = "…"`, `api_key: …` and similar | warning |

Findings report the file, the line and the rule, never the matched text. Blocking findings cannot be overridden from the UI; the person removes the file from the commit (and adds it to `.gitignore`). Warnings need an explicit "Commit Anyway", or the tick box in the push review.

## Network and tokens

- libgit2 has no TLS or SSH backend in this build. See [network-policy.md](network-policy.md#git) for how HTTPS works through the app's own transport.
- Tokens:
  - are kept per host in the OS vault or the encrypted credential file;
  - are sent as HTTP basic auth (user `x-access-token` unless the URL names one);
  - are sent only to the host they were saved for: the token is chosen by the address of the operation (the push address for a push), and the transport refuses any request to another host while a token is set, whatever `pushurl`, `insteadOf` or `pushInsteadOf` in the repository's configuration say. Redirects never carry it;
  - are never returned to the UI or logged.
- **GitHub sign-in** ([ADR-0050](../adr/0050-github-sign-in-device-flow.md)). On a github.com remote, **Sign In with GitHub** runs the OAuth device flow (`hds_git::device`): the person enters a short code on GitHub's page, while the app polls at GitHub's interval. The token is then saved for `github.com` like a pasted one. This is offered only in builds with a client id (`HDS_GITHUB_OAUTH_CLIENT_ID`), is refused in offline mode, and the device code and token never leave the Rust process except into the vault.
- The push review shows the address the push goes to (`pushurl`, after rewriting), not the fetch address.
- Remotes are `https://` addresses or folders on this computer. `git://` (plain TCP), SSH, `http://` and network shares (`\\server\share`, `//server/share`, `file://server/…`) are refused, also when they come from a cloned repository's configuration: the transports for `git`, `ssh`, `git+ssh` and `ssh+git` are replaced by refusals, since libgit2's own `git://` transport would not ask the network policy. An `https://` address with a password in it is refused.
- A repository opens only if `.git` is a folder in the project folder and its working folder is the project folder: `core.worktree`, or a `.git` file pointing elsewhere, could otherwise make a checkout write outside the project. Exactly `.git` is opened: if it is not a complete repository, the project folder itself is never tried as the Git folder in its place (libgit2 otherwise would, reading `HEAD`, `config` and `logs` from the project folder, out of reach of the checks below). A Git folder (the project's or a submodule's) that holds a `.git` of its own is refused, because libgit2 opens a submodule's `sub/.git/.git` before `sub/.git`.
- A project folder can arrive through a shared or synced folder, with a `.git` and working folder written by someone else (security review 2026-12-22). Before libgit2 reads it, the repository is refused (with a message naming the reason) if `.git` is a symbolic link or holds one anywhere (including `info/`, `objects/`, `hooks/` and the submodule repositories in `.git/modules`: libgit2 reads and writes files all over the Git folder and follows links; there is no exception for `hooks/`, because a shared `HEAD` or other symbolic ref can name `hooks/<name>` or `refs/heads/hooks/<name>` as its branch and libgit2 would then write the commit id through the link: keep hook scripts in the project and set `core.hooksPath` instead), if anything in it is neither a regular file nor a folder (a FIFO or device would make the Source Control refresh hang; the socket of `git fsmonitor--daemon` is accepted), the whole folder being looked at with `lstat` only before anything in it is read, if it has a `commondir` file or a non-empty `objects/info/alternates`, or if `.git/config` (or `config.worktree`) uses `[include]`/`[includeIf]`, or sets `core.excludesFile` or `core.attributesFile` to anything but an absolute path inside the project folder with no symbolic link on the way: libgit2 reads these files wherever they are (a relative value is relative to the app's own working folder, not the project), on Windows also from a network share that would receive the person's sign-in hash. `core.hooksPath` (set by hook tools such as husky) is accepted: libgit2 never reads it and the app never runs hooks. The configuration is read the way libgit2 reads it, including values continued on the next line with a trailing backslash (a `[section]` line inside such a value does not start a section) and several headers on one line; once a value continues, the lines after it are also checked as if they stood alone, whatever section they seem to be in. A configuration with a NUL byte is refused. A repository of your own with a refused setting has to have it removed with Git first.
- `core.worktree` is checked as text before libgit2 opens the repository (libgit2 resolves that path while opening, which on Windows can reach a network share): only the project folder itself is accepted. Submodules get the same checks: the repository of every gitlink in the index or in HEAD (a `.git` folder in the working folder, or a `.git` file that points into the project's `.git/modules`), every repository in `.git/modules`, and `.gitmodules` (in the working folder, the index and HEAD, which may not use `[include]`). A submodule reached through a symbolic link, or whose `.git` file points elsewhere or through a symbolic link (every folder on the way into `.git/modules` is looked at with `lstat`), is refused. In a `.git` file, `core.worktree` and `core.excludesFile`/`core.attributesFile`, `..` is accepted only at the start of a relative path and not above the project folder: a `..` after a name would be resolved by the system through that name, which may be a link to elsewhere. A checkout, merge or stash that brings in a submodule or a `.gitmodules` checks it first. Status no longer lists submodules at all (neither changes inside them nor a changed submodule commit); use Git outside the app for those.
- Network shares and Windows device paths are recognised in every form Windows accepts (`\\host\share`, `//host/share`, mixed separators, `\\?\UNC\…`, `\\?\…`, `\\.\…`, `\??\…`, `file://host/…`, `file:////host/…`) and refused as remotes.
- Remotes that are folders on this computer are synced with only if the person added them in Source Control or cloned from them in the app; the app remembers these per project in its own settings, not in the repository. A folder remote that only the repository's own configuration names (for example in a shared project, where it could be another of your repositories) is refused for fetch, pull and push; remove it and add it again to use it. Remotes added with earlier versions need the same once.
- A remote's address (and push address) must be valid UTF-8, and libgit2 must use exactly the address that was checked and shown in the push review; otherwise the operation is refused.
- Checkouts, merges (fast-forward or not), stash apply, discard and merge abort are refused when a folder on the way to a path they would write is a symbolic link, or the path itself is a link that Git does not track (an untracked or ignored link planted in the folder): libgit2 would write through it. Ignored files are never overwritten by a checkout, merge or stash; the operation stops instead. Links that Git tracks still check out and merge as before.
- Resolving a conflict never writes, removes or reads through a link: a link at the conflicted path is replaced by the chosen version as a plain file, a linked folder on the way is refused, and a version that is itself a symbolic link has to be resolved with Git outside the app. Staging refuses a path under a linked folder (libgit2 would read the file it points to into the commit).
- The app does not read Git's credential helpers or global proxy settings.

## Testing

- `cargo test -p hds-git`: unit tests, `tests/security.rs` (tokens and hosts, refused transports and shares, `core.worktree`, per-commit scanning) and `tests/shared_folder.rs` (links in `.git` and in the working folder, untrusted configuration and `core.worktree`, submodules, folder remotes, push addresses that are not UTF-8) and `tests/scenario.rs`. Scenario E covers two people sharing a project through a local bare repository, a conflict, branches and an aborted merge; it also covers stashes, the scanner, remote address rules, offline refusal and hooks never running.
- `crates/git/tests/device.rs` and `crates/bridge/tests/github_sign_in.rs` (ignored by default) run GitHub sign-in against a local TLS stand-in; see [../development/git-https-test.md](../development/git-https-test.md).
- `crates/git/tests/https.rs` (ignored by default) runs the real HTTPS transport against a local TLS server; see [../development/git-https-test.md](../development/git-https-test.md).
- `cargo test -p hds_bridge --test git`: the bridge API with an app state. It covers tokens in the encrypted file (checked absent from the app database and the vault file in plain text) and offline mode.
- Widget tests: `apps/desktop/test/source_control_test.dart`. End-to-end: the source control test in `integration_test/engine_e2e_test.dart`, and the UI tour.
