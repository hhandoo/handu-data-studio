# Testing

| Layer | Where | Run |
| --- | --- | --- |
| Rust unit/integration | `crates/*/src/**` `#[cfg(test)]` | `cargo test --workspace` |
| Dart packages | `packages/*/test` | `flutter test` in each package |
| App widget tests (FakeEngine) | `apps/desktop/test` | `cd apps/desktop && flutter test` |
| End-to-end through the real Rust engine | `apps/desktop/integration_test` | `xvfb-run flutter test integration_test -d linux` |
| Fixtures | generated in tests into temp dirs | — |

## What is covered

- **core**: path resolution, network policy matrix (offline / update checks / DB block), redaction.
- **metadata**: fresh migration, upgrade with pre-migration backup and row preservation, failed migration rollback leaves the original intact, newer schema refused, preferences and recent projects.
- **project**: create/open/rename, refuse overwrite, missing folder recovery, integrity issues, Save As copy (WAL-safe), saved queries and history, newer format refused.
- **credentials**: session vault round trip, secret redaction, reference format.
- **updater** (35 tests): semver/channel selection, drafts and malformed tags skipped, artifact name parsing for every package kind, platform matching, signed-manifest verification (valid, tampered manifest, wrong key, bad encodings, duplicate/path entries), download verification with mock HTTP (hash mismatch deletes file, size limit, untrusted host refused, offline refused, no key refused, cancellation), schedule/skip/remind logic, AppImage replacement keeps `.previous`.
- **file_engine** (26 tests): detection by magic bytes, CSV/TSV/Parquet/JSON/JSONL paging, sort, search, filters, profile, Unicode, 1,500-column CSV, corrupted Parquet error, sort-column injection rejected, interrupt cancels a long query, `httpfs` cannot be auto-installed, spreadsheet header modes/types/formulas/errors, text paging with long lines.
- **data_grid**: page cache, de-duplicated loads, LRU eviction, reset generation, errors.
- **sql_editor**: tokenizer (strings, comments, dollar quotes, numbers, keywords).
- **app**: startup, CSV opened in paged grid with sort and close releasing native handles, unsupported files explained, SQL console success and error, offline switch, update prompt offering all four choices without installing.

## Performance tests

`tests/performance` is reserved for repeatable benchmarks (large CSV/Parquet paging latency, grid frame times). Not yet automated; see DEVELOPMENT_STATUS.md.
