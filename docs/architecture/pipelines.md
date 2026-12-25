# Pipelines (`hds-runtime`)

A pipeline is a set of activities connected by dependencies. The runtime library validates pipelines, publishes immutable versions, runs them as a DAG and records every attempt in `runtime.sqlite`. Decision records: [ADR-0021](../adr/0021-pipeline-runtime-library.md) (runtime library) and [ADR-0022](../adr/0022-pipelines-workspace-and-debug-runs.md) (workspace and debug runs).

## Document (`format: 1`)

```json
{
  "format": 1, "id": "p1", "name": "Nightly load", "max_parallel": 4,
  "variables": { "batch": null },
  "activities": [
    { "id": "extract", "name": "Extract", "type": "copy", "connection_id": "c1", "database": "shop",
      "sql": "SELECT * FROM orders", "dest": "/data/orders.csv", "format": "csv",
      "retry": { "count": 2, "interval_secs": 30, "backoff": 2, "max_interval_secs": 300 },
      "timeout_secs": 3600 },
    { "id": "load", "name": "Load", "type": "sql", "connection_id": "", "sql": "CREATE TABLE …",
      "depends_on": [{ "activity": "extract", "condition": "succeeded" }] },
    { "id": "alert", "name": "Alert", "type": "fail", "message": "extract failed",
      "depends_on": [{ "activity": "extract", "condition": "failed" }] }
  ]
}
```

| Type | Carried out by | Parameters |
| --- | --- | --- |
| `sql` | host | `connection_id` (empty: Local DuckDB), `database`, `sql` |
| `copy` | host | `connection_id`, `database`, `sql`, `dest`, `format` (`csv`, `jsonl`; `parquet` on Local DuckDB only), `overwrite` |
| `run_recipe` | host | `recipe_id`, `dest`, `format`, `overwrite`; `recipe_sha256`, set when a schedule is saved (see below) |
| `data_quality` | host | `asset` (a warehouse or connection table key; empty: every table with rules), `rule_ids` (empty: every rule turned on), `fail_on` (`failure`, default, or `warning`) |
| `wait` | executor | `seconds` |
| `set_variable` | executor | `variable` (declared in `variables`), `value` |
| `fail` | executor | `message` |

A schedule's pipeline is saved with each `run_recipe` activity pinned to the SHA-256 of its recipe file. When the schedule fires, a recipe that changed since (for example by a Git pull) fails the activity with "changed since this schedule was saved"; saving the schedule again pins the new version (HDS-083). Pipelines run by hand are not pinned.

## Dependency conditions

| Condition | The activity runs when the dependency… |
| --- | --- |
| `succeeded` (default) | succeeded, is disabled, or was reused by a resumed run |
| `failed` | failed or timed out |
| `completed` | succeeded or failed |
| `skipped` | was skipped |
| `true` / `false` | is an If activity that succeeded with that result (ADR-0036) |

An activity runs once every condition holds. It is skipped as soon as one cannot hold, with the reason recorded. A run **fails** if an activity failed and nothing depends on it with `failed` or `completed`, and is **cancelled** if it was cancelled before finishing.

## Attempts

- Retries: attempt *n* (n ≥ 2) waits `interval × backoff^(n−2)` seconds, capped at `max_interval_secs`.
- Timeouts and cancellation signal the attempt's `CancelToken`. After a 5 s grace period the executor gives up waiting. The status is `timed_out` or `cancelled`.
- Statuses: `succeeded`, `failed`, `timed_out`, `skipped`, `cancelled`, `disabled`, `reused`; plus `interrupted` for attempts a crash left open.

## `runtime.sqlite` (migration 2)

| Table | Holds |
| --- | --- |
| `pipeline_snapshots` | published versions: `version`, `content_hash` (SHA-256 of the canonical JSON), the document. Unique per `(pipeline_id, version)` and `(pipeline_id, content_hash)` |
| `pipeline_runs` | one row per run: snapshot, `resumed_from`, `request_id` (scheduler request, when scheduled), who started it, times, status, message |
| `activity_runs` | one row per attempt (attempt 0 for activities that did not run): status, times, message, JSON output |

