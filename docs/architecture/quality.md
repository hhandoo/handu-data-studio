# Data quality (`hds-governance`)

The Quality tab of the Catalogue workspace keeps rules about warehouse and connection tables. It checks them on request, and shows how each table's rules came out over time.

- Engine: `crates/governance/src/quality/`:
  - `rules.rs`: the rules file;
  - `sql.rs`: the queries for each check;
  - `check.rs`: running checks and masking examples;
  - `store.rs`: results, approvals, scorecards and trends.
- Bridge API: `crates/bridge/src/api/quality.rs`.
- UI: `apps/desktop/lib/src/catalog/quality_controller.dart`, `quality_view.dart` and `quality_dialogs.dart`.
- Decision record: [ADR-0031](../adr/0031-data-quality.md). Catalogue keys and sensitive-data flags: [catalog.md](catalog.md).

## Where things are kept

| What | Where | Shared |
| --- | --- | --- |
| Rules | `<project>/catalog/quality.json` | Yes: committed with the project |
| Results of each run (counts and words), each run marked with an HMAC under this computer's key | `<project>/metadata.sqlite`: `quality_runs` (`mark`, migration 5), `quality_results` (migration 4) | No: this computer's |
| Approvals of custom SQL (HMAC-SHA256 under this computer's key) | `<project>/metadata.sqlite`: `quality_approvals` | No: this computer's |
| Examples of failing rows | the app's memory, until the next run or until the project closes | Never written anywhere |

The newest 500 runs are kept. Deleting a rule removes this computer's results and approval for it.

## Rules file

```json
{
  "format": "handuforge-quality",
  "version": 1,
  "rules": {
    "every-order-has-an-amount": {
      "asset": "warehouse:sales/main/orders",
      "check": { "column": "amount", "kind": "not_null" },
      "enabled": true,
      "name": "Every order has an amount",
      "severity": "failure",
      "updated_at": "2026-12-20T08:46:03.120Z"
    },
    "known-channels": {
      "asset": "warehouse:sales/main/orders",
      "check": { "column": "channel", "kind": "allowed_values", "values": ["partner", "store", "web"] },
      "enabled": true,
      "name": "Known channels",
      "severity": "warning",
      "threshold": { "max_failed_percent": 1.0 },
      "updated_at": "2026-12-20T08:46:09.874Z"
    }
  }
}
```

- The file is written like the catalogue's notes: pretty JSON with sorted keys, under the lock `history/catalog.lock`, re-read before each change and replaced atomically.
- Ids are slugs of the name (`-2`, `-3` when taken). A rule keeps its id when renamed.
- Unknown fields are kept when a rule is saved again.
- A check of a kind this version does not know is kept as written. The rule is shown with "needs a newer version" and is skipped when checks run.
- A file with a newer `version` is refused and left as it is.
- Limits:
  - names 200 characters, descriptions 4,000;
  - 16 key columns;
  - 500 allowed values of up to 1,000 characters;
  - patterns of 1,000 characters;
  - 1,000 expected columns;
  - custom SQL 100,000 bytes;
  - freshness up to ten years.

## Checks

| Kind | Fields | Counts | Example observation |
| --- | --- | --- | --- |
| `not_null` | `column` | rows checked, NULL rows | "51 of 5000 rows have no amount" |
| `unique` | `columns` (1–16) | rows with a full key, rows sharing a key | "4 of 1000 rows share their customer_id with another row" |
| `duplicates` | `columns` (empty: whole rows) | rows, extra copies | "2 extra copies of rows among 1000 rows" |
| `type` | `column`, `expected` (`integer`, `number`, `boolean`, `date`, `timestamp`) | values, values not of the type | "3 of 980 values are not dates (YYYY-MM-DD)" |
| `range` | `column`, `min`, `max` (numbers, dates or times; at least one) | values, values outside | "0 of 4949 values are outside the range" |
| `allowed_values` | `column`, `values` | values, values outside the list | "12 of 5000 values are not in the list" |
| `pattern` | `column`, `pattern` (whole-value match) | values, values that do not match | "1 of 3 values do not match the pattern" |
| `references` | `columns`, `asset` (same warehouse or database), `ref_columns` | rows with a full key, rows without a match | "7 of 5000 rows have no match in customers" |
| `freshness` | `column` (date or time), `max_age_hours` | rows | "newest loaded_at 2026-12-20T06:00:00Z, 2.8 hours old (limit 24 hours)" |
| `schema` | `columns` (`name`, optional `data_type`), `allow_extra` | expected columns, differences | "score is DOUBLE, not INTEGER; notes is not expected" |
| `row_count` | `min`, `max` (at least one) | rows | "5000 rows (expected at least 1000)" |
| `reconcile` | `asset` (any warehouse or open connection), `tolerance_percent` (0–100) | rows here, the difference | "5000 rows here, 4990 in orders (a difference of 0.20%, tolerance 0.5%)" |
| `custom_sql` | `sql`: one query that returns the rows breaking the rule | rows returned | "the query returned 2 rows" |
| `custom_python` | `code`: Python that defines `check(df)` (warehouse tables only, ADR-0048) | rows of the table / rows found | "check(df) found 1 of 3 rows that break the rule" |

- **Row checks** take a `threshold`, which can have `max_failed`, `max_failed_percent` or both. Both must hold. With neither, no failing row is allowed.
- Custom SQL takes only `max_failed`. Its rows are not counted against a total, so a share cannot be computed.
- **Table checks** (`freshness`, `schema`, `row_count`, `reconcile`) take none.
- Names in generated SQL are quoted for the database. Values are quoted literals. Nothing a rule holds is pasted in as code, except custom SQL, which is parsed first.
- Type and pattern checks stream the column's non-NULL values into the Rust engine and test them there, so a rule means the same on every database:
  - an integer is an optional sign and digits;
  - a number is any finite decimal number, with an optional exponent;
  - a boolean is `true`, `false`, `t`, `f`, `yes`, `no`, `y`, `n`, `1` or `0`, in any letter case;
  - a date is `YYYY-MM-DD`, and must exist;
  - a timestamp is a date, or a date and time (`T` or a space between, optional fractions), with or without an offset (`Z`, `+01`, `+01:00`, ` UTC`).
  - Values are trimmed first.
- Freshness reads a time without an offset in this computer's time zone. A newest value in the future passes, and says so.
- Schema compares column names exactly first, then ignoring letter case. It compares types by their words, ignoring letter case and spacing.

## Results

| Status | Meaning |
| --- | --- |
| Passed | The rule holds, within its threshold. |
| Warning | The rule does not hold, and its severity is warning. |
| Failed | The rule does not hold, and its severity is failure. |
| Error | It could not be checked: the table is missing, the connection is not open, the database refused the query. The reason is shown. |
| Skipped | It was not run: custom SQL not approved on this computer, or a check this version cannot read. |

- A result is the rule's *current* result only while the rule's fingerprint matches. The fingerprint is a SHA-256 of the table, check, severity and threshold.
- A rule edited here or in the file shows **Not run** until it runs again. Renaming a rule, describing it or turning it off keeps its result.
- **Scorecard:** a table's enabled rules by current result. The score is passed ÷ (passed + warnings + failed); errors and skipped rules are left out. There is no score until a rule was checked.
- **Trend:** the pass rate of each of the last 30 runs that checked the table, with the counts on hover.
- **History:** a rule's last 50 results.

## Custom SQL

- It must be one `SELECT` (or `WITH … SELECT`) with no `INTO`. This is checked with the table's database dialect when saved, and again before each run.
- It runs as `SELECT COUNT(*) FROM (…)`. When rows come back, `SELECT * FROM (…) LIMIT 20` fetches the examples.
- Saving a rule from the rule dialog approves its query on this computer: the person wrote or read it there.
- Turning a rule on or off approves nothing (C8): a rule that was not approved stays skipped.
- A query that arrives another way, for example a pull, or that changed since it was approved, is skipped until someone opens **Review and Approve…**, reads it and approves it. Approve sends the rule as it was shown; if the rule in the project changed since (its kind, table or query), nothing is approved and the person is asked to read it again (F38).
- The approval is kept by rule id as an HMAC-SHA256 over the project database's path, the rule id, the check kind, the table and the query, under a random key kept in this computer's data folder (`approval.key`, owner-only). A project database copied from elsewhere cannot carry approvals that count here (HDS-084). Text approved as custom SQL is not approved as Python, and an approval does not follow a rule to another table (F24).
- Approvals made by earlier versions (plain SHA-256, or an HMAC of the id and the query only, `v2:`) are no longer valid: each custom SQL or Python rule is approved once more.

## Custom Python

Decision record: [ADR-0048](../adr/0048-python-quality-rules.md).

`check(df)` receives the whole warehouse table as a pandas DataFrame. It returns the breaking rows, a True/False Series (True where a row breaks the rule), or a count.

How it runs:
- In a fresh kernel of the Python set up in Notebooks > Python, with its limits and network block.
- As three cells: reading the table, the rule's code, then `check(df)`. An error names the cell it came from.

Approval and samples:
- Approval works exactly as for custom SQL, over the code.
- The sample is up to 20 rows; every value is hidden when the table has anything flagged as sensitive.

Both thresholds apply.

## Where checks read

- **Warehouse tables:** through the app's warehouse handle, locked per query. A busy warehouse is waited on for up to 30 seconds.
- **Connection tables:** only through a session the person opened, found by the connection's name. Otherwise: "connect to X first; checks read only open connections". Nothing is opened for a check.
- **Runs:** the project is not locked while checks read.
  - The rules, approvals and the catalogue's notes are read first, then each enabled rule is checked in turn, then the results are recorded.
  - If the project was closed, or another one opened, meanwhile, nothing is recorded and the run ends with an error.
  - One run at a time. **Stop** ends the run after the rule being checked. The rules not reached are not run and not recorded.

## Examples and sensitive data

A broken row check sends up to 20 example rows with its result, values cut at 1,000 characters:
- `not_null`, `range`, `references` and `custom_sql` send whole rows;
- `unique`, `duplicates` and `allowed_values` send the key or value with `copies`, the number of rows that have it;
- `type` and `pattern` send the values that did not pass.

Before they leave the engine, values are hidden by the catalogue's sensitive-data flags:
- the table flagged sensitive: every column, except the `copies` count the check added;
- columns flagged sensitive: those columns, matched by name ignoring letter case;
- custom SQL on a table with anything flagged: every value, because the query can rename columns.

A hidden value shows `••••••`, NULL stays NULL, and the app marks hidden columns with a lock. Examples are never written to the project, its database or the log.

## Workspace

- The bar has **Run All Checks** (or **Run Checks of** the selected table), **Stop**, **Add Rule…**, and when the last run here finished.
- On the left are scorecards for all tables and for each table, with the score and the counts.
- The selected table shows:
  - its pass rate by run, one line from 0 to 100%;
  - its rules. Each has its status (icon and word), what was found, when, and a menu: Run, Edit, History, Turn On/Off, Delete.
- **Add Rule…** picks a warehouse or connection table from the catalogue. The rule dialog:
  - picks columns from the table's catalogue entry, or takes them typed;
  - for `schema`, can fill the expected columns from the catalogue;
  - for `references` and `reconcile`, picks the other table;
  - for `custom_python`, starts from a `check(df)` template and offers a share-of-rows threshold.
- Delete asks first.
- An asset's details in the Assets tab have a **Quality** button for warehouse and connection tables.

## In pipelines and schedules

Decision record: [ADR-0032](../adr/0032-data-quality-activity-and-trigger.md).

- A pipeline's **Data quality** activity runs the rules of a table, or of every table, and fails on failures (or on warnings too, if chosen), on rules that could not be checked and on skipped rules. Its results are recorded here with `started_by = pipeline:<run id>:<pipeline id>`, so they show in the scorecards, trends and history. See [pipelines.md](pipelines.md#data-quality-activities).
- A **data-quality trigger** (Schedules, "When data-quality rules fail") starts a pipeline for each quality run with a failed rule of the table, or of any table; optionally warnings count too. Checks from the Catalogue, from debug runs and from pipelines all count, when this computer recorded them: each run is marked with an HMAC (under `approval.key`) of its id, times, origin and the tables that broke, and a trigger acts only on runs whose mark matches (F64). Runs in a `metadata.sqlite` that came from elsewhere (a pull, a shared folder), runs changed since, and runs recorded before this version start nothing; they still show in the history. Removing a rule that failed or warned in a run changes that run, so it no longer starts a trigger either. Checks made by runs a data-quality trigger started, directly or through pipeline-finished triggers, are recorded as skipped, so remediation that re-checks and still fails does not start itself again. See [scheduler.md](scheduler.md#event-triggers).
- Both read the project database without migrating it (`Project::database_at`): a project at an older schema is refused until the app opens it once.

## Not yet built

(Remediation notebooks are built: a data-quality trigger starts a pipeline whose Notebook activity fixes the data, ADR-0035.)


- Checks of connection tables in the background runtime when the password is not in the OS vault (ADR-0028).
