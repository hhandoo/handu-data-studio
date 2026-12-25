# ADR-0060: Windows and macOS return to the release pipeline

- Status: Accepted; the Windows and macOS jobs have not run yet
- Date: 2026-12-24
- Supersedes: the "Linux only" part of [ADR-0056](0056-linux-only-release-pipeline.md). Its rule that a release publishes exactly what CI tested stays.

## Context

0.2.0 shipped for Linux only. Windows and macOS had been paused because their failures cost a full CI run each and could not be reproduced on the development machine. The owner decided on 2026-12-24 to bring back Windows x64 and macOS on Apple Silicon in 0.2.1 (`docs/plans/windows-macos-0.2.1.md`).

## Decision

**Platforms.** Linux x64, Windows x64 and macOS arm64. No macOS Intel build. Android is a separate porting project.

**One required job per system, after the Linux jobs.** `windows`, then `macos`, each runs the Rust tests, builds the app in release mode, packages it (`scripts/ci/package-windows.sh`, `package-macos.sh`), and checks the app installed from the Windows installer or mounted from the disk image: it lists its components and keeps running for 15 seconds. Lints, databases, Dart tests and the end-to-end tests stay on Linux. No job may be optional or continue on error. The release takes these files from the CI run that passed and stops, before anything is drafted, when one is missing or expired.

**Compile checks before CI.** `scripts/dev/cross-check.sh` runs clippy for both systems from Linux with stand-in C compilers. It finds Rust errors and lints, not link errors or wrong behaviour.

**What the packages carry.** The app without Python, Java, Spark or the background runtime. Notebooks use a Python the user chooses. Spark scripts and the background runtime are shown as planned.

**Not signed by a known developer.** The Windows installer is unsigned and the macOS app has an ad-hoc signature, so both systems warn before the first start; the release notes say what to do. Signing can come later.

**macOS: no App Sandbox, hardened runtime on.** In the sandbox a project cannot be reopened after a restart, and the user's Python cannot be used. An ad-hoc signature names no team, so the hardened app needs `com.apple.security.cs.disable-library-validation` to load its own frameworks; it goes when a Developer ID comes. The sandboxed 0.1.0 alphas kept their data in `~/Library/Containers/com.handu.datastudio`. At the first start, when there is no newer data, it is copied to the normal folder. The original is never changed.

**Pipeline SQL on Windows runs only in known forms (HDS-123).** DuckDB gives a parse tree for queries only. The token check of every other statement can refuse what it knows to be unsafe but cannot show that nothing is missed, and on Windows a missed network path sends the user's sign-in hash away. So there a statement that is not a query must fit, to its last token, one of a fixed list of forms (`sql_guard::forms`) whose expressions and sources are each checked as queries. Everything else is refused, including `MERGE`, `CREATE MACRO`, `COPY FROM DATABASE`, and every setting that holds a path: with `file_search_path = '/'`, `h/s/x.csv` would become `//h/s/x.csv`. Other systems keep the wider rule, because `//host/share` is not a network path there.

**The Visual C++ runtime** is installed next to the Windows program, and Inno Setup is a fixed version checked against its SHA-256.

## Consequences

- A pull request run takes longer: the plan estimates two to three hours more, plus any wait for a macOS machine.
- Pipelines that use other statements work on Linux and macOS but are refused on Windows, with a message.
- 0.1.0 alpha users on Windows and macOS cannot update in the app: that updater looks for the old file names and a signature that was never published. They install 0.2.1 by hand.
- Without a Developer ID, macOS may ask again for access to saved passwords, or refuse it, after an update (HDS-143).
- The window frame on Windows and macOS (ADR-0033) is checked only as "starts and keeps running"; a person has to look at it.
