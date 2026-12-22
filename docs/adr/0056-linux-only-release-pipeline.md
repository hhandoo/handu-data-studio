# ADR-0056: Linux-only releases from one tested build

- Status: Accepted
- Date: 2026-12-22

## Context

A release took five to six hours. The release workflow ran the whole CI suite again on `main` (about 3.5 hours with every job one after another, three operating systems, and macOS jobs waiting for GitHub to find a free machine), then built four packages one after another, then published. The CI suite had usually already passed on `dev` for the same code, and the release rebuilt the app it had just built and tested.

The first 0.2.0-alpha.1 attempts also showed that Windows and macOS fail in ways the development machine (Linux) cannot reproduce, and each such failure cost a full run to find.

The owner decided to target Linux only for now, and to run the workflows on a self-hosted runner later.

## Decision

**Linux only.** CI and the release build, test and publish Linux only: an AppImage, a `.deb` and the SBOM. The Windows and macOS runners, installer scripts and the Android scaffolding stay in the repository but are not built or released. No platform beyond Linux is claimed as supported.

**CI runs once, on the pull request from `dev` to `main`.** Nothing runs on pushes to `dev`. A newer push to the pull request cancels the older run. CI has two jobs, one after the other, so one runner serves them:
- `rust`: version consistency, format, clippy, tests, connectors against real PostgreSQL, MySQL 8 and MariaDB servers, and the MSRV check. One build serves all of them; the MSRV check uses its own target folder.
- `app`: Dart format, analyze and tests, the licence policy, the release build of the app and of the background runtime, and the end-to-end test through the real engine. It uploads the tested release bundle as an artifact.

**The release packages what CI tested.** A push to `main`:
- `prepare` finds the pull request merged as this commit and CI's passed run on that pull request's last commit, and stops if there is none, so nothing is released that CI did not pass;
- `package` downloads that run's bundle and packages it (`HDS_RUNTIME_PREBUILT=1`: no rebuild), adding the bundled Python and Spark, the notices and the SBOM;
- `publish` writes and signs `SHA256SUMS` and publishes the release, as before.

**Runner choice is a repository variable.** `HDS_LINUX_RUNNER` (JSON) selects the runner of the CI jobs and of `prepare` and `package`; unset, it is GitHub's `ubuntu-24.04`. The `publish` job, which holds the signing key, always runs on GitHub's runner. Pull requests from forks do not run CI, so a self-hosted runner never runs code from outside the repository.

**Self-hosted friendly.** System packages are checked first and installed only when missing (`scripts/ci/linux-deps.sh`); the PostgreSQL test server's key files are set up inside a container, so no root is needed beyond Docker. Pinned downloads (Python, JRE, Spark, appimagetool, the AppImage runtime) go through `scripts/package/fetch_pinned.sh`, which checks every file against its pinned checksum and, with `HDS_DOWNLOAD_CACHE` set, keeps verified copies between runs. appimagetool runs without FUSE.

## Consequences

- Expected time per release on GitHub's runner: CI about 45 to 60 minutes on the pull request, then about 20 to 30 minutes for the release; less on a self-hosted runner with warm caches. These are estimates until measured.
- `main` must only change by merging a pull request whose CI passed. GitHub branch protection on `main` requiring the "Rust" and "App" checks, with "require branches to be up to date", enforces this; without it, the release still refuses to publish, but the merge has happened.
- The tested bundle is built from the pull request merged into `main` at CI time. If `main` moved after CI, the released bundle is what CI tested, not the new merge: keep `main` changing only through these pull requests.
- Windows and macOS users have no new release until those platforms are brought back; that needs this decision revisited, with the platforms' own CI jobs.
- Artifacts of a CI run are kept for 14 days. A release started later than that needs the pull request's CI run again (Re-run all jobs on that run), then the release started by hand (Actions → Release → Run workflow). A CI run started by hand does not count for a release: only runs on the merged pull request do.