Runs are written as they go, so the attempts table is also the checkpoint. SQL text and result rows are never stored.

## Resuming

Resuming a failed, cancelled or interrupted run reuses an activity's earlier output when the activity succeeded in that run, is unchanged since (kind, parameters, dependencies, enabled flag; names, retries and timeouts do not count), every enabled activity it depends on is reused too, and the pipeline's variables are unchanged. Everything else runs again.

Reuse covers outputs, not session state. A Local DuckDB table created by a reused activity does not exist in the new run's session. Pass data between activities through files or a database connection when a run may be resumed.

## In the app

The **Pipelines** workspace (Ctrl+6) lists the project's pipelines (`pipelines/<id>.hdp.json`) and opens one on a canvas:

- **Canvas:** activities are boxes; arrows run from an activity to those that depend on it, labelled when the condition is not "on success". Drag a box to move it (one undo step). Drag the dot on a box's right edge onto another box to make that box run after it "on success" (one undo step); a link that exists already or would make a loop is refused with the reason. Boxes are outlined by the status of the shown run, or in red when they have a problem. The canvas is the shared `DiagramCanvas` (ADR-0052): drag empty space to pan, zoom with the mouse wheel or the zoom buttons, **Fit** to show every box, and click or drag the overview map (shown with two or more boxes) to move the view.
- **Inspector:** the selected activity's parameters, its dependencies and their conditions, and run settings (enabled, timeout, retries). With nothing selected: the pipeline's name and parallelism, and its problems.
- **Run** saves the pipeline and starts a debug run in the app. It is disabled while there are problems. **Stop run** cancels it; **Resume** reruns a failed, cancelled or interrupted run as described above.
- **Run monitor:** the pipeline's runs; for the shown run, each attempt with its status, duration, message and a timeline bar.

SQL and Copy activities on a connection need that connection open in the Connection Manager; the run does not connect on its own. Local DuckDB activities run in a session that belongs to the run. Their SQL may read local files but may not name a network share or device path (`\\host\share`, `//host/share`, `\\?\…`, URLs), and the file a Copy or Run recipe activity writes must be on this computer's disks; such an activity fails with "not run" or "not written" before anything is opened (see [security](security.md)). Each statement of a local SQL activity is checked again just before it runs, so a database attached or a view or macro created earlier in the script is checked when a later statement reads it. Because of this check, a local SQL activity cannot `IMPORT DATABASE` or use prepared statements (`PREPARE`, `EXECUTE`; a column named `execute` must be quoted outside a query), `EXPLAIN` is checked as the statement it explains (including a parenthesised query such as `EXPLAIN ANALYZE (SELECT …) ORDER BY 1` and the statement after an options group such as `EXPLAIN ANALYZE (FORMAT json) COPY …`), and it cannot call a macro or a table function or pragma that the check does not list (such as `query` or `json_execute_serialized_sql`, which run SQL held in a string), and must name the file of `ATTACH` and `COPY` as one plain string; the check of statements other than queries is by their tokens and is not proved complete (an open, Windows-only limit described in [security](security.md)). A mapped drive letter is a local path. Output files are not replaced unless Replace is on.

### What needs approval

A pipeline file can come from someone else (a Git pull, an imported file), so these activities run only once the person approved them (security scan F37, C3, C15), as SQL Studio asks before data-changing SQL (HDS-081):

- a SQL activity on a writable connection whose statements change data or structure: any statement a read-only connection refuses (`DROP`, `DELETE`, `INSERT`, `CREATE`, `SET`, …), and any statement with `INSERT`, `UPDATE`, `DELETE`, `MERGE` or `INTO` in it (a data-modifying `WITH`, `EXPLAIN ANALYZE DELETE`, `SELECT … INTO`);
- a SQL or Copy activity on Local DuckDB, which can read and write any of the person's files;
- a Copy or Run recipe activity whose destination is outside the project folder, relative, or in a `.git` folder. Folder links are followed (a project can hold a link such as `out -> ~/.config/autostart`), and Windows spellings of `.git` count too (`.git.`, `.git `, `GIT~1`, `.git::$INDEX_ALLOCATION`). The check is made when the activity starts; a link another program makes in between is not seen.

