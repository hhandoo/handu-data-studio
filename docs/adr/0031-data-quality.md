# ADR-0031: Data quality: rules kept in the project, checks that only read, results kept per computer, custom SQL approved per computer, and examples never stored

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

The third part of Phase 9 (governance) is data quality. The plan asks for:
- checks for nulls, uniqueness and duplicates;
- checks of type, value range, allowed values and patterns;
- referential integrity, freshness and schema checks;
- record count reconciliation;
- custom SQL rules, and custom Python rules once approved;
- scorecards, historical trends and details of failed rules;
- configurable thresholds, and a warning or failure severity;
- data-quality events that trigger remediation pipelines or notebooks.

The project already has:
- catalogue keys for warehouse and connection tables (ADR-0029);
- notes kept as JSON under a lock in `catalog/`, including the columns flagged as sensitive;
- local warehouses that the app opens as their only writer (ADR-0024);
- sessions on saved connections that the person opens;
- a SQL parser (ADR-0030).

Constraints:
- **Never fabricate.** A rule that could not be checked must not look as if it passed. A result from before a rule changed must not be shown as the rule's result.
- **Only reading.** A check must not change data. Nothing a rule holds may be pasted into SQL as code (CLAUDE.md rule 8).
- **No network beyond what the person opened.** Checks must not open connections on their own (network policy, ADR-0029).
- **Never log SQL text, and keep data out of the project.** Rows that break a rule can hold personal data. They must not be written into a project file that goes into Git, nor into the project database.
- **Never run code nobody looked at.** A project can come from a pull (ADR-0023). Its rules must not run arbitrary queries on this computer's connections unless someone here agreed.
- **Preserve user data.** The project database changes only through `hds_metadata::migrate`, with a backup and an upgrade test.

## Decision

1. **Data quality is a module of `hds-governance`** (`hds_governance::quality`), in four parts:
   - `rules`: the rules file;
   - `sql`: the queries for each check;
   - `check`: running checks and masking examples;
   - `store`: results and approvals.

   The bridge (`api/quality.rs`) finds the warehouses and open sessions, keeps one run at a time, and converts DTOs.

2. **Rules are kept in the project as `catalog/quality.json`**. The file has the format `handu-data-studio-quality`, version 1, and a map from rule id to rule. It is written like the other catalogue files: pretty JSON, sorted keys, re-read under the catalogue lock before each change, and written atomically.
   - A rule is about one warehouse or connection table, named by its catalogue key.
   - A rule has a name and description, a check, a severity (`warning` or `failure`), a threshold, whether it is on, and when it was last changed.
   - Ids are slugs of the name, made unique with `-2`, `-3`.
   - Fields this version does not know are kept when the rule is saved again.
   - A check of a kind this version does not know is kept as written. Its rule is shown with the reason, and is skipped when checks run.

3. **Thirteen kinds of check.** Row checks count the rows or values that break the rule against those checked. Table checks look at the table as a whole.

   | Kind | Breaks the rule | Type |
   | --- | --- | --- |
   | `not_null` | rows where the column is NULL | row |
   | `unique` | rows whose key (no NULLs) is shared with another row | row |
   | `duplicates` | extra copies of whole rows, or of rows with the same key (NULLs equal) | row |
   | `type` | values not of the type (integer, number, boolean, date, timestamp) | row, tested in Rust |
   | `range` | values below the minimum or above the maximum (numbers, dates or times) | row |
   | `allowed_values` | values outside a list of up to 500 | row |
   | `pattern` | values that do not match a regular expression as a whole | row, tested in Rust |
   | `references` | rows whose key has no match in another table of the same warehouse or database | row |
   | `freshness` | the newest date or time is older than N hours | table |
   | `schema` | columns missing, of another type, or not expected | table |
   | `row_count` | fewer or more rows than the bounds | table |
   | `reconcile` | the row count differs from another table's (any warehouse or open connection) by more than a percentage | table |
   | `custom_sql` | the rows a query returns | row |

   - Generated queries quote names for the database (backticks for MySQL and MariaDB, double quotes elsewhere) and write values as quoted literals.
   - Type and pattern checks stream the column's values into the Rust engine and test them there (patterns with the `regex` crate, size limits of 1 MiB). The same rule then means the same on every database. Nothing but counts and examples reaches Dart.
   - A time without an offset is read in this computer's time zone.
   - Custom Python rules are listed in the app as planned, and are not built.

4. **Thresholds and severity.**
   - A row check passes when its breaking rows are within `max_failed` and `max_failed_percent`, each if set. With neither set, no breaking row is allowed.
   - Custom SQL takes only `max_failed`, because its rows are not counted against a total.
   - Table checks take no threshold.
   - A broken rule is a *warning* or *failed*, as its severity says.
   - A rule that could not be checked is an *error*, with the database's reason. Examples: a missing table, a closed connection, a query the database refuses.
   - A rule that was not run is *skipped*: its custom SQL is not approved here, or its check is of an unknown kind.

