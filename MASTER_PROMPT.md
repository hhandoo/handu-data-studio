# Master prompt: handover to a new Claude session

_Written 2026-12-24 at the end of a long cloud session, for a new Claude Code session on the owner's own machine (WSL). It records what was done, what is left, how the owner wants work done, and how to use local compute to work faster and spend fewer tokens. Facts here were true on 2026-12-24. Check the repository (git log, the docs named below) before acting on anything that may have moved._

---

## 1. Paste this into the new session

> You are continuing development of handuFORGE in this repository. Read, in order: CLAUDE.md, MASTER_PROMPT.md (all of it), the "Starting a new session" and "Next steps" sections at the top of DEVELOPMENT_STATUS.md, and docs/plans/windows-macos-0.2.1.md (its critique at the end wins where it disagrees with the plan). Then check the live state: `git log --oneline -15`; whether pull request #25 (0.2.0 for Linux) is merged; whether the v0.2.0 release is published on GitHub. Report what you find in a few lines, then continue with the first unfinished item in MASTER_PROMPT.md section 5. Work and test locally on this machine (scripts/dev/verify-local.sh). Do not push, open pull requests, run GitHub Actions or publish anything without asking me first. Follow CLAUDE.md's rules exactly: never fabricate, never claim a test passed that you did not see pass.

---

## 2. The product

**handuFORGE** (formerly "handu Data Studio") is a local-first desktop data workbench, licensed Apache-2.0: a Flutter UI over a Rust engine, using flutter_rust_bridge 2.13.0 and DuckDB. It has no accounts, no telemetry and no cloud. Network use is limited to user-configured databases, update checks against GitHub Releases, and Git sync the user starts. See README.md for the workspaces and docs/architecture/network-policy.md for the network rules.

- **Repository:** https://github.com/hhandoo/handu-forge. It was renamed from `handu-data-studio`, so an old clone's `origin` may still point at the old name: `git remote set-url origin https://github.com/hhandoo/handu-forge`.
- **Layout:**
  - `crates/*`: Rust domain crates. `crates/bridge` is the only FFI surface.
  - `apps/desktop`: the Flutter app. Widgets render controller state; controllers call the abstract `Engine`; tests use `test/fake_engine.dart`.
  - `packages/*`: Dart packages (design_system, data_grid, sql_editor).
- **Crates:** core, metadata, project, credentials, updater, file_engine, connectors, modeler, prep, scheduler, runtime, service (`hds-runtime` binary), kernel (Jupyter), warehouse, git, governance (catalogue, lineage, quality), bridge.
- **Workspaces, all built:** Data Explorer, Connections (PostgreSQL, MySQL/MariaDB, SQLite, DuckDB), SQL Studio, Notebooks, Data Preparation, Data Modeler, Pipelines, Schedules (plus a background runtime on Linux), Source Control, Warehouse, Catalogue.
  - Python 3.12 with ipykernel, pandas and pyarrow, a Temurin 17 JRE and Spark 4.2.1 are bundled in the Linux packages.
- **Settings > About > Components** (new in 0.2.0) lists the real version of every technology. `handu_forge --print-components` prints the same list.

## 3. Releases and where things stand

| Version | Date | Platforms | Notes |
| --- | --- | --- | --- |
| 0.1.0-alpha.1/.3/.4 | 2026-12-15 to 18 | Linux, Windows, macOS (arm64 and x64) | Old name "handu Data Studio". These users cannot update in-app and must reinstall. |
| 0.2.0-alpha.1/.2 | 2026-12-22 | Linux | Rebrand to handuFORGE; Linux-only pipeline (ADR-0056) |
| 0.2.0-alpha.3 | 2026-12-24 | Linux | Security-scan fixes F4–F66 and C3–C106, licence items L3 and L5 (ADR-0059) |
| **0.2.0** (first stable) | pending | Linux | **Pull request #25.** Includes the Components list (planned as alpha.4 and folded in), the HDS-141 CI database tests, and a release-notes fix. |

**State of pull request #25** (dev → main, "Release 0.2.0 (stable)") on 2026-12-24:
- Its head is the latest `dev`. The last CI run was in progress, after a scheduler-test race fix (`28f5975`) and the handoff docs.
- **When CI is green, merging it publishes 0.2.0** through release.yml: Linux AppImage, .deb, SBOM, SHA256SUMS and provenance, marked Latest.
- After publishing, check the files:
  - `sha256sum -c SHA256SUMS`;
  - extract the AppImage and confirm `hds-runtime --version` prints 0.2.0, and that `handu_forge --print-components` runs;
  - `dpkg-deb -f` on the .deb.

  Record the result in TEST_REPORT.md.
