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

The Windows 11 development machine has Git, Node.js and Python, and **no Rust toolchain, Flutter SDK, CMake, or MSVC Build Tools**. Nothing in this repository can be built or tested locally until those are installed:

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
# Flutter 3.50.3 (matches CI): https://docs.flutter.dev/get-started/install/windows/desktop
```

## Phase 1, pass 1 (uncommitted working tree, 2026-12-16)

Changes for HDS-001…004, 006…013, 016, 025. **Status: not yet run.** No toolchain locally, and the changes have not been pushed.

New or changed tests that must pass:

| Test | Covers |
| --- | --- |
| `crates/project`: `project::tests::copy_into_own_folder_is_rejected` | HDS-001 |
| `packages/data_grid`: "a failed page is not re-requested until retry" | HDS-003 |
| `packages/data_grid`: "load errors are shown with a working Retry" | HDS-003 |
| `apps/desktop`: "closing a SQL console while its query runs is safe" | HDS-004 |
| `apps/desktop`: "opening the same file twice concurrently creates one tab" | HDS-007 |
| All existing tests (regressions) | — |

Formatting was written to match `rustfmt` and `dart format -l 140` by hand. CI's format checks will confirm it.
