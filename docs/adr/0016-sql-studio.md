# ADR-0016: SQL Studio: statement-by-statement runs and editor intelligence in Dart

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

Phase 3 of IMPLEMENTATION_PLAN.md adds SQL Studio:

- a multi-tab editor against any open connection or local DuckDB;
- schema-aware completion and a formatter;
- running the selection or the statement at the cursor, with cancel;
- multiple result sets;
- history and saved queries (G-04);
- export, and `EXPLAIN` where supported.

The engine already had:

- `Connector::execute_script`, which runs a whole script but returns only the last statement's rows;
- per-console DuckDB sessions (ADR-0013);
- project tables for saved queries and query history (with no UI);
- a statement splitter in Rust (`hds_file_engine::sql_text`).

Changing every connector to return one result per statement would touch the PostgreSQL and MySQL drivers, which can only be tested against live servers.

## Decision

1. **Statements run one at a time from the app.**
   - The editor splits the script and sends each statement through the existing calls, in the tab's own session: `run_sql` for Local DuckDB, `execute_on_connection` for a connection.
   - Each statement gets its own result. A run stops at the first error; later statements are marked "not run", because they may depend on it.
   - Cancel interrupts the running statement through the existing cancel calls and skips the rest.
   - Read-only enforcement, timeouts and network policy stay in the engine, per statement, as before.
2. **Editor intelligence lives in the `sql_editor` Dart package**, beside the tokenizer used for highlighting:
   - statement ranges (`splitSqlStatements`, `statementAt`), so "statement at cursor" needs no FFI round trip;
   - a layout-only formatter;
   - catalog-driven completion.

   These run on every keystroke, are pure functions, and are tested in the package. The Dart splitter follows the Rust splitter's rules: quotes, comments and PostgreSQL dollar quoting, where `$1` is a parameter and not a quote.
3. **The formatter changes only whitespace and the case of common keywords.**
   - Words often used as names (`key`, `first`, `range`, …) are never re-cased, because MySQL table names can be case-sensitive.
   - Tests check that the significant tokens are unchanged and that formatting is idempotent.
4. **`EXPLAIN` is built in Rust (`Driver::explain_sql`).**
   - Only for a single SELECT, WITH, VALUES, INSERT, UPDATE or DELETE.
   - Always plain `EXPLAIN` (`EXPLAIN QUERY PLAN` on SQLite), never `ANALYZE`, so nothing is executed.
5. **Completion catalogs.**
   - Local DuckDB: relations and columns come from `information_schema.columns` of the tab's session (`sql_session_catalog`), so tables the tab created are included. This query is not written to history.
   - Connections: relations come from the navigator calls (at most 50 schemas). Columns are described lazily, only for relations the current statement names.
   - Inserted identifiers are quoted when needed: double quotes, or backticks for MySQL and MariaDB.
6. **History and saved queries carry a target.**
   - `execute_on_connection` now records history under the connection id.
   - `save_query` takes the target; `clear_query_history` deletes history and keeps saved queries.
   - Clearing history and closing a tab with unsaved text both ask for confirmation.

## Consequences

- Results of connection statements are bounded by the row limit and held in Dart memory, as before. Full-result export is offered only for Local DuckDB, where the statement is re-run straight to a file. Export of connection results is shown as planned. (Added on 2026-12-19: rows stream from the connector to a CSV or JSON Lines file; see `docs/architecture/sql-studio.md`.)
- Statements in a script do not share a transaction unless the script opens one. The Local DuckDB session and the connection session persist between statements, so temporary tables and session state carry over, as they would in one script. A PostgreSQL read-only session already wraps each call in a read-only transaction.
- Completion uses only names; there is no type checking or function signature help yet.
