# User guide

handuFORGE is a desktop workbench for data that runs on your computer. It needs no account and sends no telemetry. It uses the network only for:
- database connections you set up;
- update checks on GitHub Releases;
- Git remotes you push to or pull from yourself.

Everything else stays on your computer. [INSTALLATION.md](INSTALLATION.md) covers installing it. [KNOWN_ISSUES.md](KNOWN_ISSUES.md) lists what does not work yet.

This guide covers the version on the `dev` branch (0.2.0-alpha.1). Features marked "Linux" have only been tested on Linux.

## The window

- **Title bar:** on Linux the desktop draws it (KDE Plasma, GNOME and others), with its own buttons. On Windows and macOS the app draws it: drag it to move the window and double-click to maximize; the buttons are at the right on Windows and at the left on macOS. To use the system's frame there too, start the app with `HDS_SYSTEM_FRAME=1`.
- **Menu and command bar:** below the title bar on Linux, part of it on Windows and macOS: the product name and version, menus (File, Project, View, Network, Help), a command search in the middle (Ctrl+K, or ⌘K on macOS), and the project and network chips.
- **Sidebar (left):** lists the workspaces. Collapse it with Ctrl+B.
- **Messages panel (Ctrl+J):** keeps this session's notices.
- **Status bar:** shows the open project, unread messages, network mode and versions.

On macOS, use ⌘ wherever this guide says Ctrl.

| Shortcut | Action |
| --- | --- |
| Ctrl+K or Ctrl+Shift+P | Command search |
| Ctrl+O | Open a data file |
| Ctrl+Shift+N / Ctrl+Shift+O | New project / open project |
| Ctrl+T / Ctrl+Shift+T | New SQL console / new SQL Studio query |
| Ctrl+W, Ctrl+Tab, Ctrl+Shift+Tab | Close, next and previous tab |
| Ctrl+1 … Ctrl+0 | Project, Data Explorer, Connections, SQL Studio, Data Preparation, Pipelines, Source Control, Warehouse, Notebooks, Schedules |
| Ctrl+J / Ctrl+B | Messages panel / sidebar |
| Ctrl+Enter | Run the statement, the selection or the cell |
| Esc | Cancel a running query, close a dialog |

## Projects

A project is a `.hdw` folder. It holds:
- saved queries;
- data models, recipes, pipelines and notebooks;
- catalogue notes and quality rules.

Create one with **New Project**, and open it with **Open Project**. The Project page shows what the project holds and has:
- **Rename**;
- **Check integrity**;
- **Back up**: a copy beside it;
- **Save as**: a copy elsewhere.

Projects never contain passwords. Removed items go to the project's history folder rather than being deleted.

## Data Explorer (Ctrl+2)

**Open:** CSV, TSV, Parquet, JSON, JSON Lines, Excel (XLSX, XLS, XLSB) and ODS files, SQLite and DuckDB database files (read-only), text and log files, and images.

**Browse:** rows load in pages as you scroll, so large files open quickly.
- Click a header to sort.
- Filter by column, or use **Search all columns**.
- **Profile columns** shows minimum, maximum, distinct counts, nulls and quartiles.
- **Export** to CSV, Parquet or JSON Lines. It never replaces a file without asking.

**Query this file in a SQL console** opens a DuckDB console over the file, with its own session.

## Connections (Ctrl+3)

- **Databases:** PostgreSQL, MySQL, MariaDB, SQLite and DuckDB.
- **Setting up:** **New Connection** asks for the host, database and user. The password goes to your system's credential vault, or to an encrypted file if there is no vault. **Test** checks it, and **Connect** opens a session.
- **Browsing:** the schema browser lists tables, views and columns, and previews rows.
- **Read-only:** a connection marked read-only refuses statements that write.
- **Sharing:** connection files can be exported and imported without their passwords.
- **Offline mode** (Settings, or the Network menu) blocks every connection to a remote server.

## SQL Studio (Ctrl+4)

**Running SQL:**
- Each tab runs against Local DuckDB (local files) or an open connection.
- Ctrl+Enter runs the statement at the cursor, or the selection. **Run all** runs the script, one result per statement, and stops at the first error.
- **Explain** shows the plan without running.

**Editing:** completion uses the connection's tables and columns, and signature help covers built-in functions. The formatter changes only the layout.

**History and saved queries** are kept in the project. Results can be exported.

## Notebooks (Ctrl+9)

- **Files:** notebooks are `.ipynb` files in the project.
- **Cells:** Python, SQL, Markdown and raw cells. Run one, run all, interrupt and restart. Outputs, input prompts and parameters are supported.
- **Python:** you choose it yourself, a Python 3 with `ipykernel` installed. The app does not bundle Python yet, and it never searches your system for one.
- **Environments:** created and filled offline, from wheels or requirements files you provide.
- **Trust:** a notebook from someone else opens untrusted, and runs nothing until you trust it.
- **The `hds` module** in Python cells reads and writes project data: `hds.table`, `hds.sql`, `hds.write`, `hds.params`, `hds.output`.

