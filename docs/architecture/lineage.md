# Lineage (`hds-governance`)

The Lineage tab of the Catalogue workspace shows where an asset's data comes from and where it goes, and how each link is known.

- Engine: `crates/governance/src/lineage/` (graph building), and `crates/file_engine/src/sql_refs.rs` (reading SQL).
- Bridge API: `crates/bridge/src/api/lineage.rs`. Notebook observations are recorded in `crates/bridge/src/api/notebooks.rs`.
- UI: `apps/desktop/lib/src/catalog/lineage_controller.dart` and `lineage_view.dart`.
- Decision record: [ADR-0030](../adr/0030-lineage.md). Catalogue keys: [catalog.md](catalog.md).

## Where links come from

| Source | Link | Evidence | Shown as |
| --- | --- | --- | --- |
| Warehouse load from a file | file → table | Observed | "replace load" (or append, incremental, merge, scd2), with its time |
| Warehouse load from a query | each table in its SQL → table | Inferred | "merge load (tables read from its SQL)", with when it ran |
| Warehouse view | each table in its definition → view | Inferred | "the view's definition", with column flows |
| External table | its files → external table | Declared | "the external table's files" |
| Pipeline SQL activity | tables read → pipeline → tables written | Inferred | "SQL activity “X” reads it (from its SQL)" |
| Pipeline Copy activity | source table or query's tables → pipeline → destination | Inferred for the source; destination Observed after a successful run of the same activity, else Declared | "Copy activity “X” wrote it" / "writes it" |
| Pipeline Run recipe activity | recipe → pipeline → output file | Declared; output Observed after a successful run | "Run recipe activity “X” runs it" |
| Recipe | its input and joined or appended sources → recipe | Declared | "the recipe's input" |
| Notebook `hds.table` / `hds.write` | table → notebook / notebook → table | Observed | "hds.table in a notebook run (3 times)", with the last time |
| Notebook `hds.sql` | each table in the SQL → notebook | Inferred | "hds.sql in a notebook run (tables read from its SQL)" |
| Notebook SQL cell (when it succeeds) | each table and file it reads → notebook → each it writes | Inferred | "SQL cell in a notebook run (tables read from its SQL)" |
| Data model (physical) | model table → catalogued table with the same name and engine | Inferred | "designed in model “X” (same name)" |
| Declared in the catalogue | the listed assets → asset → the listed assets | Declared | "declared in the catalogue" |

