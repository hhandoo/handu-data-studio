# Testing

| Layer | Where | Run |
| --- | --- | --- |
| Rust unit/integration | `crates/*/src/**` `#[cfg(test)]` | `cargo test --workspace` |
| Dart packages | `packages/*/test` | `flutter test` in each package |
| App widget tests (FakeEngine) | `apps/desktop/test` | `cd apps/desktop && flutter test` |
| End-to-end through the real Rust engine | `apps/desktop/integration_test` | `xvfb-run flutter test integration_test -d linux` |
| Connectors against real servers | `crates/connectors` (`#[ignore]`d tests) | see below |
| Fixtures | generated in tests into temp dirs | — |

## What is covered

- **core**: path resolution, network policy matrix (offline / update checks / DB block), redaction.
- **metadata**: fresh migration, upgrade with pre-migration backup and row preservation, failed migration rollback leaves the original intact, newer schema refused, preferences and recent projects.
- **project**: create/open/rename, refuse overwrite, missing folder recovery, integrity issues, Save As copy (WAL-safe), saved queries and history, newer format refused.
- **credentials** (11 tests): session vault, secret redaction, reference format; sealing round trip, wrong passphrase, tampering, fresh nonces/salts, hostile KDF parameters refused; encrypted credential file create/lock/unlock/delete, 0600 permissions, no plaintext in the file, passphrase change re-encrypts, swapped entries refused.
- **metadata** connections: profile CRUD, credential-store validation, unique copy names, nested folders, cycle refusal, folder deletion keeps connections.
- **connectors** (19 tests, 3 need servers): read-only guard, settings validation, network policy refusing remote but not file drivers, TLS config building; SQLite and DuckDB metadata, describe, preview, limits, read-only and missing files; import/export with and without sealed passwords, invalid files written nothing, duplicate naming. With servers: PostgreSQL and MySQL/MariaDB end to end (metadata, limits with cancellation, scripts, errors, auth failure, read-only, query timeout, cancellation from another thread), PostgreSQL TLS require and verify-full refusing a self-signed certificate.
- **updater** (35 tests): semver/channel selection, drafts and malformed tags skipped, artifact name parsing for every package kind, platform matching, signed-manifest verification (valid, tampered manifest, wrong key, bad encodings, duplicate/path entries), download verification with mock HTTP (hash mismatch deletes file, size limit, untrusted host refused, offline refused, no key refused, cancellation), schedule/skip/remind logic, AppImage replacement keeps `.previous`.
- **file_engine** (26 tests): detection by magic bytes, CSV/TSV/Parquet/JSON/JSONL paging, sort, search, filters, profile, Unicode, 1,500-column CSV, corrupted Parquet error, sort-column injection rejected, interrupt cancels a long query, `httpfs` cannot be auto-installed, spreadsheet header modes/types/formulas/errors, text paging with long lines.
- **data_grid**: page cache, de-duplicated loads, LRU eviction, reset generation, errors.
- **sql_editor**: tokenizer (strings, comments, dollar quotes, numbers, keywords).
- **connections UI** (6 widget tests): empty state, editor test (failure and success) and save with vault password, password prompt on connect, navigator database → schema → groups → objects, details with data preview and columns, delete confirmation, folders and tag/favorite filters, duplicate, status bar session count. End-to-end: SQLite profile through the real engine, metadata, read-only refusal, export never overwriting, import, encrypted credential file.
- **app**: startup, CSV opened in paged grid with sort and close releasing native handles, unsupported files explained, SQL console success and error, offline switch, update prompt offering all four choices without installing.

## Database servers

Server-dependent connector tests are `#[ignore]`d and skip politely without configuration:

```
HDS_TEST_PG="host=127.0.0.1 port=5432 user=hds password=… dbname=hds_test" \
HDS_TEST_MYSQL="host=127.0.0.1 port=3306 user=hds password=… dbname=hds_test" \
cargo test -p hds-connectors -- --include-ignored
```

The TLS test expects PostgreSQL with `ssl=on` and a certificate not trusted by the system. The MySQL user needs `PROCESS` to cancel queries. CI (`connectors-servers` job) runs them against PostgreSQL 16 (TLS), MySQL 8.4 and MariaDB 11.4 containers. They were verified locally against PostgreSQL 16 and MariaDB 10.11.

## Performance tests

`tests/performance` is reserved for repeatable benchmarks (large CSV/Parquet paging latency, grid frame times). Not yet automated; see DEVELOPMENT_STATUS.md.