## Data Preparation (Ctrl+5)

A recipe is a list of steps applied to a file, a sheet or a table of an open connection. There are 22 kinds of step, covering:
- columns, filters and cleaning;
- text and dates;
- grouping, pivots and window functions;
- joins, unions and custom SQL.

Each step is checked as you edit, and you can preview the data at any step. **Run** writes the result to CSV, Parquet or JSON Lines.

## Data Modeler

- **Models:** entities, attributes, keys and relationships, on a canvas with undo, redo and autosave.
- **DDL:** generated for SQLite, PostgreSQL, MySQL or DuckDB.
- **Reverse engineering:** **Import from Database** builds a model from a connection.
- **Compare and apply:** compare a model with a live database to get ALTER statements. They are applied only after you confirm, and never on a read-only connection.

## Pipelines (Ctrl+6)

A pipeline is a graph of activities:
- **Data:** SQL, Copy, Run recipe, Load to warehouse and Data quality.
- **Code:** Notebook and Python script.
- **Control:** If, For each, Until and Run pipeline.

**Building:** drag from a box's handle to another box to make one run after the other. Each dependency can be on success, failure, completion, or the If result.

**Running:** **Debug run** runs the pipeline in the app.
- **Stop** cancels the run.
- **Resume** reruns what failed, and what you changed since.
- The run monitor shows each attempt on a timeline.

**Publishing:** freezes a version for schedules to run.

## Schedules (Ctrl+0)

A trigger starts a published pipeline version.

**Timed triggers:**
- interval;
- daily, weekdays or weekly;
- cron in a time zone;
- once;
- tumbling windows.

**Event triggers:**
- app start;
- another pipeline finishing;
- a file arriving in a folder;
- a data-quality result;
- a SQL condition becoming true or changing;
- a named event, raised with **Raise event** or `hds-runtime raise-event NAME`;
- logging in (Linux);
- waking from sleep.

**Settings for each trigger:**
- what happens to runs missed while the computer was off;
- how many runs at once;
- an active period;
- maintenance windows, when runs wait or are skipped.

**Checking:** the history explains why each occurrence ran or did not, and the calendar lists the next 7 days.

Schedules run while the app is open. On Linux, Settings → Background runtime can install a user service (`hds-runtime`) that runs them while the app is closed. It opens only the connections you allow there.

## Source Control (Ctrl+7)

Git for the project:
- stage, discard and commit;
- history, branches, merges with a conflict view, and stashes;
- a diff that understands notebook cells.

**Remotes:** folders, or HTTPS remotes with a token kept in the vault. Push and pull happen only when you click them, after a review of what is sent.

**Safety:**
- A secret scanner blocks commits and pushes that contain keys or tokens.
- Git hooks never run.

## Warehouse (Ctrl+8)

A warehouse is a DuckDB database in your data folder.
- **Tables:** managed tables and views, and external tables over local Parquet, CSV or JSON files.
- **Loads:** replace, append, incremental and merge, each in one transaction with a history. An SCD2 helper keeps history of changing rows.
- **Backups:** back up, restore (with a safety backup first) and see storage use.

## Catalogue

**What it holds:** the project's tables, files and models, with your notes:
- descriptions, owners, tags and sensitive-data flags;
- a glossary.

**Searching:** across names, columns, notes and terms. Schema changes since the last look are listed for review.

**Lineage** shows where each table's data comes from and goes. Each link says whether it was seen in a run, read from SQL, or declared by you.

**Quality** runs checks that only read the data:
- not null, unique, duplicates;
- type, range, allowed values, pattern;
- references, freshness, schema, row count, reconciliation;
- custom SQL, which runs only after you approve it.

Scorecards and trends follow from the results. Failing-row examples are kept in memory only, and masked where a column is marked sensitive.

## Settings

Settings covers:
- **Appearance:** light or dark theme.
- **Network:** offline mode, and whether remote databases and update checks are allowed.
- **Updates:** checks, channel and release history. An update downloads only when you click it, is verified before it installs, and never installs by itself.
- **Background runtime:** Linux.
- **Audit log:** who changed what in this app.
- **About & data locations:** where the app keeps its data, and **Components**: the versions of the technologies this build is made with (Flutter, Dart, Rust, DuckDB, SQLite, libgit2, the database clients) and of the runtimes it carries (Python with ipykernel, pandas and pyarrow, Java, Spark). A runtime this build does not carry says "not bundled in this build". **Copy** copies the list as text, for bug reports. Every library, with its licence, is in `THIRD_PARTY_NOTICES.txt` in the installation folder and in the SBOM published with each release.

## Where things are kept

| What | Where |
| --- | --- |
| Projects | Wherever you create them (`.hdw` folders) |
| App settings, connections, run history, warehouses | The app's data folder (shown under Settings) |
| Passwords and tokens | The system credential vault, or an encrypted file if there is none |
| Logs | The app's log folder. Logs hold no SQL, passwords or connection settings |

Uninstalling the app removes the program only, never these folders.
