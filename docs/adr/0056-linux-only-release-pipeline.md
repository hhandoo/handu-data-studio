# ADR-0056: Linux-only releases from one tested build

- Status: Accepted; "Linux only" superseded by [ADR-0060](0060-windows-and-macos-return.md)
- Date: 2026-12-22

## Context

A release took five to six hours. The release workflow ran the whole CI suite again on `main` (about 3.5 hours with every job one after another, three operating systems, and macOS jobs waiting for GitHub to find a free machine), then built four packages one after another, then published. The CI suite had usually already passed on `dev` for the same code, and the release rebuilt the app it had just built and tested.

The first 0.2.0-alpha.1 attempts also showed that Windows and macOS fail in ways the development machine (Linux) cannot reproduce, and each such failure cost a full run to find.

The owner decided to target Linux only for now, on GitHub's hosted runners, with a release pipeline that is fast and that a reviewer can trust: what is published is exactly what was tested, and every published file can be verified.

## Decision

**Linux only.** CI and the release build, test and publish Linux only: an AppImage, a `.deb` and the SBOM. The Windows and macOS runners, installer scripts and the Android scaffolding stay in the repository but are not built or released. No platform beyond Linux is claimed as supported.

**CI runs once, on the pull request from `dev` to `main`.** Nothing runs on pushes to `dev`. A newer push to the pull request cancels the older run. CI has two jobs, one after the other (the app job is skipped when Rust fails):
- `rust`: version consistency, format, clippy, tests, connectors against real PostgreSQL (TLS), MySQL 8 and MariaDB servers, and the MSRV check in its own (cached) target folder.
- `app`: Dart format, analyze and tests; the licence policy; every end-to-end test through the release-built engine; the release build of the app and of the background runtime; a smoke test of the release bundle (`scripts/ci/smoke-bundle.sh`: release build, every library resolvable, runtime version, the app starts and keeps running). It uploads the tested bundle.

**The engine is compiled once per CI run, and the tests run the engine that ships.** The engine (`crates/bridge`, with DuckDB) is the slowest thing to build. The end-to-end tests need a debug app: Flutter accepts the text that tests type (`enterText`) only in debug builds (`TextInput` allows the test client id in an `assert`), so on a profile or release app those tests silently type nothing. Two small switches in the vendored cargokit solve this: `CARGOKIT_RUST_RELEASE=1` builds the Rust library as release in every Flutter build mode, and `CARGOKIT_TOOLCHAIN` pins its Rust version (otherwise "stable", whatever the runner has). `scripts/ci/share-engine-build.sh` points the debug and release builds at one Rust folder, so the debug app of the tests links the release engine, and the release app build reuses it without compiling. The background runtime is built into that folder with the same target. The folder's dependencies are cached between runs (`Swatinem/rust-cache`).

**The release packages what CI tested.** A push to `main`:
- `prepare` finds the pull request merged as this commit and CI's passed run on that pull request's last commit, and stops if there is none, so nothing is released that CI did not pass;
- `package` downloads that run's bundle, smoke tests it, and packages it (`HDS_RUNTIME_PREBUILT=1`: no rebuild), adding the bundled Python and Spark, the notices and the SBOM. It then extracts the AppImage and installs the `.deb` on the runner, and smoke tests both;
- `publish` writes `SHA256SUMS`, signs it when the update key is configured, attests build provenance for every file (`actions/attest-build-provenance`, verifiable with `gh attestation verify`), uploads everything to a **draft** release, downloads it again and checks it against `SHA256SUMS`, and only then publishes. A failed run leaves at most a draft, which the next run replaces, so re-running is safe.

**Supply chain.** Every action is pinned to a commit. Pinned downloads (Python, JRE, Spark, appimagetool, the AppImage runtime) go through `scripts/package/fetch_pinned.sh`, which checks every file against its pinned checksum, also when it comes from the download cache. The publish job restores no cache, and builds the signing tool before the signing key is in its environment. Checkouts do not keep the token. appimagetool runs without FUSE.

## Consequences

- Expected time per release: CI about 40 to 55 minutes on the pull request (less on a re-run, from the cache), then about 15 to 25 minutes for the release. These are estimates until the first runs are measured.
- `main` must only change by merging a pull request whose CI passed. GitHub branch protection on `main` requiring the "Rust" and "App" checks, with "require branches to be up to date", enforces this; without it, the release still refuses to publish, but the merge has happened.
- The tested bundle is built from the pull request merged into `main` at CI time. If `main` moved after CI, the released bundle is what CI tested, not the new merge: keep `main` changing only through these pull requests.
- Windows and macOS users have no new release until those platforms are brought back; that needs this decision revisited, with the platforms' own CI jobs.
- Artifacts of a CI run are kept for 30 days. A release started later than that needs the pull request's CI run again (Re-run all jobs on that run), then the release started by hand (Actions → Release → Run workflow). A CI run started by hand does not count for a release: only runs on the merged pull request do. Since HDS-117 (2026-12-22) the release checks this: the run must come from this repository's own branch that headed the merged pull request, not from a fork whose branch points at the same commit. (A run's list of pull requests cannot be checked: GitHub empties it once the pull request is merged.) The bundle is still built in a job that restores pull-request caches; building release bundles without caches is an open decision (HDS-117).
- Caches are saved by pull-request runs, and GitHub lets only re-runs of the same pull request read them. The first CI run of each new pull request compiles from scratch; re-runs and fix-up pushes reuse the cache.
- A smoke test on the runner is not a test on users' machines: the bundle is checked on Ubuntu 24.04 only.