**Run** lists what in the pipeline, and in the pipelines it runs, still needs approval, with its target and what it does, and asks once. An approval names the activity exactly as shown (a SHA-256 of its whole definition: SQL, connection, database, destination, format), so any change asks again; approvals are kept in `approved-pipeline-activities.json` in the app's data folder (at most 5000, oldest dropped). The host refuses, at run time, an activity that needs approval and was not approved (`activity … was not approved: run the pipeline from the editor and confirm it, or, for a schedule, open it and save it again to review it`). Saving a schedule asks the same about the pipeline it pins (a pinned Run recipe activity holds the recipe itself, so the schedule and a run from the editor are approved separately). For data changes it asks unless the saved connection, and the app's session when one is open, are both read-only, since the background runtime opens the saved connection. Scheduled runs, by the app or the background runtime, carry out only what was approved: a schedule saved by an earlier version, which did not ask, fails on the first activity that needs approval until it is opened and saved again, and so does one whose connection was made writable after it was saved. Approvals dropped once more than 5000 are kept are asked again the same way.

Whatever was approved, every run refuses a Copy or Run recipe destination, or a Load to warehouse source, that is a network share, device path or URL (`\\host\share`, `//host/share`, `\\?\UNC\…`, `\\.\…`, `\??\UNC\…`, `smb://…`): opening a share makes Windows send the person's sign-in hash to that server. A Copy activity on a connection runs only a query that reads: one with `INSERT`, `UPDATE`, `DELETE`, `MERGE` or `INTO` in it is refused, since a data-modifying `WITH` passes the read-only check that looks only at the first word (C45). The database refuses changes too, on a writable connection as well, so a function with side effects (`setval`, `lo_unlink`, one of the user's that deletes rows) fails: PostgreSQL runs the query in a read-only transaction (in a savepoint when the session has a transaction open, which keeps it), SQLite with `PRAGMA query_only`, MySQL and MariaDB with the session's next transactions read-only. Two gaps remain: inside a transaction open in a MySQL or MariaDB session the query runs in that transaction's mode, and DuckDB connections have no read-only transaction; there only the statement checks apply. A trigger's condition query is read the same way. For finding data changes a carriage return counts as a line break, since PostgreSQL and DuckDB end a `--` comment there. On SQLite a `PRAGMA` that sets a value (`PRAGMA user_version = 7`, `PRAGMA schema_version = 1`, `PRAGMA journal_mode(OFF)`, also schema-qualified or quoted) or that writes anyway (`optimize`, `wal_checkpoint`, `incremental_vacuum`) counts as a data change, at run time as in the review; a `PRAGMA` that only reads (`PRAGMA user_version`, `PRAGMA table_info(t)`) does not. The same holds behind `EXPLAIN` or `EXPLAIN QUERY PLAN`: SQLite applies flag PRAGMAs (`foreign_keys`, `ignore_check_constraints`, `writable_schema`, `query_only`) while it compiles the statement, so `EXPLAIN PRAGMA foreign_keys = OFF` changes the session and needs approval too.

On Windows a statement of local SQL that is not a query must also have one of a fixed list of forms: `CREATE TABLE`, `VIEW`, `SCHEMA` or `INDEX`, `INSERT`, `UPDATE`, `DELETE`, `TRUNCATE`, `COPY`, `ATTACH`, `DETACH`, `USE`, `DROP`, simple `ALTER TABLE`, `PIVOT`, `CALL`, transactions, and settings that hold no path. Others, such as `MERGE` and `CREATE MACRO`, are refused there (HDS-123, ADR-0060).

### Run pipeline activities

Decision record: [ADR-0037](../adr/0037-execute-pipeline.md). `{ "type": "execute_pipeline", "pipeline_id": "p1a2b3c4d5e6f", "parameters": {"day": "2026-12-20"} }`.

