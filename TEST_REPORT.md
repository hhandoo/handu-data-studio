# Test report

Only results that were actually observed are recorded here. A change is not "verified" until a row below names the run that passed.

## Baseline: commit `91e1387` (2026-12-15)

Source: GitHub Actions CI run [49471361204](https://github.com/hhandoo/handu-data-studio/actions/runs/49471361204) on branch `claude/serene-mendel-u9h5ba` (the same commit also passed on `main`, run 49471364496, and the Release workflow passed, run 49471364531).

| Job | Result | Duration |
| --- | --- | --- |
| Rust format & clippy (`-D warnings`) | pass | 13 min |
| Rust tests, ubuntu-24.04 | pass | 15 min |
| Rust tests, windows-latest | pass | 20 min |
| Rust tests, macos-latest | pass | 16 min |
| Rust MSRV 1.89 (`cargo check`) | pass | 14 min |
| Database connectors against real servers (PostgreSQL 16 TLS, MySQL 8.4, MariaDB 11.4) | pass | 17 min |
| Flutter analyze & test (3 packages + app) | pass | 3 min |
| Version consistency | pass | <1 min |
| Build desktop, ubuntu-24.04 (+ end-to-end tests under Xvfb) | pass | 42 min |
| Build desktop, windows-latest | pass | 30 min |
| Build desktop, macos-latest | pass | 42 min |

The previous commit (`f1394aa`) failed CI and Release on macOS linking; `91e1387` fixed it. Two Dependabot branches (`actions/checkout-7`, `dtolnay/rust-toolchain-1.120`) currently fail CI and are not merged.

**Not covered by the baseline:** running the built apps on Windows or macOS hardware; installers; any feature that doesn't exist yet (see ISSUE_REGISTER.md, product gaps).

## Local environment (2026-12-16)

The Windows 11 development machine now has Rust 1.100.1 (MSVC, with rustfmt and clippy) and Visual Studio Build Tools 2022.

- **Flutter:** the installed SDK at `C:\Flutter` is 3.29.2 (Dart 3.7). It can't build this project, which needs Flutter ≥ 3.50 and Dart ≥ 3.14, and its startup script currently fails. Dart formatting, analysis and tests can't run locally.
- **Rust builds:** these could not run from the agent's sandboxed shell, because build-script executables are blocked with os error 6. Rust compilation and tests are left to CI.
- **Pushing:** pushes from this machine are blocked by a system Git hook (`C:\ProgramData\GitGuard`) for public repositories. Commits are carried to another machine as a git bundle and pushed from there.

Observed locally:

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` (after pass 1 + pass 2 edits) | pass |

## Phase 1, passes 1 and 2: release 0.1.0-alpha.2 (2026-12-16)

Changes for HDS-001…004, 006…014, 016, 025. **Status: not yet run in CI.** Verification happens through the CI and Release workflows when the commits reach GitHub, plus a manual smoke test of the published installers (see CHANGELOG 0.1.0-alpha.2, "Testing this release").

New or changed tests that must pass:

| Test | Covers |
| --- | --- |
| `crates/project`: `project::tests::copy_into_own_folder_is_rejected` | HDS-001 |
| `packages/data_grid`: "a failed page is not re-requested until retry" | HDS-003 |
| `packages/data_grid`: "load errors are shown with a working Retry" | HDS-003 |
| `apps/desktop`: "closing a SQL console while its query runs is safe" | HDS-004 |
| `apps/desktop`: "opening the same file twice concurrently creates one tab" | HDS-007 |
| `apps/desktop`: "guarded commands report sync and async failures instead of throwing" | HDS-014 |
| All existing tests (regressions) | — |

Rust formatting is confirmed locally. Dart formatting was written by hand to match `dart format -l 140`; CI's format check will confirm it. Note that the Release workflow gates only on `cargo test` and a successful `flutter build`. The Dart tests and format checks run in the CI workflow, so a release can publish while CI is red. Check both.