- If CI fails: read the log (`gh api repos/hhandoo/handu-forge/actions/jobs/<id>/logs`), reproduce locally, fix the root cause (never skip a test), run the local checks, then push to dev; the pull request reruns CI.

## 4. Done in the last session (2026-12-22 to 24), in short

Full details are in CHANGELOG.md, TEST_REPORT.md and ISSUE_REGISTER.md.

- **Security scan** (docs/security/scan-2026-12-22.md): findings F4–F66 and candidates C3–C106 fixed or recorded. ADR-0059 covers paths from content others wrote and confined SQL:
  - `hds_core::local_path` and `fs_guard`;
  - `hds_file_engine::confined` and `sql_guard`.

  Open remainders are HDS-123 to HDS-140.
- **Licence review** (docs/legal/licence-review-2026-12-22.md): L3 and L5 done; the others need counsel (section 6).
- **CI** (.github/workflows/ci.yml) runs only on the dev → main pull request, in two jobs, one after the other:
  - `rust`: fmt, clippy, tests, then PostgreSQL 16 (TLS), MySQL 8.4 and MariaDB 11.4. The governance and service database tests run there too (HDS-141). MSRV 1.89.
  - `app`: Dart checks, licences, end-to-end tests under Xvfb, the release build, and a smoke test that includes the components check.
- **Release** (release.yml) packages exactly the bundle CI tested; nothing is rebuilt.
  - Jobs: prepare, package, signing-tool, publish.
  - The release notes now take exactly this version's CHANGELOG section; before, a regex took every 0.2.0-alpha section.
- **Fixes after CI failures:**
  - MySQL 8 binary log: `log_bin_trust_function_creators` set in CI.
  - Scheduler file-arrival test race: the test file is now written whole.
- **Components list:** reviewed twice independently, then seen in a real release build and in the package layout. Screenshots were checked; TEST_REPORT has a section on it.
- **Test counts:** the workspace suite passes 631 tests with 18 ignored (TEST_REPORT, "Test counts explained").

## 5. What is left, in order

1. **0.2.0:** merge pull request #25 once CI is green (with the owner's go-ahead), then check the published release (section 3).
2. **0.2.1, Windows x64 and macOS Apple Silicon.** Follow `docs/plans/windows-macos-0.2.1.md`. The owner's decisions are final:
   - No bundled Python, Java or Spark, and no background runtime, on Windows/macOS; show them as "planned".
   - Unsigned installers, ad-hoc signed on macOS.
   - Fix HDS-123 (UNC/network paths in SQL can leak the NTLM hash on Windows) before release.
   - No macOS Intel build.

   Work through the plan's checklist from step 3. The local cross-target checks (`cargo check`/`clippy --target x86_64-pc-windows-gnu` and `aarch64-apple-darwin`) catch compile errors before any CI round. Expect 3–5 CI rounds on GitHub's Windows/macOS runners; past failures surfaced one per round. Ask the owner before opening that pull request.
3. **Android** has never been built. It is a porting project, not a release step: notebooks, Spark, the background runtime and the OS credential vault are desktop-only. Plan it separately with the owner after 0.2.1.
4. **Open issues** (ISSUE_REGISTER.md; none Critical):
   - **HDS-113 / HDS-114** (window frame and desktop integration): fixed, but not yet seen on a real KDE desktop. The owner can check on their machine.
   - **HDS-117** (release supply chain): partly fixed. Whether to stop using cached builds in release CI is the owner's decision.
   - **Windows-only:** HDS-041 (no cell interrupt) and HDS-125 (unencrypted loopback kernel channel). Decide during 0.2.1.
   - **HDS-115:** `cargo audit` warnings, allowed in CI's audit list.
   - **HDS-124 to HDS-134:** Low or Medium remainders of the security fixes, each with its gap described.
   - **HDS-136 to HDS-140:** behaviour changes, by design.
   - **HDS-141:** the bundle, Spark and old-Python tests still skip silently when their variables are unset.
5. **The owner's own items:**
   - Check that the `HDS_GITHUB_REPOSITORY` Actions variable names `handu-forge`, if it is set.
   - Branch protection on `main` requiring the "Rust" and "App" checks (ADR-0056).

## 6. Decisions only the owner (or counsel) can make

- **Licences:** items L1–L4, L13 and L14 in docs/legal/licence-review-2026-12-22.md.
- **Legal:** export-control classification, the JRE source offer, logo provenance, and a trademark search for "handuFORGE".
- **Signing:** code signing for Windows (Azure Trusted Signing) and macOS (Apple Developer Program) is deferred.
- **Updater key:** an update-signing key. Until `HDS_UPDATE_SIGNING_KEY` is set, releases are not signed for the in-app updater, which then does not offer them.

