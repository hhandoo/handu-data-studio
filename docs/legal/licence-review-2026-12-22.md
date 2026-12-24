# Licence and legal review, 2026-12-22

**This is an engineering first pass, not legal advice.** No practice profile, OSS policy or named approver was configured for the legal review tool, and the legal research services it uses could not be reached from the build environment. Everything marked "needs counsel" must be reviewed by a lawyer before the next release is published.

- **Product licence:** Apache-2.0 (LICENSE), published as source on GitHub.
- **Deployment model:** a distributed binary. Linux AppImage and `.deb` are released now; Windows, macOS and Android builds are planned. Distribution is what triggers copyleft obligations.
- **Scope:** the Rust engine (`libhds_bridge.so`, `hds-runtime`), the Flutter app and its Dart packages, fonts and icons, and the separately bundled Python runtime, Temurin JRE, Apache Spark and AppImage runtime.
- **Method:** `cargo metadata --locked --offline` over the closure of `hds_bridge` and `hds-service`, licence fields checked against the licence files in each crate; the non-dev closure of the app's `pubspec.yaml` with each package's LICENSE; `ldd`, `readelf` and `strings` on the built engine; the pinned Python runtime and wheels downloaded and hash-checked. The Spark tarball and the JRE were not downloaded: their jar list comes from Spark's published `LICENSE-binary`. Licence rules below are from model knowledge of the licence texts and steward guidance [model knowledge — verify].

## Counts

| Family | Packages |
| --- | --- |
| Permissive (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, BSL-1.0, CDLA-Permissive-2.0, PSF) | 640 |
| Weak copyleft (MPL-2.0, LGPL-2.1, EPL, CDDL, OFL-1.1) | 18 |
| Strong copyleft (GPL-2.0 with exceptions, AGPL-3.0) | 2 |
| Public domain (SQLite, CC0) | 2 |
| Non-OSI source-available (SSPL, BUSL, Elastic, Commons Clause) | 0 |
| Unknown | 1 (the logo) |

## Risk register

