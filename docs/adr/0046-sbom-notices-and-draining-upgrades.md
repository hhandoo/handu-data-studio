# ADR-0046: SBOM, third-party notices, licence policy and draining upgrades

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Phase 10 asks for an SBOM, third-party notices, the background runtime in the installers, upgrades that drain jobs, and uninstalls that keep data.

The plan named `cargo-cyclonedx` and `pip-licenses`. Neither is installed, and the build must not download tools it does not pin. Python is not bundled yet (Phase 4), so there is nothing for `pip-licenses` to list.

The app already shows Dart package licences through Flutter's licence page. The Rust crates' licences were shipped nowhere.

## Decision

1. **One script, no new tools:** `scripts/release/third_party.py`.
   - **Inputs:** `cargo metadata --locked --offline`, `flutter pub deps --json`, and the licence files already in the local Cargo and pub caches. Nothing is downloaded.
   - **What it lists is what ships:**
     - Rust crates reachable through normal and build dependencies from `hds_bridge` and `hds-service`, on every target;
     - Dart packages reachable from the app's non-dev dependencies;
     - the bundled fonts.
     - The repository's own crates and packages are not listed.
   - **`sbom`** writes CycloneDX 1.5 JSON: purls `pkg:cargo/…` and `pkg:pub/…`, and one licence expression for each component. The serial number comes from the version, and the timestamp from `SOURCE_DATE_EPOCH` when it is set.
   - **`notices`** writes `THIRD_PARTY_NOTICES.txt`: each component with its licence files (repeated texts are referenced, not repeated), then standard MIT and Apache-2.0 texts for packages that declare a licence without a file.
   - **`check`** applies the licence policy. An SPDX expression passes when the allow-list can meet it: one choice of an OR, all parts of an AND, and a `WITH` exception only when listed.
     - Allowed: MIT, MIT-0, Apache-2.0 (also WITH LLVM-exception), BSD-1/2/3-Clause, 0BSD, ISC, Zlib, Unicode-3.0, Unicode-DFS-2016, Unlicense, CC0-1.0, BSL-1.0, CDLA-Permissive-2.0, MPL-2.0 (files unmodified) and OFL-1.1.
     - A component without a known licence fails until it is reviewed and listed in `licence-overrides.json`.
     - CI runs the check (job "Third-party licences and SBOM"), and the release runs it before packaging.
2. **Packages:**
   - The Linux packages (`scripts/package/linux.sh`) build `hds-runtime` into the bundle's `lib/` folder, where the app looks for it. They also add `THIRD_PARTY_NOTICES.txt`, `LICENSE` and `NOTICE`, and write `handu-data-studio-<version>-sbom.cdx.json` beside the packages.
   - The Windows and macOS bundles get the notices, `LICENSE` and `NOTICE`. They do not get `hds-runtime`: it has no start-up adapter there yet (ADR-0028).
3. **Draining:**
   - `JobService::drain(timeout)` makes a service start nothing new from then on: it behaves as when deferring, so another process may lead. It then waits for runs in progress to end.
   - The runtime drains for up to 60 s before stopping on `SIGTERM` (systemd stopping the unit, or a package upgrade) and on `hds-runtime stop --drain`. A plain stop or `SIGINT` still cancels at once.
   - The systemd unit allows `TimeoutStopSec=90`.
   - The `.deb` `prerm` script sends `SIGTERM` to running runtimes before an upgrade or removal.
   - A stop by `SIGTERM` exits with status 75. The unit lists 75 in `SuccessExitStatus`, so a stop systemd asked for ends clean. It also lists 75 in `RestartForceExitStatus`, so after a stop systemd did not ask for, such as the prerm's, systemd starts the runtime again 10 s later, on the new binary (HDS-100).
   - `hds-runtime stop` and `stop --drain` exit 0 and are not restarted.
4. **User data:** the packages install program files only. User data lives in each user's data folder. The `.deb`, the AppImage and the Windows installer neither create nor remove it. The Windows script states this, and its `[UninstallDelete]` section is absent on purpose.

## Consequences

- The SBOM describes the Rust and Dart dependencies of this build. Python, a JRE and Spark will add `pip-licenses` and a bundled-binary inventory when they are bundled.
- The licence classifier knows the common texts only. Anything else fails the check until a person reviews it, which is the intent.
- Clean-VM install, upgrade and uninstall tests on each operating system are still to be run. The `.deb` is built and inspected in the Linux container (TEST_REPORT.md).