## 7. How the owner wants work done (keep to this)

- **Branches:**
  - Only `main` (default, releases) and `dev` (development). Do not create other remote branches.
  - Nothing runs on pushes to `dev`. CI runs only on the dev → main pull request, its jobs run one after another, and merging publishes the release.
  - A release needs a version bump: Cargo.toml workspace version, `apps/desktop/pubspec.yaml` (`version: X+N`, N goes up by one each release), `cargo update --workspace`, and a CHANGELOG section. `scripts/check_version.sh` checks them.
- **Local first:** develop and test locally. Run the local check (section 8) before any push that opens or updates the release pull request. The owner is very unhappy about failing CI and wasted CI hours: find root causes, never skip or weaken tests, never push to "see if CI passes".
- **Ask before:** pushing, opening pull requests, merging, publishing, installing system software, elevated operations, deleting user data.
- **CLAUDE.md rules:**
  - Never fabricate features, numbers or test results.
  - Unbuilt features are shown as "planned" or not at all.
  - Docs stay in sync in the same change: DEVELOPMENT_STATUS, ISSUE_REGISTER, TEST_REPORT, CHANGELOG [Unreleased], and an ADR for architectural decisions.
  - No `unwrap` outside tests.
  - Dart is formatted with `dart format -l 140`.
  - Check `mounted` after every `await` in widgets.
  - `#[frb(sync)]` functions must be cheap.
  - Never hand-edit generated bindings. Run `flutter_rust_bridge_codegen generate` in apps/desktop after changing `crates/bridge/src/api`.
- **Security constraints:** no accounts, no telemetry, no cloud services. The only network use is user-configured databases, GitHub Releases update checks and downloads the user approves, and Git sync the user starts. Secrets live only in the OS vault or the encrypted credential file, and are never logged.
- **The owner prefers** short plain answers, honest time estimates, and being told plainly when something failed.

## 8. Using local compute well (speed and tokens)

- **Toolchain** (match CI exactly):
  - Rust 1.100.1 via rustup, plus the 1.89 toolchain for the MSRV check; Flutter 3.50.3.
  - Docker, xvfb, openssl, python3, `cargo install cargo-audit`.
  - Linux build packages from `scripts/ci/linux-deps.sh`.
  - Optionally a Python 3.11+ with ipykernel, set as `HDS_TEST_PYTHON` so the notebook tests run.
- **One command runs CI's checks locally:** `scripts/dev/verify-local.sh` (all steps), or `quick` (fmt, clippy, Rust tests), `rust` (plus the databases in Docker and MSRV), or `app` (Dart, licences, audit, end-to-end, release build, smoke).
  - Build folders persist, so reruns after small changes are fast.
  - On a fast machine, a full run should take well under CI's hour (an estimate).
  - Run it in the background and read only the `=== RESULT` lines and the failures, not the whole log.
- **While iterating,** run only what the change touches: `cargo test -p <crate> <filter>`, `flutter test test/<file>`. Run the full script once before a push.
- **To spend fewer tokens:**
  - Read the specific doc section or file a task needs instead of exploring broadly.
  - Use `grep`/`rg` with tight patterns.
  - Keep long builds and tests in background shells and look only at summaries.
  - Don't re-derive facts this file or the docs already state.
  - Use subagents or workflows for genuinely parallel work: independent reviews, or a fan-out over many files.
- **Windows and macOS cannot be built in WSL.** Cross-target `cargo check`/`clippy` catches compile errors locally. Real builds need native Windows, a Mac, or GitHub's runners.

## 9. Where to look

- **CLAUDE.md:** the rules.
- **DEVELOPMENT_STATUS.md:** feature status and next steps.
- **ISSUE_REGISTER.md:** defects, by HDS number.
- **TEST_REPORT.md:** every verified run.
- **CHANGELOG.md:** what each release contains.
- **IMPLEMENTATION_PLAN.md:** the roadmap.
- **docs/adr/:** decisions 0001–0059. The most relevant now:
  - 0056: Linux-only pipeline;
  - 0057: native Linux frame;
  - 0058: design language;
  - 0059: confined SQL and paths.
- **docs/plans/windows-macos-0.2.1.md:** the next big piece of work.
- **docs/release/release-checklist.md:** how a release works.
- **docs/security/scan-2026-12-22.md** and **docs/legal/licence-review-2026-12-22.md:** the security and licence reviews.