| # | Issue | Dependency | Licence | Obligation | Risk | Remediation | Needs counsel |
| --- | --- | --- | --- | --- | --- | --- | --- |
| L1 | An AGPL-3.0 library was shipped inside the bundled Python | Berkeley DB 6.0.19, statically linked into CPython's `_dbm` module (python-build-standalone) | AGPL-3.0-only | Source of the AGPL component and of the work that links it must be offered to recipients | High (for 0.2.0-alpha.1 as published) | **Done:** `bundle_python.sh` no longer ships `_dbm`; Python's `dbm` falls back to its pure-Python store, and the app never uses it. Copies already published still contain it: counsel to decide whether a source offer for BDB 6.0.19 is needed for them. | Yes |
| L2 | No source offer for the JRE | Eclipse Temurin 17 JRE (`jre/`) | GPL-2.0-only WITH Classpath-exception-2.0 | Distributing the binary requires the corresponding source to accompany it or a written offer (GPL-2.0 §3) | High | Publish the matching Adoptium source archive as a release asset beside each release, or add a written offer to NOTICE. **Owner decision:** a written offer is a 3-year commitment. | Yes |
| L3 | libgit2's licence was recorded as the crate's MIT/Apache | `libgit2-sys` 0.18.9 (vendored libgit2 1.9.8), statically linked into `libhds_bridge.so` | GPL-2.0-only with the libgit2 linking exception; LibXDiff LGPL-2.1-or-later | The exception permits linking. Static LGPL linking requires that users can relink, which a public source repository satisfies, plus licence texts | Medium | **Done:** `scripts/release/licence-overrides.json` records the real licence, the policy accepts both licences for `libgit2-sys` only (its `accept` list), and NOTICE now names LibXDiff. **Done (2026-12-23):** `third_party.py` adds the licence files of code vendored inside crates, so libgit2's `COPYING` (GPL-2.0 text, linking exception, and the LGPL-2.1 text that covers LibXDiff) is in the notices. Checked by `scripts/release/test_third_party.py` (the notices contain the linking exception and the LGPL text), run in the local verification of 2026-12-23. **Open for counsel:** whether static LGPL linking in a combined work is satisfied by the public source repository. | Yes (static LGPL in a combined work) |
| L4 | AppImage runtime not listed | AppImage type 2 runtime (static libfuse3, squashfuse, musl, zstd) | MIT, with libfuse LGPL-2.1 | Licence texts. Static LGPL linking: provide the means to relink (source of the runtime) | Medium | **Done:** NOTICE names it. **Open:** pin the runtime to a tagged build instead of "continuous", archive its sources, and add it to the SBOM and notices. | Yes |
| L5 | Licence texts of bundled C/C++ code missing from the notices | DuckDB's third-party code (mbedtls, re2, fmt, zstd, lz4, brotli, snappy, thrift, utf8proc and others); webpki's Chromium-derived files | Apache-2.0, BSD, MIT, Zlib, BSL-1.0 | Permissive licences require their notices and texts in binary distributions | Medium | **Done (2026-12-23):** `third_party.py` adds, after each crate, the licence files found below its top folder and inside its source archives, and, for a vendored library with no licence file, the licence comments of its sources (DuckDB's archive carries no `third_party/*/LICENSE` files; its libraries state their licences in source comments). `check` fails on a library whose sources point at a licence text they do not carry unless it is reviewed in `REVIEWED_TEXT_GAPS`. **Done (2026-12-23):** the three gaps found in DuckDB's archive are closed with upstream texts kept in `scripts/release/licence-texts/` (`ADDED_TEXTS` in `third_party.py`, each pinned to a tagged upstream URL and a SHA-256 that `check` verifies): RE2's BSD-3-Clause `LICENSE` (The RE2 Authors), Zstandard 1.5.6's BSD-3-Clause `LICENSE` (Meta Platforms, Inc. and affiliates; zstd is dual BSD/GPLv2 and is used under BSD), and, for the Parquet code that the Thrift compiler generates from Apache Parquet Format's `parquet.thrift`, that file's Apache-2.0 header and the project's `NOTICE`. The only remaining reviewed gap is libgit2's `deps/xdiff`, covered by libgit2's `COPYING`. `check` now reports gaps as open, covered and not reviewed (0 open for this release). Checked by `scripts/release/test_third_party.py` (16 tests: the RE2 and Zstandard sections hold the full BSD text, the Parquet section the Apache header and NOTICE, and no gap is open), run in the local verification of 2026-12-23. **Open:** `check` itself still accepts a gap marked "Open:" and ignores a stale added text; only the test catches them (ISSUE_REGISTER HDS-135). The cited parquet-format tag (2.10.0) is not shown to be the version DuckDB's code was generated from; the header and NOTICE are the same across versions. | No |
| L6 | Python runtime's linked libraries not credited | OpenSSL 3.5, libffi, ncurses, libedit, Tcl/Tk, xz, bzip2, zlib, SQLite, mpdecimal, expat, libuuid, X11/xcb | Apache-2.0, MIT, BSD, TCL, Zlib | Licence texts with the binary | Medium | **Done:** THIRD_PARTY_PYTHON.txt no longer claims the texts are in the bundle, and names the libraries. **Open:** ship the texts (python-build-standalone's `full` archive carries them). | No |
| L7 | Bundled Python packages listed by name only | pyzmq's bundled libzmq (MPL-2.0) and libsodium (ISC); numpy's OpenBLAS and libgfortran; pyarrow's C++ libraries; debugpy's vendored pydevd (some EPL-1.0 files) | Mixed permissive and weak copyleft | Licence texts; MPL-2.0 and EPL source location for unmodified files | Low | Copy each wheel's `licenses/` folder into the notices. Confirm the debugpy wheel pinned in the lock (its hash is a platform wheel). | No |
| L8 | Spark's CDDL and EPL jars | `javax.transaction`, `javax.servlet-api` (CDDL-1.0/1.1), `jakarta.*`, `hk2-*` (EPL-2.0) inside Apache Spark 4.2.1 | CDDL, EPL-2.0 | Unmodified binaries: licence texts and where to get the source | Low | `bundle_spark.sh` keeps Spark's `LICENSE`, `NOTICE` and `licenses/`. Add Spark to the SBOM. | No |
| L9 | MPL-2.0 crate | `option-ext` 0.2.0 (via `directories`) | MPL-2.0 | Unmodified: licence text and source location | Low | Already in the notices; make sure the entry has the source URL. | No |
| L10 | Fonts | Inter, JetBrains Mono | OFL-1.1 | Ship the licence; don't sell the fonts alone; reserved font names apply only to modified fonts | Low | Shipped with OFL texts. Record exact versions in the SBOM (now "4" and "2"). | No |
| L11 | Material Icons not credited | `MaterialIcons-Regular.otf` (Flutter) | Apache-2.0 | Notice | Low | **Done:** NOTICE names it. Add to the notices file. | No |
| L12 | Crates without a licence file get a generic text | `duckdb`, `flutter_rust_bridge`, `dart-sys`, `jni`, `objc2-*` and a few more | MIT OR Apache-2.0 | MIT requires the copyright line | Low | Add each crate's copyright line from its repository to the notices. | No |
| L13 | Logo provenance unknown | `branding/handuforge/*` and every icon made from it | Unknown (owner supplied) | Copyright in the artwork must belong to, or be licensed to, the owner | Medium | Get a written statement from the owner of who made the logo and that the rights are assigned or licensed. NOTICE now says the name and logo are not licensed under Apache-2.0. | Yes |
| L14 | Name and logo | "handuFORGE", "Handu Corporation" | Trademark | None by licence | Not assessed | **No trademark clearance was done.** Similar marks (for example other "FORGE" products in software) may exist. Commission a clearance search before wider marketing. | Yes |
| L15 | GPL-licensed system libraries on the user's machine | GTK, glib (LGPL) | LGPL-2.1+ | Dynamic linking to the system copy: none for us | Low | None. | No |