- The child runs to the end inside the activity, through the same host, with its variables set from `parameters` (each must exist in the child). Output: `{pipeline, status, activities: {id: status}, variables}`.
- It fails when the child fails (`pipeline load failed: save: …`), has validation problems, is missing, or would loop; cancelling or a time-out cancels the child.
- From the editor the child is read from the project; a saved schedule carries a pinned copy (`pinned`) of every child, recursively, and never reads the file. Only a run a schedule started uses a pinned copy (F4): pins (`pinned`, `recipe_sha256`, `notebook_fingerprint`, `script_fingerprint`, `source_commit`) are dropped when a pipeline file is read or the editor sends one, and any other run that meets an embedded copy fails the activity instead of running it.
- A pipeline cannot run itself, directly or through others (checked when a schedule is saved and at run time); nesting stops at 8 levels. Child activities are not listed as attempts of their own.

### Load to warehouse activities

Decision record: [ADR-0041](../adr/0041-warehouse-load-activity.md). `{ "type": "warehouse_load", "warehouse": "sales", "schema": "main", "table": "orders", "source": "/data/orders.csv", "format": "csv", "mode": "merge", "keys": ["id"], "delete_missing": false }`.

- Loads a local file or pattern (CSV, JSON Lines or Parquet) with the warehouse's own load: `replace` (the default), `append`, `incremental` (needs `watermark`) or `merge` (needs `keys`; `delete_missing` removes rows whose key is not in the file). History and lineage are recorded as in the Warehouse workspace.
- Output: `{rows_inserted, rows_updated, rows_deleted, created}`; an If activity can test `activities.<id>.output.rows_inserted`.
- In the app the warehouse is the one the app has open. The background runtime opens it writable and fails with a message when the app has it open. Activities running at the same time share one open warehouse; a load cannot start while another activity is reading the same warehouse.

### Python script activities

Decision record: [ADR-0039](../adr/0039-python-script-activity.md). `{ "type": "python", "script": "scripts/clean.py", "parameters": {"day": "2026-12-20"}, "warehouse": "sales", "environment": "etl" }`.

- `script` is a project file `scripts/…/name.py` (plain names, at most 1 MiB). It runs only if trusted on this computer with its current text: the inspector shows the text and a Trust action, which trusts the file only if it still holds what was shown (audit-logged).
- The text that was checked runs as one cell in a fresh kernel (the environment, or the base Python), from the script's folder, with the `hds` SDK; `hds.params()` returns `parameters`. The kernel stops when the activity ends; cancelling or a time-out stops it.
- It fails with one line (`scripts/clean.py failed: ValueError: …`), when it asks for input, or when the script is missing, too large, untrusted, or changed since a schedule pinned it (`script_fingerprint`). Output: `{outputs}` from `hds.output()`.

### Spark activities

Decision record: [ADR-0053](../adr/0053-bundled-spark-local-mode.md). `{ "type": "spark", "script": "scripts/big.py", "cores": 4, "warehouse": "sales" }`.

A Python script activity (above, same trust, pinning and failures) that starts a local Spark session with `cores` threads (0 or absent: one per processor) before the script runs. In the script, `hds.spark()` returns that session. It fails with `starting Spark failed: …` before any of the script runs when the build has no Spark, when Python is cut off from the network, or when the memory limit is too small.

### For each and Until activities

Decision record: [ADR-0038](../adr/0038-foreach-until.md). The loop body is another pipeline of the project, run as by Run pipeline (same host, variable checks, loop and depth limits, pinned copies in schedules).

- `{ "type": "for_each", "items": "variables.tables", "pipeline_id": "copy_table", "item_variable": "table", "parallel": 2 }`: `items` must name a JSON list (at most 1000) when the activity starts; the child runs once per item with `item_variable` set to it, up to `parallel` (1–8) at once. After a failure no further item starts; the message is `item 2 of 3: pipeline copy_table failed: …`. Output: `{pipeline, items, succeeded}`.
- `{ "type": "until", "pipeline_id": "poll", "reference": "variables.done", "op": "eq", "value": true, "max_iterations": 10, "delay_secs": 60 }`: after each child run the test is checked against that run's variables and outputs; if it does not hold the child runs again, starting with the variables it ended with, after the delay. It fails when a run fails, the test cannot be compared (`run 1: the reference has no value in this run`), or after the last run (`the test still did not hold after 10 runs`). Output: `{pipeline, iterations, variables}`.

