# ADR-0020: Data Preparation reads spreadsheet sheets and database tables through session copies

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

ADR-0017 compiles a recipe to one DuckDB query. That works for the files DuckDB reads itself (CSV, TSV, Parquet, JSON, JSON Lines). Phase 3 also asks for two more kinds of source:

- a sheet of an Excel or OpenDocument workbook;
- a table or view of a database connection.

DuckDB cannot read either one here:

- its Excel extension is not bundled, and extensions are never downloaded at runtime (network policy);
- remote databases are reached only through `hds-connectors`, with the user's profile, credentials and read-only rules.

Constraints:

- one query per recipe must stay, so previews and full runs still run the same text (ADR-0017, decision 3);
- no credentials and no rows go into the recipe file;
- reading a table must respect the connection's read-only setting and be cancellable;
- older apps must not misread recipes that use the new sources.

## Decision

1. **Stage a copy, then query it.** Before a check, preview, count or run, `hds_prep::stage_sources` copies each spreadsheet or table source into a temporary table `hds_stage_<recipe>_<source>` of the recipe's analytics session (`hds_file_engine::stage`). The compiled query reads `SELECT * FROM "hds_stage_…"` in that source's CTE. Everything after the CTE is unchanged.
2. **Sheets** are read with calamine, using the same type inference as the Data Explorer (`Workbook::page`).
3. **Tables** are read through the open connection's connector. The bridge's `ConnectionTables` runs `SELECT * FROM <quoted object>` (`hds_connectors::select_all_sql`) through `Connector::stream_query`, the path the SQL Studio export uses. So:
   - the statement passes the read-only check;
   - it runs in a read-only transaction where the driver has one;
   - `cancel_connection_work` stops it.
4. **Typed, without losing values.**
   - Rows are appended as text to a loading table.
   - Each column is then cast to the DuckDB type its source type maps to (BOOLEAN, BIGINT, DOUBLE, DATE, TIMESTAMP; anything else stays text).
   - A column with any value that does not cast stays text. The engine reports it in `StagedSourceDto.text_columns`.
5. **When copies are refreshed.** A copy is kept until its fingerprint changes:
   - for a sheet: path, sheet, size and modification time;
   - for a table: connection, database, schema and name.

   So a changed workbook is read again on its own. A database table is read once per session, until the user chooses **Read database tables again** (`prep_reload_sources`), because the app cannot cheaply tell that remote rows changed.
6. **Recipe format 2.** A source may carry `sheet` (text) or `table` (`connection_id`, `database`, `schema`, `name`).
   - `Recipe::required_format` saves a recipe as format 2 only when one of its sources uses them, so recipes with file sources stay format 1 and still open in older apps.
   - Apps that only know format 1 refuse format 2 files rather than misread them (ADR-0017).
7. **Transparent queries.** "Show the query" and "Open in SQL Studio" put a comment above the query that names each `hds_stage_…` table and what it is a copy of, because those tables exist only in the recipe's session.

## Consequences

- Previews and runs still share one query, and the copy is what both read. A long recipe over a remote table reads the table once, not once per preview.
- A copy holds the whole table in DuckDB's session memory (spilling to its temp directory). Very large remote tables take as long as a full read. The read can be stopped, and nothing is written to the project. Pushing filters down to the remote database is not built.
- A recipe that reads a table needs its connection open. Otherwise the check reports "connect … first" on the source, and nothing else runs.
- Results may differ from a live query if the table changed after it was read. The source panel says that the recipe reads a copy, and offers to read it again.
- The recipe file names the connection profile by id only. Exported recipes carry no host, user or password. On another machine they need a profile with the same id, otherwise they report the missing connection.