5. **Custom SQL only reads, and runs only once approved on this computer.**
   - It must be exactly one `SELECT` or `WITH … SELECT`, with no `INTO`. This is checked by the parser with the database's dialect when the rule is saved, and again before it runs.
   - It is run wrapped in `SELECT COUNT(*) FROM (…)`, and for examples `SELECT * FROM (…) LIMIT 20`.
   - An approval is the SHA-256 of the query text, kept in the project database by rule id. Saving a rule in the app approves its query, because the person wrote or read it to save it.
   - A query that changed in the file, for example by a pull, is not run until someone on this computer reviews and approves it.
   - A query that only reads can still call functions with effects, such as `nextval` or DuckDB's file readers. That is why the approval exists. The warehouse and DuckDB connections already refuse to install or load extensions.

6. **Checks read only what is open.**
   - Warehouse tables are read through the app's own warehouse handle. A check waits up to 30 seconds per query if the warehouse is busy.
   - Connection tables are read through the session the person opened, found by connection name. If none is open, the rule gives an error: "connect to X first; checks read only open connections". Nothing is opened on the rule's behalf.
   - The project is not locked while checks read. Rules, approvals and catalogue notes are read first, the checks run, then the results are recorded. If the project was closed, or another one opened, meanwhile, the results are not kept and the run ends with an error.
   - One run at a time. Stop takes effect after the rule being checked.

7. **Results are kept per computer; examples are not kept.**
   - **Project migration 4** adds three tables:
     - `quality_runs`: when each run started and finished, who started it, and how many rules it checked;
     - `quality_results`: for each rule in each run, its table, kind, severity, status, the counts, the observation in words, any error message, the time taken, and the rule's fingerprint;
     - `quality_approvals`: the approved query hashes.

     It is backed up and has an upgrade test like migrations 1–3. The newest 500 runs are kept.
   - A rule's *fingerprint* is the SHA-256 of its table, check, severity and threshold. A stored result is the rule's current result only if its fingerprint matches the rule as it is now. A rule edited here, or in the file by a pull, shows as not run until it runs again. Renaming a rule or turning it off does not change its fingerprint.
   - Up to 20 example rows of a broken rule go to the app with the result, values cut at 1,000 characters. They are held in memory until the next run or until the project closes, and are never written to the project, its database or the log.
   - **Examples are masked by the catalogue's sensitive-data flags (ADR-0029):**
     - every column when the table itself is flagged, except the count a check adds;
     - otherwise the flagged columns, matched by name and ignoring case;
     - for custom SQL on a table with anything flagged, every value, because a query can rename columns.

     A masked value shows `••••••` and NULL stays NULL. The app marks masked columns with a lock.

8. **Scorecards and trends.**
   - A table's scorecard counts its enabled rules by current result: passed, warnings, failed, errors, skipped and not run.
   - Its score is the share of checked rules that passed: passed ÷ (passed + warnings + failed). Errors and skipped rules are left out, and there is no score when nothing was checked.
   - The trend is the pass rate of each of the last 30 runs that checked the table.
   - A rule's history lists its last 50 results.

9. **The Quality view** is a tab of the Catalogue workspace, between Lineage and Glossary:
   - Scorecards for all tables and for each table are on the left.
   - The selected table shows its pass-rate trend and its rules. Each rule has its status (icon and word, never colour alone), what was found, the time, and the examples, masked as above.
   - **Add Rule…** picks a warehouse or connection table from the catalogue, then a dialog edits the rule. Columns are picked from the table's catalogue entry, or typed.
   - Each rule's menu has Run, Edit, History, Turn On/Off and Delete. Delete asks first, and removes this computer's results and approval for the rule.
   - Custom SQL that needs approving shows **Review and Approve…**, which shows the query in full.
   - An asset's details have a Quality button.

10. **Next slice.** Two items are not part of this decision and are recorded as planned: a pipeline activity that runs a table's checks, and a data-quality event trigger that starts a remediation pipeline or notebook. They will use the same `check_rules` and `record` calls, and will be decided with the run engine's lease and run history.

## Consequences

- Rules travel with the project and can be reviewed in Git like any other file. What they found stays on the computer that checked them, and so does whether a query may run there.
- Checks cost what their queries cost. Row checks scan the table. Type and pattern checks stream every non-NULL value of the column to the app. A large table is checked in full, never sampled. Nothing is materialised in Dart: the counts and at most 20 example rows cross the bridge.
- A rule on a connection can only be checked while that connection is open. Scheduled checks will need the pipeline activity (next slice) and the connection rules of ADR-0028.
- No new direct dependency. `regex` (already used by the secret scanner) is now also a dependency of `hds-governance`.
- While writing this, exports were found to shorten long text and binary values (HDS-058). They now keep every value in full; the Data Explorer's grid still shortens what it shows.

## Not verified here

- Windows and macOS: only Linux was run.
- Large tables: checks were run on tables of up to a few thousand rows. Their cost on large tables, and the 30-second wait on a busy warehouse, were not measured.
- MariaDB: checks ran against MariaDB with the MySQL driver (the test server here is MariaDB). A MySQL server itself was not run.
- Time zones: freshness was tested in this container's time zone (UTC) only.
