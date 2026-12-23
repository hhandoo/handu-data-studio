# SQL Studio

SQL Studio is a multi-tab SQL editor. Each tab runs against one target:

- **Local DuckDB:** the tab's own in-memory DuckDB session, for local files. Its tables are private to the tab.
- **An open connection** from the Connection Manager, in the session's current database.

Decision record: [ADR-0016](../adr/0016-sql-studio.md).

## Pieces

| Piece | Where | Role |
| --- | --- | --- |
| Tokenizer, statement ranges, data-change check, formatter, completion | `packages/sql_editor` (`tokenizer.dart`, `statements.dart`, `classify.dart`, `formatter.dart`, `completion.dart`, `signature.dart`) | Pure Dart, run per keystroke, unit-tested in the package |
| `Driver::explain_sql` | `crates/connectors` | Plan-only statement per engine, or none |
| `explain_sql`, `sql_session_catalog`, `clear_query_history`, `save_query(target)` | `crates/bridge/src/api` | FFI surface |
| History for connection queries | `execute_on_connection` | Records `ok` / `error` / `cancelled` under the connection id when a project is open |
| `SqlStudioController`, `SqlStudioTab`, `StatementRun` | `apps/desktop/lib/src/sql_studio/sql_studio_controller.dart` | Tabs, targets, runs, catalogs, library |
| `SqlCodeEditor` | `sql_code_editor.dart` | `TextField` with highlighting, the completion list and the signature hint |
| `SqlStudioPage` | `sql_studio_page.dart` | Library panel, tab strip, toolbar, results |

## Running

| Action | Keys | What runs |
| --- | --- | --- |
| Run | Ctrl/⌘+Enter | The selected statements, else the statement at the cursor |
| Run all | Ctrl/⌘+Shift+Enter | Every statement (or the selected ones) |
| Explain | Ctrl/⌘+E | The plan of the current statement; nothing is executed |
| Cancel | Esc | Interrupts the running statement; the rest are skipped |
| Format | Ctrl/⌘+Shift+F | Re-lays out the selection or the whole text |
| Save | Ctrl/⌘+S | Saves to the project: a new saved query, or changes to the open one |

The statement at the cursor is the last statement that starts at or before it. A cursor just after a `;`, or on the blank line below a statement, therefore means that statement.

### Reading SQL like the target database

Statements are split, checked, formatted and highlighted with the lexical rules of the tab's target (`SqlDialect`, from the session's driver; Local DuckDB uses DuckDB's). They follow the engine's splitter (`hds_file_engine::sql_text`):

| | DuckDB, PostgreSQL | MySQL, MariaDB | SQLite |
| --- | --- | --- | --- |
| `'…'` | doubled `''` | doubled `''` and `\'` | doubled `''` |
| `"…"` | name | string | name |
| `` `…` `` / `[…]` | operators | `` `…` `` name | names |
| `E'…'` | backslash escapes | – | – |
| `/* */` | nested | not nested; `/*!…*/` and `/*M!…*/` are code (and also read as comments for the confirmation, see below) | not nested |
| `--` | comment, ends at `\n` or `\r` | comment only before whitespace or a control character | comment |
| `#` | operator | comment | operator |

So text the database runs is never painted as a comment or a string, and a statement hidden that way is a statement of its own in the run.

### Confirming changes

On a writable connection, a run whose statements may change data or structure asks first ("Change the database?"), naming the kinds. The check (`sqlChangeKinds`) fails safe:

