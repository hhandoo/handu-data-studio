# Dependencies and licenses

All dependencies are compatible with Apache-2.0. Versions reflect `Cargo.lock` / `pubspec.lock` at the time of writing.

## Rust

| Crate | Version | License | Use |
| --- | --- | --- | --- |
| duckdb (bundles DuckDB 2.0.1) | 1.20001.0 | MIT | file analytics engine |
| arrow (via duckdb) | 60.2 | Apache-2.0 | columnar results |
| rusqlite (bundles SQLite) | 0.44.0 | MIT (SQLite: public domain) | metadata store; the bridge also asks it for the linked SQLite version (Settings > About > Components) |
| calamine | 0.40.0 | MIT | Excel / ODS reader |
| keyring | 4.2.0 | MIT OR Apache-2.0 | OS credential vaults |
| ureq | 3.6.0 | MIT OR Apache-2.0 | HTTPS client (updater; Git smart HTTP transport) |
| rustls / rustls-platform-verifier | via ureq | Apache-2.0 / ISC / MIT | TLS |
| ed25519-dalek | 3.0.0 | BSD-3-Clause | signature verification |
| sha2 | 0.11 | MIT OR Apache-2.0 | checksums |
| semver | 1.0 | MIT OR Apache-2.0 | version comparison |
| flutter_rust_bridge | 2.13.0 | MIT | FFI |
| tracing, tracing-subscriber, tracing-appender | 0.1 / 0.3 / 0.2 | MIT | local logging |
| serde, serde_json, thiserror, anyhow, uuid, chrono, directories, base64, hex, parking_lot | latest | MIT / Apache-2.0 | utilities |
| tokio | 1.x (transitive via flutter_rust_bridge) | MIT | async runtime |
| rust_xlsxwriter (dev only) | 0.106 | MIT OR Apache-2.0 | test fixtures |
| croner | 5.1 | MIT | cron expressions (scheduler core) |
| chrono-tz | 0.10 | MIT OR Apache-2.0 | IANA time zones (scheduler core) |
| tempfile | 3 | MIT OR Apache-2.0 | atomic file writes (recipes), tests |
| git2 | 0.20.4 | MIT OR Apache-2.0 | Git repositories (source control); the bridge also asks it for the linked libgit2 version (Settings > About > Components) |
| libgit2-sys (bundles libgit2 1.9) | 0.18.9 | MIT OR Apache-2.0 (crate); libgit2: GPL-2.0 with linking exception | Git implementation, statically linked; built without TLS and SSH (ADR-0023) |
| libz-sys | 1.1.33 | MIT OR Apache-2.0 (zlib: Zlib) | compression for libgit2; uses the system zlib where present, else builds the bundled copy |
| regex | 1.13 | MIT OR Apache-2.0 | secret scanner rules; data-quality pattern checks (whole-value matches, run in Rust so they mean the same on every database) |
| libc | 0.2 | MIT OR Apache-2.0 | `O_NONBLOCK` / `O_NOFOLLOW` opens of project files on Unix (`hds_core::fs_guard`, ADR-0059); already in the build through other crates |
| similar | 2.7 | Apache-2.0 | line and notebook-cell diffs |
| sqlparser (with sqlparser_derive, feature `visitor`) | 0.64.0 | Apache-2.0 | reads table, file and column references from SQL text for lineage (ADR-0030); parsing only, nothing is run |
| recursive, stacker, psm (via sqlparser) | 0.1 | MIT / MIT OR Apache-2.0 | grows the stack instead of overflowing on deeply nested SQL; psm's build uses ar_archive_writer (Apache-2.0 WITH LLVM-exception) and object at build time only |

Planned, not yet added: `petgraph` (MIT/Apache-2.0, model graphs, Phase 5), `tantivy` (MIT, metadata search, Phase 4+), database drivers for Phase 3 (to be selected with an ADR each).

## Dart / Flutter

| Package | Version | License |
| --- | --- | --- |
| material_ui | ^1.13.0 | BSD-3-Clause |
| two_dimensional_scrollables | 0.5.9 | BSD-3-Clause |
| file_selector | ^1.1.0 | BSD-3-Clause |
| url_launcher | ^6.3.3 | BSD-3-Clause |
| path_provider | ^2.1.6 | BSD-3-Clause |
| flutter_rust_bridge | 2.13.0 | MIT |
| window_manager (the app-drawn window frame, ADR-0033) | 0.7.2 | MIT |
| nativeapi, nativeapi_flutter (via window_manager: window calls, drag and resize areas) | 0.6.3 | MIT |
| cnativeapi (via nativeapi: C++ window core, compiled from source by a build hook, no download) | 0.6.3 | MIT |
| native_toolchain_c, glob (build time only, via cnativeapi) | 0.19.7 / 2.2.0 | BSD-3-Clause |
| flutter_lints (dev) | ^6.0.0 | BSD-3-Clause |

## Bundled assets

| Asset | Version | License | Use |
| --- | --- | --- | --- |
| Inter (Regular, Medium, SemiBold, Bold TTF) | 4.1 | SIL OFL 1.1 | interface font, `packages/design_system/fonts` |
| JetBrains Mono (Regular, Medium, Bold TTF) | 2.304 | SIL OFL 1.1 | code and data font, `packages/design_system/fonts` |

Both licences ship next to the fonts and are registered with Flutter's licence page at start-up. The fonts are packaged with the app; nothing is fetched at run time.

## Policy

New dependencies need a license from the allow-list in CONTRIBUTING.md, must not perform network access on their own, and must be recorded here.

`scripts/release/third_party.py` checks this mechanically (ADR-0046). It reads `cargo metadata --locked --offline`, `flutter pub deps --json` and the licence files already in the local caches, and downloads nothing.
- `check`: fails on any shipped crate or package whose licence is not in the allow-list, or cannot be determined. After a human review, a component goes into `scripts/release/licence-overrides.json` (`{"cargo:name" or "pub:name": "SPDX expression"}`).
- `sbom OUT`: writes the CycloneDX 1.5 SBOM.
- `notices OUT`: writes `THIRD_PARTY_NOTICES.txt`.

The tables above list direct dependencies. The SBOM lists every crate and package that ships, transitive ones included (about 550 in December 2026).

Run the check after adding a dependency:

```bash
python3 scripts/release/third_party.py check
python3 scripts/release/test_third_party.py
```

