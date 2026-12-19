# ADR-0023: Source control: libgit2 without TLS, the app's own HTTPS transport, and a review before push

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

Phase 8 asks for source control of project folders (D12 in the implementation plan):

- status, staging, commits, history, branches, merges with conflicts, and stashes;
- a diff that understands notebooks;
- user-initiated sync with a Git host, preceded by a review of what will be sent.

Three constraints shape the design:

- The network policy allows nothing the person did not start, and offline mode must stop all of it.
- Secrets must never leave the machine by accident.
- Code from a repository must never run automatically.

Points to settle:

- which Git implementation to use, and how it reaches the network;
- where tokens for HTTPS hosts are kept;
- what stops a secret from being committed or pushed;
- which remote kinds are allowed.

## Decision

1. **`git2` (libgit2) is vendored and built without its TLS and SSH backends.** The `hds-git` crate (`crates/git`) uses `git2 = { default-features = false, features = ["vendored-libgit2"] }`.
   - No OpenSSL, libssh2 or system libgit2 is needed on any platform.
   - libgit2 cannot open a network connection by itself.
   - libgit2 is GPL-2.0 with a linking exception. That exception allows static linking into a program under another licence. It is listed in `docs/development/dependencies.md` and covered by `NOTICE`.
2. **HTTPS goes through the app's own transport** (`crates/git/src/transport.rs`). It implements Git's smart HTTP protocol over `ureq` with rustls, the same TLS stack the updater uses.
   - Certificates are checked with the operating system's verifier, so enterprise root CAs in the OS store work.
   - Every request first asks `NetworkPolicy::check(NetworkPurpose::GitSync)`. The new purpose `GitSync` is refused in offline mode.
   - The transport works only inside `with_sync`, which the fetch, pull, push and clone calls set up for the calling thread. Any other use fails with "Git network access is only available while you sync".
   - `http://` remotes are refused when they are added, and again by a registered `http` transport that always errors.
3. **One audited `unsafe` block.** Registering a custom transport is `unsafe` in `git2`, because it must not race with libgit2 creating transports. The call sits in a `std::sync::Once` that every remote operation passes through first, with a `SAFETY` comment. It is the only exception to `unsafe_code = "deny"` outside the generated bridge code.
4. **Remote kinds:**
   - Allowed: `https://` addresses, and folders on this computer (absolute paths or `file://`).
   - Refused: SSH addresses, as "not supported yet".
   - Refused: a password embedded in the address.
   - Folder remotes involve no network, so they also work offline.
5. **Tokens live in the vault, keyed by host.**
   - A token for an HTTPS host (`host[:port]`) is stored in the OS credential vault or the encrypted credential file (ADR-0009, ADR-0012).
   - The app database keeps only the host → (credential reference, store) map, under the preference `git_tokens`.
   - The token is sent as the password of HTTP basic auth, with the user name from the URL or `x-access-token`. This is the form GitHub, GitLab, Bitbucket and Gitea accept.
   - Tokens are never returned to the UI, logged, or handed to libgit2.
   - The OAuth device flow is **not built**: the plan lists it as optional, and a personal access token covers every host. It may come later as a separate decision.
6. **A secret scanner guards commits and pushes** (`crates/git/src/scan.rs`). It runs on the staged files before a commit, and on every file changed by the commits a push would send.
   - **Blocking findings** stop the operation and cannot be overridden from the UI:
     - files by name: credential vaults, `.env` files (but not `.env.example`), private keys and keystores, `.netrc` and `.pgpass`;
     - content: private key blocks, AWS access keys, GitHub, Slack and Stripe tokens, Google API keys.
   - **Warnings** need explicit confirmation: a URL with a password, or a value assigned to a name like `password` or `secret`.
   - Findings name the file, line and rule, never the matched text.
7. **The push review.** `push_preview` lists everything a push would send, and the UI shows it before the push runs:
   - the destination address and branch, and whether the branch is new;
   - the commits and the files they change;
   - the scanner's findings;
   - whether the remote has commits the person lacks;
   - whether offline mode blocks the push.

   `push` repeats the preview's checks. It refuses non-fast-forward pushes ("pull first"), so nothing on the remote is overwritten.
8. **Repository code never runs.** libgit2 does not run hooks, and the crate never calls out to a `git` executable. A test installs executable hooks for commit, checkout, merge and push and checks that none ran.
9. **Safe defaults in the working tree:**
   - `init` writes a `.gitignore` (only if none exists). It keeps out the local history and backups, `metadata.sqlite` and its WAL files, `.env` files and key files.
   - Discard only resets tracked files, and the UI asks first; untracked files are never deleted.
   - Checkout refuses to overwrite uncommitted changes.
   - Merge requires a clean tree of tracked files. Abort and stash drop ask first in the UI.
10. **Notebook-aware diff.** `.ipynb` files are compared cell by cell:
    - cells are matched by id, or by type and source when cells have no ids;
    - each changed cell shows line hunks of its source, plus flags for changed outputs and notebook metadata;
    - a notebook that does not parse falls back to a text diff.

    Binary files and files over 2 MB are summarised by size only.
11. **Jobs pinned to commits are deferred to Phase 6.** They need the background runtime and its scheduler.

## Consequences

- No new system libraries or runtime downloads are needed. Builds on Windows, macOS and Linux stay self-contained.
- Proxies:
  - Only `HTTPS_PROXY`-style settings honoured by `ureq` apply.
  - Git's own `http.proxy` configuration and credential helpers are not used. This is deliberate: the app does not read other programs' secrets.
- The transport is tested in two ways:
  - against a real `git-http-backend` behind TLS with a test CA (`scripts/git-https-test-server.py`, `crates/git/tests/https.rs`, run manually);
  - without a network, through the offline and transport-guard tests.

  Pushing to a real GitHub repository is still a manual check, and is not recorded as verified.
- SSH remotes, LFS, submodules, rebase and cherry-pick are not available.