No non-OSI source-available licence (SSPL, BUSL, Elastic, Commons Clause) was found. No dependency changed to such a licence at the pinned versions.

## Privacy and data

- The app collects nothing and sends nothing to Handu Corporation (PRIVACY.md). There is no account, telemetry or crash reporting, so no data-processing agreement or controller registration follows from the app itself.
- The update check reaches GitHub, which sees the IP address and the app's version. PRIVACY.md says so.
- Export control: the app uses standard cryptography (TLS through rustls and aws-lc, Argon2id, XChaCha20-Poly1305, Ed25519) and is published as open source. Whether a mass-market or publicly-available exemption applies to binary downloads is a question for counsel. Needs counsel.

## Documents

| Document | State |
| --- | --- |
| LICENSE (Apache-2.0) | Present, unchanged |
| NOTICE | Updated: trademark sentence, LibXDiff, Flutter, Material Icons, the bundled runtimes |
| THIRD_PARTY_NOTICES.txt | Generated at release by `scripts/release/third_party.py`; L3 and L5 closed on 2026-12-23 (engineering; L3 still needs counsel); L12 still open |
| SBOM (CycloneDX) | Generated at release; misses the bundled runtimes (L4, L8) and exact font versions |
| PRIVACY.md | New |
| SECURITY.md | Present; reporting by GitHub private advisory |
| CONTRIBUTING.md, CODE_OF_CONDUCT.md | Present. Contributions are under Apache-2.0 §5 (inbound = outbound); no CLA. Whether to add a DCO sign-off is an owner decision. |

## Approvals needed

1. Counsel: L1 (already-published copies), L2, L3, L4, L13, L14 and export control.
2. Owner: whether to publish JRE sources with each release or give a written offer (L2); the logo provenance statement (L13); whether to commission a trademark search (L14).