The inspector edits the list, the pipeline, the item variable, other variables and how many at once; for Until, the pipeline, the first run's variables, the test, the most runs and the wait between runs.

### If activities

Decision record: [ADR-0036](../adr/0036-if-activity.md). `{ "type": "if", "reference": "activities.load.output.rows", "op": "ge", "value": 100 }`.

- `reference` is `variables.<name>[.path]` or `activities.<id>.output[.path]`; the activity must be upstream of the If. `op` is one of `eq`, `ne`, `gt`, `ge`, `lt`, `le`, `contains`, `empty`, `not_empty`; `value` is any JSON value (none for `empty` and `not_empty`).
- The executor decides it and records output `{"result": true|false}`. A dependency on it with condition `true` or `false` runs on that branch only; the other branch is skipped, and so is everything that depends on it on success.
- A missing value (except with `empty`, `not_empty`, `ne`) or values that cannot be compared fail it; its branches are skipped.

The inspector edits the test, the comparison and the value (JSON, or a plain word as text). "when true" and "when false" are offered only on a dependency to an If.

### Notebook activities

Decision record: [ADR-0035](../adr/0035-notebook-activity.md). `{ "type": "notebook", "notebook": "notebooks/daily.ipynb", "parameters": {"day": "2026-12-20"} }`.

- Only a project notebook (`notebooks/….ipynb`, plain names, not in `.history`) that is trusted on this computer with its current code and parameters runs. Saving a schedule pins its fingerprint (`notebook_fingerprint`); a later change is refused until the schedule is saved again.
- A fresh kernel starts in the notebook's environment (or the base Python) in the notebook's folder; each non-empty code cell runs in order; the kernel is shut down when the activity ends. Markdown and SQL cells do not run.
- `hds.params()` returns the notebook's parameters with the activity's `parameters` over them. `hds.table`, `hds.sql` and `hds.write` use the run's warehouses: lent by the app, or opened read-only by the background runtime.
- It fails at the first cell that raises (`cell 3 of notebooks/daily.ipynb failed: ValueError: …`), when a cell asks for typed input, or when the notebook is missing, untrusted or changed since it was pinned.
- On success its output is `{cells, outputs}`: the number of cells run and the values passed to `hds.output()` (at most 64 KiB). Cell outputs are not written back to the file or kept.
- Cancelling or a time-out shuts the kernel down.

The inspector picks the notebook from the project's and takes the parameters as a JSON object. It points out a notebook that is no longer in the project.

### Data quality activities

Decision record: [ADR-0032](../adr/0032-data-quality-activity-and-trigger.md). The activity checks the project's data-quality rules ([quality.md](quality.md)) and records the results like the Catalogue does, with `started_by = pipeline:<run id>:<pipeline id>`.

- It fails when a chosen rule failed, could not be checked, or was skipped (custom SQL not approved on this computer). With `fail_on: warning`, warnings fail it too. The message names up to five rules and the quality run, for example `1 of 3 data-quality rules did not pass: "Emails present" failed (quality run 7; see Catalogue, Quality)`.
- On success its output is `{quality_run, rules, passed, warnings, failed, errors, skipped}`.
- A chosen rule that no longer exists, a table without rules, and rules that are all turned off fail it before anything is checked.
- The project database is opened without migrating it. A project at an older schema is refused until the app opens it once.
- In the app, warehouses are lent from the app (waiting at most 30 s for one in use) and connection tables need their connection open. In the background runtime, warehouses are opened read-only for the activity and closed after it, and connection tables need their connection allowed for runs without the app.
- Cancelling interrupts the warehouse queries and cancels the connection queries in progress.
- To remediate, add activities that depend on it `on failure`, or use a data-quality trigger ([scheduler.md](scheduler.md#event-triggers)).

The inspector picks the table from those with rules, ticks rules, and says when to fail. It points out chosen rules that no longer exist and offers to untick them.
