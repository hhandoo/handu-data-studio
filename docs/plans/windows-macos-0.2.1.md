# Plan: Windows and macOS in 0.2.1

_Written 2026-12-24 by planning agents that only read the repository and the GitHub API. Nothing in it has been built or run yet._

## Owner decisions (final, 2026-12-24)

- 0.2.0 ships for **Linux** first (pull request #25). Windows and macOS follow as **0.2.1**.
- **Windows x64** and **macOS Apple Silicon (arm64)** only. No macOS Intel build.
- **Android is out** of 0.2.1. It has never been built, and it is a porting project: the notebooks, Spark, the background runtime and the OS credential vault are desktop-only.
- **No bundled Python, Java or Spark**, and no background runtime, on Windows and macOS. Notebooks use a Python the user configures. Spark and the background runtime show as "planned" there.
- **Unsigned installers**, ad-hoc signed on macOS. The SmartScreen and Gatekeeper warnings are documented. Signing can come later.
- **HDS-123 is fixed before release**: on Windows, a network (UNC) path in SQL can leak the user's NTLM hash.

These decisions settle questions D1–D6 below: D2 (a), D3 fix, D4 drop Intel, D5 unsigned, D6 Android out. For D1 the plan recommends turning the App Sandbox off and keeping the hardened runtime on.

## How to read this

The plan comes first. An independent **critique** at the end corrects it, and **wins where they disagree**. Three corrections in particular:
- old macOS alpha data is in `~/Library/Containers/com.handu.datastudio`;
- 0.1.0-alpha Windows and macOS users cannot update in-app and must reinstall;
- every OS job must be required, with 30-day artifacts, so a release never ships a platform CI did not test.

Precondition P1 (fix the failing 0.2.0 test) is already done: the test was fixed in `28f5975`.

---

PLAN: ship Windows and macOS in handuFORGE 0.2.1. Nothing was edited, committed, pushed or run. I only checked the current workflows and the ADR list. dev was at 093928f. Today ci.yml has two jobs, `rust` and then `app`, both on ubuntu-24.04. release.yml runs prepare, package, signing-tool, publish, all on Linux. The newest ADR is 0059, so the new one is ADR-0060.

## 0. Preconditions (before any Windows or macOS work)

**P1. 0.2.0 Linux has not passed CI yet.** PR run 51587790374 on 093928f failed at the Rust job's "Tests" step, and `app` was skipped.
- Fix this first, locally, and land 0.2.0 as the owner chose ("Linux now, then Win/mac").
- 0.2.1 starts from a green 0.2.0.

**P2. Scope is not settled.**
- The relayed request says "windows, mac os, linux and android".
- The later answer chose "Linux now, then Win/mac".
- Android has never been built and is a port, not a release: keyring has no Android store, and the UI is desktop-only (`_isDesktop`).
- Recommendation: leave Android out of 0.2.1, record that in the ADR, and confirm with the owner.

**P3. Owner decisions are needed before the code is written.** Each one changes what gets built. Details are in section 5.

## 1. Work done on Linux first (no CI rounds spent)

Ordered so that the cheap checks catch the most.

**L1. Cross-target compile checks** (method from TEST_REPORT.md:873/885)
- Install the targets x86_64-pc-windows-msvc, x86_64-pc-windows-gnu and aarch64-apple-darwin. Installing Rust targets is a toolchain change; ask first under rule 11 if it counts as system software.
- Run `cargo check --workspace --all-targets --locked --target <t>`, with stand-in C compilers for the -sys crates.
- Also run `cargo clippy ... -D warnings` per target. Windows-only cfg branches hide unused-import and dead-code lints.
- This catches compile errors in the about 110–116 commits since a882aca. One example is the reparse-point branch in `crates/core/src/fs_guard.rs:200-208`, which has never been compiled on Windows.
- It does not catch link errors or runtime behaviour.

**L2. Code fixes found by reading**
- **Background runtime status** (`crates/bridge/src/api/background.rs:288`): `supported = cfg!(unix)` claims support on macOS, where no launchd adapter exists. Change it to `cfg!(target_os = "linux")`. Make the UI show the runtime as "planned" on Windows and macOS (rule 1).
- **macOS bundle layout:** Apple requires `Contents/MacOS` to hold code only. Move the runtime lookups:
  - Python, JRE and Spark data go under `Contents/Resources` (`kernel/src/python.rs:128`, `bundle.rs:40/65`, `spark.rs:48`).
  - `hds-runtime` goes under `Contents/Helpers` or `Contents/MacOS` (`background.rs:104`).
  - Write unit tests with a fake .app tree; these run on Linux.
- **JRE layout:** `kernel/src/spark.rs:27` `java_in` must accept the macOS JRE's `Contents/Home/bin/java`. Alternatively, `bundle_spark.sh` flattens it. Either way, add a test.
- **Packaging script portability:**
  - Remove `realpath -m` from `bundle_python.sh`, `bundle_spark.sh` and `linux.sh`.
  - In `fetch_pinned.sh`: fall back to `shasum -a` where `sha256sum`/`sha512sum` are missing, and remove `${algo^^}` (needs bash 4; macOS /bin/bash is 3.2).
  - `bundle_spark.sh` must handle zip JREs on Windows (bsdtar `tar.exe` or `unzip`).
  - `bundle_python.sh` must not write the Linux-only library header into THIRD_PARTY_PYTHON.txt on other systems.
  - Check the scripts with `shellcheck`, and run them on Linux under `bash --posix`, or with a stub PATH that lacks the GNU flags.
- **Windows MSVC runtime:** ship vcruntime140.dll, vcruntime140_1.dll and msvcp140.dll. Use `InstallRequiredSystemLibraries` in `apps/desktop/windows/CMakeLists.txt`, or a pinned vc_redist run from Inno Setup.
- **Release.entitlements:** apply the sandbox decision (D1). If the sandbox is turned off, a backup-first migration of the alpha users' `~/Library/Containers/com.handu.handuforge/` data is needed (rule 3) and must be tested.
- **Hardened runtime and entitlements:**
  - Set `ENABLE_HARDENED_RUNTIME = YES` in the Release config of `project.pbxproj`.
  - Keep a separate entitlements file for the bundled java and python, with `cs.allow-jit`, `cs.allow-unsigned-executable-memory` and `cs.disable-library-validation`.
- **Per-OS pins:**
  - `python-runtime.lock`: windows-x64, macos-arm64 and macos-x64 rows (python-build-standalone `install_only_stripped`, with SHA-256 values).
  - Wheel requirement files with hashes for win_amd64 and each macOS architecture, following docs/development/bundled-python.md.
  - `spark-runtime.lock`: a Temurin JRE for each OS.
  - A pinned Inno Setup installer with its checksum, to replace the unpinned `choco install`.
  - All of this can be prepared on Linux (download and hash). Whether it works can only be seen on the runners.
- **Updater:**
  - Add a test that the 0.1.0-alpha.4 updater, which knows the `handu-data-studio-*` names, finds the `handu-forge-*` files, or record that it does not (`crates/updater/src/artifact.rs`, unit level).
  - Remove or label the `.msix` parse path, since no MSIX file is produced.
- **HDS-123 (Windows NTLM leak via `\\host\share` in DuckDB SQL):** apply D3. If it is fixed rather than accepted, the fix and its tests come here.

**L3. Workflow files written and linted locally**
- Use `actionlint` and `yamllint`. Also run the dry-run parts of the per-OS package steps as bash scripts in a Linux container.
- Base the new jobs on `git show cb263f4^:.github/workflows/ci.yml` and `git show 04ace35:.github/workflows/release.yml`.

## 2. CI changes (ci.yml, PR dev→main only; strictly one job after another)

Chain: `rust` (Linux, as today) → `app` (Linux, as today) → `windows` → `macos-arm64` → `macos-x64` (optional, D4).

Each new OS job is one job, so there is one runner start and one engine build per OS:
1. Restore caches:
   - `Swatinem/rust-cache` keyed on OS, Cargo.lock and the toolchain (pinned 1.100.1);
   - the pub cache;
   - Gradle/CocoaPods (macOS: cache `Pods`, keyed on `Podfile.lock`).
2. Run `cargo test --workspace --locked --no-fail-fast`, without the Postgres/MySQL connector suite (Linux covers it).
   - Windows matters most here: CRLF, file locking (`runtime/store.rs:132/233`, `service/ipc.rs:237`), `fs_guard` reparse points, the kernel TCP transport.
   - macOS checks the Keychain backend if the runner allows it; otherwise mark the test skip-with-reason.
3. Build the engine once in release mode, then run `flutter build windows|macos --release` reusing it (`CARGOKIT_RUST_RELEASE`/`CARGOKIT_TOOLCHAIN` from 9a36c60 and `scripts/ci/share-engine-build.sh`; this is their first run off Linux). Do not run a second cargo build inside cargokit.
4. Skip `flutter test` on Windows and macOS. Widget tests are platform-neutral and already run on Linux. The exception is `window_frame_test.dart`, which runs because ADR-0033 behaves differently there and is cheap.
5. Package step in the same job, so the release ships the bundle CI tested (ADR-0056 model). Sequence:
   1. build;
   2. copy in the notices (made once on Linux by the `app` job and passed as an artifact, HDS-110), plus LICENSE and NOTICE, and optionally Python/JRE/Spark (D2);
   3. sign, inside-out (ad-hoc on macOS when there is no certificate);
   4. run the installer (iscc) or `macos.sh` (hdiutil);
   5. smoke test: install or extract silently and run `handu_forge --print-components` against the installed copy. These are the Windows and macOS equivalents of `scripts/ci/smoke-bundle.sh`; on macOS, mount the dmg and also run `codesign --verify --deep --strict` and `spctl -a -t exec -vv` (expect "rejected" when unsigned, and record it);
   6. upload the artifact with a short retention.
6. Settings: `fail-fast: false`. Set `timeout-minutes` on every job (Windows 120, macOS 90) so a stuck job cannot burn hours.
   - macOS capacity wait: GitHub's queue limit cannot be shortened in YAML. When "not acquired" happens, use the one-job re-run (`gh api .../jobs/{id}/rerun`), never a re-run of the whole workflow. Because of the sequential chain, only the failed job and the jobs after it re-run.
7. Path filters do not help: the PR always merges everything. Do not add a per-commit trigger on dev; the rule stays unchanged.

Estimated added PR run time, from measured runs:

| Job | Time |
| --- | --- |
| Windows (tests 14–61 min, plus build and package about 45 min with a warm cache) | about 60–100 min |
| macOS arm64 (tests 7–18, build 35–52, package about 36) | about 50–90 min, plus 0–105 min waiting for a runner |
| macOS x64 (package alone took 61–71 min) | about 70–100 min |

The full PR run becomes about 3–4.5 h with x64, and about 2–3 h without it, on top of today's Linux time. The old 5 h came from separate test and build jobs per OS, plus rebuilding in release.yml.

## 3. release.yml

- Do not rebuild. `package` keeps the Linux step. New download steps fetch the CI-tested Windows and macOS artifacts from the PR run (by head SHA), the same way the Linux bundle is fetched.
- Verification on Linux before publishing:
  - every expected file is present (`handu-forge-0.2.1-windows-x64-setup.exe`, `-macos-arm64.dmg`, and `-macos-x64.dmg` if built);
  - the names match `updater/artifact.rs`;
  - SHA256SUMS covers all files and the SBOM;
  - the Ed25519 `SHA256SUMS.sig` is written when `HDS_UPDATE_SIGNING_KEY` exists.
- Without that key the in-app updater offers nothing on any OS. Say so in the release notes.
- If notarization is chosen (D5): it must run on a macOS runner before the dmg is uploaded, so it belongs in the CI macOS job, gated on the secrets being present. Run `notarytool submit --wait` and then `stapler staple`. This adds about 5–20 min of Apple-side wait.
- Unsigned release notes must tell users how to open the app:
  - Windows: SmartScreen "More info → Run anyway". Windows 11 Smart App Control in enforcement mode blocks unsigned files with no override.
  - macOS 15 and later: System Settings → Privacy & Security → Open Anyway.

## 4. Verifiable only on the runners

- Link errors: DuckDB libc++, SystemConfiguration, zlib/iconv (fixed before), and anything new from 116 commits of Rust plus the cargokit changes.
- Runtime test behaviour: Windows locking and deletion rules, CRLF, junctions and ACLs, the kernel TCP transport, the Keychain and Credential Manager.
- The Xcode project, scheme and AppInfo.xcconfig changes (7dcd0b9), the Windows icon, and the CocoaPods podspec flags with the new build.
- Inno Setup and hdiutil under the new names; the notices copy; inside-out signing; Python/JRE/Spark starting under the hardened runtime.
- The app-drawn window frame (ADR-0033) can only be checked as "builds and starts". Seeing it needs a human on a real machine: record "not visually verified" (rule 2) or have the owner check it by hand.
- Spark on Windows without winutils: expect it to fail, so ship Spark as "planned" on Windows unless it is tested.

## 5. Owner decisions (needed before section 1 finishes)

- **D1. macOS App Sandbox.** Recommendation: turn it off (Developer ID distribution) and keep the hardened runtime on.
  - With the sandbox on, projects cannot be reopened after a restart (no security-scoped bookmarks), and Python, Java and git child processes are blocked.
  - Turning it off needs the data migration for 0.1.0-alpha DMG users.
- **D2. Bundle content.** Recommendation (a).
  - (a) Ship like 0.1.0, without bundled Python, JRE or Spark and without the background runtime. Python is "configure your own"; Spark and the runtime are shown as "planned".
  - (b) Bundle Python and the JRE per OS. This adds pins, signing of thousands of files and notarization problems with Spark jars that carry dylibs (snappy, zstd, lz4), and about 2–4 more CI rounds.
- **D3. HDS-123** (Windows SMB/NTLM hash leak through DuckDB SQL). Accept it as a documented known issue, or block until it is fixed. This is the main security blocker. HDS-125 (unencrypted loopback kernel channel) and HDS-041 (no cell interrupt on Windows) also need accepting or fixing.
- **D4. macOS Intel.** Drop macos-x64 for 0.2.1 (it is the slowest runner and the Intel runners are being retired), or keep it at about +70–100 min per PR run.
- **D5. Signing.**
  - Windows: unsigned, or Azure Trusted Signing (about USD 10/month, identity check, works in Actions), or an OV/EV certificate in a cloud HSM. Signing goes through Inno `SignTool=`, with the inner exe and dll files signed first.
  - macOS: ad-hoc only, or the Apple Developer Program (USD 99/year), a Developer ID Application certificate, an App Store Connect API key for notarytool, and stapling.
  - Signing needs secrets in the repo, and the owner must set them up. Unsigned is possible for an initial 0.2.1, with the warnings documented.
- **D6. Android:** in or out (recommendation: out).

## 6. Honest estimate

- **Local work (section 1)** with D2 (a), ad-hoc signing and HDS-123 accepted: about 1–2 working sessions (roughly 6–12 h of agent time). With D2 (b) or the HDS-123 fix: add 1–3 sessions.
- **CI rounds on the PR:**
  - Expect 3–5 rounds. That is one round per new class of failure, and section 4 lists at least four classes no local check can reach: link, runtime tests, packaging and signing, smoke test.
  - At about 3–4.5 h per round with x64, or 2–3 h without it, that is roughly 6–20 h of CI wall time.
  - Each macOS capacity failure adds 1–2 h.
  - With D2 (b) or notarization, add 2–3 rounds.
- **Realistic total** from a green 0.2.0 to a published 0.2.1: 2–4 days elapsed. One day is possible only if the first CI round finds nothing, which past history makes unlikely: four separate Windows and macOS faults surfaced one round at a time in December.
- **To cut rounds:**
  - L1 cross-checks;
  - one combined job per OS;
  - single-job re-runs;
  - `--no-fail-fast`, so one round shows every test failure;
  - x64 dropped.

## 7. Docs (same change, rule 10)

- **ADR-0060 "Windows and macOS return to the release pipeline"**, superseding the "Linux-only" platform scope of ADR-0056 and keeping its "release packages the bundle CI tested" rule. It records:
  - one job per OS, in sequence;
  - no rebuild in release.yml;
  - the sandbox and hardened runtime choice;
  - the signing choice;
  - the bundle scope (D2);
  - Android excluded;
  - the macOS Intel decision.
- ADR-0056: mark it "Partly superseded by ADR-0060".
- Also update:
  - DEVELOPMENT_STATUS.md: the platform table (about lines 268–270), the background runtime (about :141) and the identifiers and icons (:181, :192);
  - ISSUE_REGISTER.md: reopen HDS-110 for Windows and macOS, and update HDS-123, HDS-125 and HDS-041 with the decisions; add rows for new failures;
  - TEST_REPORT.md: every local cross-check and every CI run with its job ids;
  - CHANGELOG.md: Unreleased → 0.2.1;
  - docs/release/release-checklist.md: the per-OS steps and secrets;
  - docs/architecture/updater.md: remove the "signed installer" wording unless signing is chosen;
  - docs/architecture/threat-model.md:54: unsigned installers, the Windows UNC risk, the Linux-only Python sandbox;
  - CLAUDE.md "Branches": "publishes a GitHub Release for Linux, Windows and macOS".

## 8. Ordered checklist

1. Fix the failing 0.2.0 Rust tests, pass CI and release 0.2.0 for Linux.
2. Get decisions D1–D6 from the owner.
3. L1 cross-target check and clippy, and fix what they find.
4. L2 code, script, pin and entitlement fixes, with unit tests.
5. L3 workflow edits, actionlint.
6. Write the docs and ADR-0060.
7. Ask the owner before pushing to dev and opening the PR (rule 11).
8. CI rounds; re-run only the failed job.
9. Merge once green.
10. release.yml publishes 0.2.1 from the CI-tested bundles.
11. The owner checks the window frame on a real machine by hand.

Key files:
- .github/workflows/ci.yml
- .github/workflows/release.yml
- docs/adr/0056-linux-only-release-pipeline.md
- scripts/package/windows.iss
- scripts/package/macos.sh
- scripts/package/fetch_pinned.sh
- scripts/package/bundle_python.sh
- scripts/package/bundle_spark.sh
- scripts/ci/share-engine-build.sh
- scripts/ci/smoke-bundle.sh
- apps/desktop/macos/Runner/Release.entitlements
- apps/desktop/macos/Runner.xcodeproj/project.pbxproj
- apps/desktop/windows/CMakeLists.txt
- crates/bridge/src/api/background.rs
- crates/kernel/src/python.rs
- crates/kernel/src/bundle.rs
- crates/kernel/src/spark.rs
- crates/updater/src/artifact.rs



---

# Critique

CRITIC REPORT on the "ship Windows and macOS in 0.2.1" plan. I only read the repository and called the GitHub REST API. Nothing was edited, committed, pushed or run.

## Wrong or stale facts in the plan

1. **P1 is out of date.**
   - dev is now at 28f5975 ("Scheduler test: drop the arriving file in one step (CI race)"), one commit after 093928f, and origin/dev matches.
   - PR #25 "Release 0.2.0 (stable)" points at 28f5975.
   - CI run 51590655454 on 28f5975 was in_progress when I checked.
   - So the 0.2.0 Rust test fix is already pushed and being tested. P1 should say "wait for run 51590655454", not "fix the failing tests locally".
   - Several other dependabot PRs are open (#11–#18), including actions/checkout 7, upload-artifact 7, download-artifact 8 and git2 0.22. Decide whether they land before 0.2.1. Each one merged into dev means another long PR run.

2. **The macOS migration path names the wrong folder.**
   - The plan says the alpha data is in `~/Library/Containers/com.handu.handuforge/`.
   - The 0.1.0-alpha DMGs were built when `PRODUCT_BUNDLE_IDENTIFIER = com.handu.datastudio` (git show a882aca:apps/desktop/macos/Runner/Configs/AppInfo.xcconfig). Today it is `com.handu.handuforge`.
   - So the alpha data is in `~/Library/Containers/com.handu.datastudio/Data/...`.
   - `crates/core/src/paths.rs:33/49-67` (LEGACY_DATA_FOLDER_NAME "handu Data Studio") only falls back to the normal unsandboxed folder. It does not look inside the container.
   - This applies whatever D1 decides: even with the sandbox kept on, the new bundle id gets a new, empty container.
   - The macOS releases that exist (v0.1.0-alpha.1/.3/.4 have arm64 and x64 DMGs) confirm real users are affected.

3. **The updater test (L2) cannot be done as described.**
   - A unit test in today's `crates/updater/src/artifact.rs` cannot show how the shipped 0.1.0-alpha.4 binary behaves.
   - Reading `git show v0.1.0-alpha.4:crates/updater/src/artifact.rs` already gives the answer. The old updater knows only `handu-data-studio-*` names and requires `SHA256SUMS.sig`. No 0.1.0-alpha release published a .sig: their assets are only AppImage, deb, dmg, setup.exe and SHA256SUMS.
   - So alpha Windows and macOS users can never update in-app. Record that as a fact and in the release notes; drop the test.

4. **`fail-fast: false` does nothing here.** It only applies to a matrix, and the plan has separate jobs chained by `needs`. Remove it.

5. **Toolchain and tools are not installed.**
   - Only the `x86_64-unknown-linux-gnu` target is present (toolchains: stable, 1.89, 1.100.1).
   - actionlint, shellcheck and yamllint are not installed.
   - L1 and L3 therefore need installs first. Under rule 11 that is an authorisation question for the owner, not an optional "if it counts".
   - Checking `x86_64-pc-windows-msvc` from Linux with stand-in compilers is weaker than it sounds: cc-rs expects cl/clang-cl, and the earlier runs recorded in TEST_REPORT only covered `-gnu` and `aarch64-apple-darwin`.

6. **The secrets cannot be checked from here.** `gh api repos/hhandoo/handu-forge/actions/secrets` is refused by the proxy (403). Any plan step that is "gated on the secrets being present" (HDS_UPDATE_SIGNING_KEY, notarization, signing) has to be confirmed by the owner. Single-job re-runs through `gh api .../jobs/{id}/rerun` may be refused the same way. Have a fallback, such as the owner clicking "Re-run job" in the web UI.

## Risks of publishing an untested build or wasting CI time

7. **"Optional" macos-x64 or secret-gated steps can still produce a passing run.**
   - release.yml `prepare` accepts any CI run with `status=success` on the PR head (release.yml, roughly lines 84–118).
   - That conclusion counts skipped jobs and `continue-on-error` jobs as passes.
   - If macos-x64 is "optional" in either of those ways, or a job is skipped by an `if:`, the run still passes. The release then either fails to download the missing artifact or publishes without that platform.
   - Fix: make every OS job required (no continue-on-error). In `package`, check that every expected artifact exists before anything is drafted. Do this in the CI-run selection step as well, not only in the final file check.

8. **"Short retention" on the Windows and macOS artifacts would break the release.** release.yml downloads them by CI run id after the merge. The Linux bundle keeps `retention-days: 30` (ci.yml:221). Use the same for Windows and macOS, otherwise a merge a day or more later cannot find the CI-tested bundle.

9. **Ad-hoc signing breaks the macOS Keychain.** An ad-hoc signature changes with every build. Keychain items written by one build trigger access prompts, or cannot be read, after an update. Alpha items were also written under the sandboxed `com.handu.datastudio` identity.
   - The plan only says "Keychain backend if the runner allows it".
   - It should state that, without a Developer ID, saved credentials may not survive updates on macOS. Test the encrypted-file fallback, and record it as a known issue.

10. **Long waits for a macOS runner block everything.** With the strict serial chain, a macOS job waiting for a runner holds the whole PR. The cost estimate counts 0–105 min of runner wait for one macOS job; with x64 kept, that roughly doubles.
    - Strongest saving: drop x64 (D4). Intel runners are also going away.
    - Put Windows before macOS, as planned, so the cheaper and more failure-prone OS reports first.

11. **The 3–5 CI round estimate is optimistic for D2 (b).** Recommend (a) firmly, and also keep the `hds-runtime` background binary out of the Windows and macOS bundles. `background.rs:288 cfg!(unix)` reports macOS as supported, and there is no launchd adapter.

12. **Moving files for the macOS bundle layout changes code paths the Linux bundle uses.**
    - Affected lookups: `python.rs:128` (`exe.parent()/python`), `bundle.rs:40/65` (`jre`, `spark`), `spark.rs:48`, `background.rs:104`.
    - If D2 (a) is chosen, nothing is bundled on macOS, so these moves are not needed for 0.2.1. Doing them anyway risks breaking the Linux bundle for no gain. Defer them with D2 (b).
    - The `java_in` `Contents/Home` point (spark.rs:27) is likewise only needed with D2 (b).

13. **The script portability work is mostly not needed under D2 (a).**
    - Confirmed present: `realpath -m` in bundle_python.sh:15, bundle_spark.sh:14, linux.sh:20 and also appimage_tools.sh:10, which the plan misses but which is Linux-only. `${algo^^}` is at fetch_pinned.sh:21.
    - Without bundled Python or Spark, only fetch_pinned.sh (if it fetches Inno Setup) and macos.sh run off Linux.
    - Limit the fixes to the scripts that actually run on Windows or macOS.

## Checked and accurate

- ci.yml has `rust` then `app` on ubuntu-24.04, each with timeout-minutes 75.
- release.yml has prepare, package, signing-tool and publish, all on Linux.
- The newest ADR is 0059, so the new one is ADR-0060. ADR-0033, 0051, 0055 and 0056 exist.
- Commits cb263f4, 04ace35, 9a36c60, a882aca and 7dcd0b9 exist. a882aca..HEAD is 111 commits.
- The `fs_guard.rs:200-208` Windows branch exists.
- `Release.entitlements` has app-sandbox on and no bookmark entitlement. `project.pbxproj` has no ENABLE_HARDENED_RUNTIME. There is no vcruntime / InstallRequiredSystemLibraries under `apps/desktop/windows`.
- windows.iss keeps the old AppId and removes the old exe and shortcuts.
- The `.msix` parse path is in artifact.rs:128/182.
- HDS-041, HDS-110, HDS-123 and HDS-125 exist. `window_frame_test.dart` exists. `_isDesktop` is at shell/actions.dart:13.
- An `apps/desktop/android` scaffold exists but is not built.
- The TEST_REPORT cross-check method is at about lines 873–885. The CLAUDE.md "Branches" wording and threat-model.md:54 ("installers are not code-signed") match.

## Suggested changes to the plan

- Change P1 to: wait for run 51590655454, merge #25 and release 0.2.0.
- Fix the macOS container id to `com.handu.datastudio`.
- Drop the updater test and state the fact instead.
- Remove `fail-fast`.
- Require every OS job, and make release.yml verify every expected artifact.
- Keep artifact retention at 30 days.
- Add the Keychain-with-ad-hoc-signing issue.
- Get the owner's approval to install the Rust targets and lint tools.
- Defer the bundle-layout and JRE work unless D2 (b) is chosen.
- Ask the owner to confirm the secrets and the re-run method.

Memory: no notes were opened. The only memory input was the snapshot's index line for feedback_local_development_no_github.md (work locally; nothing on GitHub unless asked), which agrees with the plan's step 7. Nothing new to save.