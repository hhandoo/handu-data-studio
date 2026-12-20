# ADR-0030: Lineage: a graph built from what the project already holds, every link labelled observed, declared or inferred, and SQL read only by a parser

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

The second part of Phase 9 (governance) is lineage. The plan asks for:
- source-to-target mappings, and pipeline, notebook and data model lineage;
- column-level lineage "where reliably derivable";
- interactive lineage views that connect databases, files, transformations, pipelines, notebooks, intermediate datasets, warehouse tables and downstream outputs;
- for arbitrary Python notebook code, declared inputs and outputs, and observable execution metadata where possible;
- a clear distinction between verified lineage and lineage that is inferred or incomplete.

The project already holds most of the facts:
- pipeline definitions, and run history with the definition that ran (ADR-0019, ADR-0026);
- Data Preparation recipes and their inputs;
- warehouse load history, views and external tables (ADR-0024);
- data models (ADR-0016);
- the catalogue of assets with portable keys (ADR-0029).

What it lacks is a record of what notebooks read and write, and a place for links the app cannot see.

Constraints:
- **Never fabricate.** A link must say how it is known. A guess must not look like a fact, and a gap must be shown, not hidden.
- **No network, and nothing run to find out.** Lineage must not open connections, run queries or execute code. It reads files, the project database, the local warehouses' own metadata and the run history.
- **Never log SQL text** (CLAUDE.md rule 4). Load history must not start keeping query text.
- **Preserve user data.** The project database changes only through `hds_metadata::migrate`, with a backup and an upgrade test. Notes people write are kept in the project's catalogue files, which other windows and Git also change.

## Decision

1. **Lineage is a module of `hds-governance`** (`hds_governance::lineage`). It builds one graph for a project from:
   - pipelines, with the newest successful attempt of each activity in their last 20 runs;
   - recipes;
   - each local warehouse's load history (the newest 500 loads), views and external tables;
   - physical data models;
   - what notebooks were seen to read and write;
   - links declared in the catalogue.

   The bridge gathers these inputs, keeps the last graph per project in memory, and converts DTOs. A graph is built again when the person opens the Lineage view, presses Rebuild or Show Lineage, and after a declaration, a catalogue refresh or a notebook observation.

2. **Nodes and edges.**
   - Nodes are catalogue keys (ADR-0029). Pipelines, recipes and notebooks are *process* nodes. A table that a pipeline run keeps in its own DuckDB session has the key `run:<pipeline>/<table>`; it belongs to no catalogue.
   - Edges go from data to a process, and from a process to data. Views, loads, model tables and declared links connect data to data.
   - A node the catalogue does not hold is still shown, marked "not in the catalogue". A missing asset is marked missing.

3. **Every edge has an evidence level**, and keeps every way it is known (`via`), with the time it was last seen when there is one:
   - **Observed**: the app did it, and recorded exactly what it touched. Examples: a warehouse load from a file; a pipeline Copy or Run recipe activity whose newest successful attempt ran the same kind of activity as now; a notebook's `hds.table` read or `hds.write`.
   - **Declared**: written down, not seen. Examples: a recipe's inputs, a Run recipe activity's recipe, an external table's files, a Copy activity that has not run, and links people declare in the catalogue.
   - **Inferred**: read from SQL text by a parser, or matched by name. Examples: views, SQL activities, Copy queries, a query load's tables, a notebook's `hds.sql` reads and SQL cells, and a model table that matches a catalogued table of the same name and engine.

   When several sources give the same edge, the strongest level is shown and all reasons are listed. An exact notebook observation is not replaced by a later one read from SQL.

4. **SQL is read by `sqlparser`** (Apache-2.0, version 0.64), in a new module `hds_file_engine::sql_refs`. It is used with the dialect of each engine: PostgreSQL, MySQL (also MariaDB), SQLite, DuckDB, or a generic dialect.
   - It returns, for each statement, the tables read and written and the files read and written (DuckDB `read_csv`, `read_parquet`, `COPY … TO`).
   - Common table expressions are not tables. A table written earlier in the same script is not an input.
   - Text that cannot be parsed is reported with its statement number, and the edge's node gets a note that tables may be missing. Scripts over 1 MB are not read.
   - Names resolve against what the catalogue holds, ignoring letter case. Default schemas: `public` for PostgreSQL, `main` for DuckDB and the warehouse; a two-part name is database and table for MySQL and SQLite.