- A statement passes without asking only when it is of a kind known to only read (`SELECT`, `WITH … SELECT`, `SHOW`, `DESCRIBE`, plain `EXPLAIN`, `VALUES`, `TABLE`, transaction control, session settings such as `SET search_path`, reading SQLite pragmas) and holds no data-changing verb. Plain `INSERT` and `CREATE TABLE` / `VIEW` / `INDEX` / `SCHEMA` only add and do not ask.
- Everything else asks, among them `PREPARE` / `EXECUTE`, `EXPLAIN ANALYZE` (it runs the statement), MariaDB `ANALYZE DELETE`, `CREATE OR REPLACE`, `CREATE TRIGGER` / `FUNCTION` / `PROCEDURE`, `COPY`, `LOAD`, `CALL`, `DO`, `MERGE`, `ATTACH`, `INSTALL`, MySQL server statements (`BINLOG`, `CLONE`, `UNINSTALL`, `RESTART`, `STOP`, `CHANGE REPLICATION …`, `SIGNAL`), `SELECT … INTO`, `INSERT OR REPLACE` and upserts, other `SET`s, unknown statement kinds, and statements with an unterminated quote or comment.
- `EXPLAIN` with an option list asks unless the list holds only known plain options (`VERBOSE`, `COSTS`, `BUFFERS`, `FORMAT JSON`, …): PostgreSQL also reads a quoted option name, so `EXPLAIN ("analyze") DELETE …` runs the `DELETE`. `CREATE SCHEMA` with schema elements (`CREATE TRIGGER`, `GRANT`) asks. SQLite pragmas that can be set (`user_version`, `journal_mode`, `foreign_keys`, `schema_version`, `page_size`, `encoding`) pass only when they have no argument: `PRAGMA name(value)` sets them like `PRAGMA name = value`.
- On PostgreSQL, MySQL and unknown targets the statement is also read as a server setting or version may read it, and every check above applies to those readings too (anywhere in a statement, not only its first word): with the other backslash rule for plain strings (MySQL `NO_BACKSLASH_ESCAPES`, PostgreSQL `standard_conforming_strings = off`), and on MySQL with versioned executable comments (`/*!NNNNN …*/`, `/*M!…*/`) read as ordinary comments that end at the first `*/`, as a server older than the version (or MySQL for `/*M!`) skips them. A statement in such a reading that the target reading does not have asks also when its kind is unknown. A statement with an unterminated quote in such a reading does not count, so ordinary strings with a backslash do not ask; a string with a backslash before a quote, followed by `;` and more text, may ask.
- A MySQL server may run some versioned comments and skip others in the same text (MySQL 8 runs `/*!50000 …*/`, skips `/*!99999 …*/` and every `/*M!…*/`; a skipped one may hold one nested `/* */`). So on MySQL a versioned comment whose body, up to its first `*/`, holds a quote or backtick that does not close inside it, a comment (`/*`, `#`, `--`) or a `;` asks ("a MySQL versioned comment that may hide code"). Otherwise every combination of run and skipped versioned comments in a statement is checked with every check above (more than 8 in one statement asks). Plain dump headers such as `/*!40101 SET NAMES utf8mb4 */` and hints such as `/*!40001 SQL_NO_CACHE */` still pass.
- A data-changing verb before a parenthesis still counts (MySQL 8 takes `UPDATE (t) SET …`); only `TRUNCATE(x, d)`, a MySQL number function, is read as a function call.
- The statement is also read with every other dialect's rules; there, a reading that splits off a statement starting with a data-changing keyword (or `EXPLAIN ANALYZE`, `CREATE OR REPLACE`) counts too. This covers gaps between this check and the engine's splitter; a change past the first word of a statement that only another dialect's rules split off is not seen.
- On Local DuckDB (the tab's in-memory database) changes to its own tables do not ask, but statements that read or write files or fetch extensions (`COPY`, `EXPORT`, `IMPORT`, `ATTACH`, `INSTALL`, `LOAD`) ask first ("Use files on this computer?"), with the same checks for hidden statements.
- Functions called from a query (`SELECT purge()`) can change data and are not recognised.

Formatting re-lays out only when the result reads as the same tokens (with every dialect, when the target is not known); otherwise the text is left as written, so formatting never moves code into a comment or out of one.

Statements run in order, each with its own result tab:

- rows, in the virtualised grid;
- "N rows affected";
- a plan, as text;
- an error.

The first error stops the run, and later statements show "Not run". After a run that changed the schema (a statement that returned no rows), the tab reloads its completion catalog.

## Completion

The list opens while typing a name or after `.`, and on Ctrl+Space. Up and Down choose, Enter or Tab insert, and Esc closes it.

- After `FROM`, `JOIN`, `INTO`, `UPDATE` or `TABLE` it offers relations and schemas.
- After `alias.` or `table.` it offers that relation's columns; after `schema.`, that schema's relations.
- Otherwise it offers columns of the relations the statement names, then relations, then keywords.

There is no completion inside strings, comments or quoted identifiers. Names that need quoting are inserted quoted.

## Signature help

Inside the parentheses of a known function call, a hint above the caret shows its parameters, with the one under the cursor underlined. Other overloads are counted ("+1"), and the best fit for the number of arguments typed comes first. Commas and parentheses in strings and comments are ignored, and the innermost call wins. Escape hides the hint until the cursor leaves that call.

The functions known:
- a short, curated list of common built-ins per engine (`builtinSqlFunctions`): aggregates, `coalesce`, `nullif`, string and rounding functions, plus dialect ones such as `date_trunc`, `strftime`, `date_format` or `group_concat`. It is not every function of the engine;
- on PostgreSQL connections, the database's own functions with the argument lists PostgreSQL reports. The other connectors list routines without arguments, so they are not included.

## History and saved queries

Both are project features. Without a project, queries still run but nothing is kept.

- **History** lists the latest 500 entries with their target, time, duration, row count and status. Opening one puts its SQL in a new tab on the same target. "Clear history…" asks before deleting.
- **Saved queries** remember their target. Opening one focuses its tab if it is already open. Tabs show a dot when they have unsaved changes, and closing such a tab asks first.

## Limits

- Results are bounded by the row limit (100 to 100,000 rows) and kept in memory.
- Full-result export ignores the row limit:
  - On Local DuckDB, the statement runs again straight to the file (CSV, Parquet or JSON Lines).
  - On a connection, the query runs again and its rows stream to a CSV or JSON Lines file (`hds_connectors::export_query`). Nothing is collected in memory.
  - Only one query that reads is accepted (it must pass the read-only guard, whatever the connection's mode), and read-only connections export inside a read-only transaction.
  - Parquet is not offered for connections, because their rows arrive as text.
  - Values are written whole. The grid shortens long text (4,096 characters) and binary values (32 bytes) for display; exports, pipeline Copy activities and recipe table sources do not (HDS-058). Binary values that are not UTF-8 are written as `\x` and the bytes in hex.
  - JSON Lines writes numbers and booleans for numeric and boolean columns, and strings otherwise.
  - The export can be cancelled. It does not use the connection's query timeout, so a long export is not cut off.
  - As everywhere, an existing file is replaced only after confirmation, and a failed or cancelled export leaves it as it was.
- Open tabs are restored on launch with their title, text, target and row limit, but without results (ADR-0019). Restoring never connects: a tab whose connection is closed waits for the user to connect. A restored tab is no longer linked to the saved query it came from.
- Completion knows names, not types. Signature help covers a curated list of built-ins, and the database's own functions on PostgreSQL only.