- **Observed** means the app did it and recorded exactly what it touched.
- **Declared** means it is written down (a definition the app runs, or a person's declaration) but has not been seen.
- **Inferred** means it was read from SQL text by a parser, or matched by name.

When several sources give the same link, the strongest evidence is shown and all reasons are listed.

Pipelines use the newest successful attempt of each activity among the pipeline's last 20 runs, and only if the activity ran as the same kind of activity it is now. Disabled activities are left out. A Local DuckDB activity's tables are nodes keyed `run:<pipeline id>/<table>`.

Warehouses use the newest 500 loads each. Files that a notebook's `hds.write` staged are left out of load lineage, because the notebook's observation covers them.

## What is shown as incomplete

A node gets a note, shown with a warning mark, when:
- SQL could not be read: "SQL activity “X”: statement 2: … Tables it uses may be missing from the graph";
- a view's definition could not be read;
- a query load did not record its tables (its SQL could not be parsed when it ran);
- an activity uses a connection not saved on this computer;
- a pipeline or recipe file cannot be read;
- a notebook has nothing seen or declared: "Python code is not read for lineage. Reads and writes through the hds module are recorded when the notebook runs; other inputs and outputs can be declared here".

The graph has a note, shown above it, when a warehouse is busy or unreadable, or the run history cannot be opened.

## Reading SQL (`hds_file_engine::sql_refs`)

`read_refs(sql, dialect)` splits a script into statements and parses each with `sqlparser` 0.64.

| Engine | Dialect | Unqualified table | Two-part name |
| --- | --- | --- | --- |
| PostgreSQL | PostgreSQL | schema `public` | schema.table |
| MySQL, MariaDB | MySQL | the connection's database | database.table |
| SQLite | SQLite | database `main` | database.table |
| DuckDB, warehouse | DuckDB | schema `main` | schema.table |

For each statement it returns:
- the tables read;
- the tables written (INSERT, CREATE TABLE … AS, CREATE VIEW, UPDATE, DELETE, MERGE, COPY);
- the files read (`read_csv`, `read_parquet`, `read_json`, … and quoted paths in `FROM`);
- the files written (`COPY … TO`).

Common table expressions are not tables, and a table written earlier in the same script is not an input. A statement that cannot be parsed gives an error with its number, and the others are still read. Scripts over 1,000,000 bytes are not read.

**Column flows** are kept only for a single `SELECT` in which every output column can be traced:
- no subqueries, common table expressions, set operations or table functions feed it;
- a column without a table prefix needs exactly one table in `FROM`;
- `*` is expanded only to the columns the catalogue knows.

Each flow is either *copied as is* (`SELECT amount`, `SELECT o.amount AS total`) or *computed from it* (`SELECT amount * 2 AS doubled`). Recipes and Python give no column flows.

## Notebook observations

When a notebook cell calls the `hds` module, or a SQL cell runs, the bridge records:

| Call | Direction | Detail |
| --- | --- | --- |
| `hds.table("orders")` | read | `hds.table` |
| `hds.sql("SELECT … FROM orders")` | read, one row for each table in the SQL | `hds.sql` |
| `hds.write(df, "scored")` | write | `hds.write (replace)` or `hds.write (append)` |
| A SQL cell that succeeds | read and write, one row for each table or file in the SQL | `SQL cell` |

They are stored in the project database, in table `lineage_observed` (project migration 3). The columns are the notebook key, direction, asset key, detail, first and last time, and a count. The SQL text is never stored. A read named exactly is not replaced by a later one read from SQL. A recording that fails is logged as a warning without its content, and the cell is not affected.

## Declared lineage

"Declare Lineage…" on any node except a `run:` table edits two lists in the asset's catalogue notes:

```json
"warehouse:sales/main/big": {
  "description": "Orders over 100.",
  "downstream": ["file:reports/weekly.xlsx"],
  "upstream": [],
  "updated_at": "2026-12-20T10:00:00.000Z"
}
```

- Entries are catalogue keys: picked from the catalogue, or typed, such as `file:reports/weekly.xlsx`.
- Each list holds at most 50 keys, sorted, without duplicates. An asset cannot come from or feed itself.
- Saving the description and other notes keeps the lists, and declaring keeps the other notes.

## The graph around an asset

`lineage_graph(focus, up, down, rebuild)` returns the nodes up to `up` steps upstream and `down` steps downstream (each 0 to 10), breadth first in both directions, at most 150 nodes, nearest first.
- Upstream walks only from nodes at depth 0 or less, and downstream only from depth 0 or more. Siblings of an upstream node are not shown.
- Each node has its depth (negative upstream) and whether it has links past the shown depth.
- The graph is built again when `rebuild` is true. Otherwise the last graph for the project is used, unless a declaration, a catalogue refresh or a notebook observation has changed it since.

## The view

- **Toolbar:** the focus (Choose Asset…), upstream and downstream steps, Rebuild, and how many nodes are shown and when the graph was built.
- **Graph:** pan and zoom (zoom buttons, Centre on the focus).
  - Columns by depth, upstream on the left, ordered to keep linked nodes level.
  - Edges: observed solid green, declared dashed blue, inferred dotted grey.
  - Nodes: italics when not in the catalogue, struck through when missing, rounded for processes, with a warning mark when incomplete and a "…" marker on a side with more beyond the shown depth. Double-click, or tap the marker, to focus on a node.
- **Details:**
  - name, kind and place of the selected node, with badges (Focus, Process, Not in the catalogue, Missing, May be incomplete);
  - Focus Here, Open in Assets, Declare Lineage…;
  - its notes;
  - "Comes from" and "Feeds", with evidence, reasons and the last time seen;
  - its columns.
- **Columns:** picking a column lists its flows in both directions. Each flow shows "copied as is" or "computed from it", its evidence and its reason. The graph highlights the nodes and processes on the flows and dims the rest.
