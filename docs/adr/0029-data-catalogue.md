# ADR-0029: The data catalogue: notes kept in the project as JSON, an inventory kept per computer, connections read only on request, and drift recorded, never acted on

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 9 (governance) begins with a searchable data catalogue. The plan asks for:
- table and column descriptions, a business glossary, tags and classifications, owners and sensitive-data indicators;
- schema drift detection and data retention policies.

Lineage, data quality and the audit log are later slices and are not part of this decision.

The catalogue has two kinds of information, and they behave differently:
- **What people say** about an asset: a description, an owner, a classification, tags, glossary terms, notes on columns and a retention period. A team shares this. It belongs with the project and its Git history, and it must survive moving the project to another computer.
- **What a computer found**: which tables, files, pipelines and notebooks exist, their columns, and when the columns changed. This depends on the computer: its warehouses, its connections and its paths. If it were committed, every refresh would make a change to review and two people would conflict.

Constraints:
- **No network of its own.** The catalogue must not open connections or reach any host. Reading a database is a database operation that the person starts (network policy, items 1 and 2).
- **Never fabricate, never delete.** A sensitivity is never set without a person deciding it. A retention period is never enforced, because the app deletes no data on its own. Assets that disappear are marked missing, not removed.
- **Several windows at once.** Two app windows, or the app and a Git pull, may change the notes at the same time.
- **Preserve user data.** Changes to the project database go through `hds_metadata::migrate`, with a backup and a test that upgrades a populated database.

## Decision

1. **A `hds-governance` crate** holds the catalogue (`hds_governance::catalog`). Lineage and data quality will join it. It depends on the project, warehouse, connectors, runtime, prep and modeler crates to read their assets. The bridge only converts DTOs.

2. **Notes live in the project folder**, under `catalog/`:
   - `assets.json` (format `handu-data-studio-catalog`) maps asset keys to notes.
   - `glossary.json` (format `handu-data-studio-glossary`) maps term ids to terms.
   - Both are version 1, pretty JSON with keys in sorted order, so that diffs are small.
   - Fields this version does not know are kept when the file is written again (`#[serde(flatten)] extra`).
   - A file with a newer version is refused and left untouched (`NewerFormat`).
   - Every change takes an OS file lock (`history/catalog.lock`), reads the file again, changes one entry and writes atomically (temporary file, then rename). Two windows editing different assets both keep their edits; for the same asset, the last save wins.
   - Input is checked: descriptions up to 4,000 characters, short fields up to 200, at most 32 tags of up to 40 characters (letters, digits, space, `- _ . :`), retention from 1 to 36,500 days. A term must exist in the glossary before an asset can use it, and a term that is in use cannot be removed.

3. **The inventory lives in the project database** (`metadata.sqlite`, machine-local and already ignored by Git). Project migration 2 adds three tables:
   - `catalog_assets`: one row per asset, with its columns and a SHA-256 fingerprint of them;
   - `catalog_drift`: changes to the columns;
   - `catalog_scans`: when each source was last read.

   A scan reports, for each source it covered, whether it read all of it.
   - Assets of a fully read source that were not found are marked missing (`missing_since`). They are never deleted.
   - Assets of a source that was read partly, up to a limit or with errors, are not marked missing.
   - A missing asset that is found again comes back.
   - A person can forget a missing asset. Only this computer's record goes; the project's notes stay.

4. **Asset keys** are text and portable:
   - `warehouse:<name>/<schema>/<object>`;
   - `connection:<connection name>/<database>/<schema>/<object>`;
   - `file:<path>`, relative to the project when inside it;
   - `pipeline:<id>`, `notebook:<path>`, `recipe:<id>`, `model:<model id>/<table>`.

   Segments escape `%` and `/`. Connections are keyed by **name**, not by the id of the profile on this computer, so two people who name a connection the same way share its notes. A key in the notes that this computer has not found is still listed, as "notes only".

5. **Where assets come from:**
   - **Refresh** reads the project's datasets, pipelines, recipes, notebooks and data models, and every local warehouse. All of these are on this computer. A warehouse that has been busy for 2 seconds is skipped and reported; it is not marked missing.
   - **Read a connection** reads the tables and views of one database through a session the person has already opened, up to a limit from 1 to 10,000 objects. It reads names, columns and types, never rows. An object that cannot be described is skipped, and the source is recorded as read only partly.
   - The catalogue never opens a connection itself, and never reads a connection when the window opens.

6. **Schema drift** is recorded when the fingerprint of an asset's columns changes between two reads. A record lists columns added, removed, changed in type (ignoring letter case) or in nullability, and a change of column order. It is shown until a person marks it reviewed. Nothing else happens. A later slice may let a quality rule or a trigger react to drift.

7. **Sensitivity suggestions** come only from words in column names (for example `email`, `first_name`, `iban`, `password`), never from the data. They are shown next to the column until a person accepts one (it then goes into the unsaved edit) or declares that sensitivity on the column or the asset. Nothing is applied automatically.

8. **Search** runs over the inventory and the notes, on this computer:
   - Every word must match. Results are ranked: name first, then columns, tags, glossary terms and synonyms, descriptions, owner, classification, and location.
   - Filters: kind, tag (on the asset or a column), classification, sensitivity, sensitive only, open drift only, hide missing, owner, term.
   - The list shows the best 500 and the total.

9. **Retention** is declared, not enforced: a number of days and a note, shown with the words "the app never deletes data because of it".

10. **The Catalogue workspace**, in a new Governance group of the navigation:
    - a search list with filters, next to the details of the selected asset;
    - an editor that saves only when the person saves, and asks before unsaved edits are dropped;
    - the columns with their notes and suggestions, the schema changes, and where the asset was found;
    - a glossary tab;
    - on a missing asset, "Forget" and "Move Notes" (for a table that was renamed).

## Consequences

- The project's notes are reviewed and merged like any other project file. Refreshing changes nothing that Git tracks.
- Another computer sees the notes at once, but has to refresh, or read its own connections, before it can show columns and drift.
- The inventory of a large connection is bounded by the read limit. A source read only partly never makes assets disappear.
- Drift is recorded from the second read of an asset onwards. A first read is the baseline.
- No new dependencies. The crate uses `rusqlite`, `serde_json`, `sha2`, `tempfile` and `chrono`, which the workspace already has.

## Not verified here

- Windows and macOS: the file lock, atomic rename and paths are built on the standard library and `tempfile`, but were only run on Linux.
- MySQL and MariaDB reads through the catalogue. The SQLite and PostgreSQL connectors were tested (PostgreSQL against a local server), and the catalogue uses the same connector calls for MySQL and MariaDB.
- Catalogues with many thousands of assets: search runs in memory over the whole inventory. It was tested with small projects only.