5. **Column lineage only where it is certain.** Column flows are kept only for a single `SELECT` whose columns can each be traced to one table:
   - no column may come from a subquery, a common table expression or a set operation;
   - an unqualified column needs exactly one table in `FROM`;
   - `*` expands only to the columns the catalogue knows.

   Each flow says whether the column is copied as is, or computed from the source. Recipe column lineage is not derived. Neither is lineage through Python code.

6. **Notebooks.** The bridge records each `hds.table` read, `hds.sql` read and `hds.write`, and what each successful SQL cell reads and writes, in the project database. It stores the notebook, the direction, the asset key, a short detail with no SQL text, the first and last time, and a count. SQL is parsed when the cell runs, and only the table names are kept.
   - Python code itself is never read for lineage.
   - A notebook with nothing seen and nothing declared gets a note that says so, and that inputs and outputs can be declared.

7. **Declared links are kept with the catalogue notes**: `upstream` and `downstream` key lists on an asset's annotation in `catalog/assets.json`.
   - The fields are optional, so version 1 of the file is unchanged, and older builds keep them through the existing `extra` field.
   - They are checked as catalogue keys: at most 50 in each list, sorted, no duplicates, and never the asset itself.
   - They are changed under the same lock as the other notes, so a declaration keeps the description and the other notes, and the other way round.

8. **Load history describes its source without SQL.** A query load is now recorded as `query reading "schema"."table", file '<path>'` (quoted), or `query reading nothing`. A query that cannot be parsed is recorded as `query`, and the graph notes that its inputs were not recorded. Files staged by a notebook's `hds.write` are left out, because the notebook's own observation covers them.

9. **Project migration 3** adds `lineage_observed (process, direction, asset, detail, first_at, last_at, times)`, keyed by process, direction and asset, with an index on the asset. It is backed up and tested like migrations 1 and 2.

10. **The Lineage view** is a tab of the Catalogue workspace, between Assets and Glossary:
    - The graph shows the focus asset with up to 10 steps upstream and downstream (2 by default), and at most 150 nodes, nearest first.
    - Upstream is on the left. Within a column, nodes are ordered to keep linked nodes level.
    - Observed edges are solid, declared edges dashed and inferred edges dotted, with a legend.
    - Nodes with notes show a warning mark. Uncatalogued nodes are in italics, and process nodes are rounded.
    - A marker on a node's side shows there is more beyond the shown depth. Tapping it, or Focus Here, makes that node the focus.
    - The details panel lists where the selected node comes from and what it feeds, each with its evidence, reasons and time, and its notes.
    - Picking a column highlights its flows in both directions, the nodes they pass through, and dims the rest.
    - "Declare Lineage…" edits what an asset comes from and feeds, picking from the catalogue or typing a key.
    - An asset's details have a Lineage button.

## Consequences

- Lineage needs no new store of its own, except notebook observations. A project moved to another computer shows the same declared, recipe, pipeline, view and model links. Observed links depend on that computer's warehouses and run history.
- A graph is only as complete as the SQL the parser understands and the history kept (20 runs per pipeline, 500 loads per warehouse). Gaps are shown as notes, not filled in.
- Connection tables are linked by connection name, and only for connections saved on this computer. Nothing is opened to check them.
- One new direct dependency: `sqlparser` 0.64 (Apache-2.0, no network or I/O). It brings `recursive`, `stacker` and `psm` (MIT or Apache-2.0), which grow the stack instead of overflowing on deeply nested SQL; `psm` assembles a small platform routine at build time. It builds with Rust 1.89 (the MSRV) on Linux; Windows and macOS builds were not run (see `docs/development/dependencies.md`).

## Not verified here

- Windows and macOS: only Linux was run.
- Large projects: the graph is built in memory from every source. It was tested with small projects and a few hundred loads only.
- MySQL and MariaDB SQL: the parser's MySQL dialect is used, and its key resolution is covered by unit tests, but no pipeline against a MySQL or MariaDB server was traced end to end.
