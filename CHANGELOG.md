# Changelog

All notable changes to this project are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- Documentation: a new README with screenshots, a documentation index and a support page. The installation guide, user guide and known issues are up to date for 0.2.1.

## [0.2.1] - 2026-12-24

Windows x64 and macOS (Apple Silicon) are back, next to Linux (ADR-0060).

### Added

- A Windows x64 installer and a macOS Apple Silicon disk image. They are not signed by a known developer, so the system warns before the first start. They carry no Python, Java, Spark or background runtime: notebooks use a Python you choose, and Spark scripts and the background runtime are shown as planned.
- macOS: the data of a 0.1.0 alpha is copied to the new app's folder at the first start; the original stays where it was. Users of the 0.1.0 alphas on Windows and macOS have to install this version by hand.

### Changed

- macOS: the app no longer runs in the App Sandbox, so projects can be reopened after a restart and your own Python can be used. The hardened runtime is on.

### Security

- Windows: a pipeline's local SQL runs only queries and a fixed list of other statement forms that can be checked completely, so SQL from a shared project cannot make Windows send your sign-in to another computer (HDS-123). `MERGE`, `CREATE MACRO`, `COPY FROM DATABASE` and settings that hold a path, among others, are refused there. Linux and macOS are unchanged.
- macOS: while an export is written, a link put in the destination folder by someone else can no longer make it overwrite another file (HDS-146).
- Linux: the temporary folder that recipe, pipeline and DuckDB file exports pass through can be opened only by you (HDS-146).

### Fixed

- Windows: exports written by DuckDB (query results, tables, recipes and pipeline copies) work, also to paths longer than 260 characters (HDS-144). A DuckDB file still cannot be open in two places at once there, such as a connection and a scheduled pipeline (HDS-145).
- Linux: the packages no longer contain `libdartjni.so`, an unused Android helper library (HDS-142).

## [0.2.0] - 2026-12-24

First stable release, on Linux (x64 AppImage and .deb). It contains everything in 0.2.0-alpha.1 to 0.2.0-alpha.3 (see their sections in CHANGELOG.md) plus the changes below. Windows and macOS builds are paused (ADR-0056).

### Added

- **Settings > About > Components** lists the versions of the technologies the app is built on and the runtimes it carries, each with where the version comes from: the handuFORGE engine and the bundled background runtime (`hds-runtime --version`); Flutter (recorded by the flutter tool at build time) and Dart (the running VM); the Rust compiler (its own `rustc --version`, recorded when the engine is built) and flutter_rust_bridge; DuckDB, SQLite and libgit2 (asked at run time) and the PostgreSQL and MySQL/MariaDB client crates (from `Cargo.lock`); the bundled Python with ipykernel, pandas and pyarrow (the bundled interpreter is asked), the Temurin Java runtime (`jre/release`) and Apache Spark (`spark/RELEASE`); and the operating system. A runtime the build does not carry shows "not bundled in this build", and a version that cannot be read says why; none is typed by hand. **Copy** puts the list on the clipboard as plain text for bug reports. The section points to `THIRD_PARTY_NOTICES.txt` and the release's CycloneDX SBOM for the full list of libraries.
- `handu_forge --print-components` prints the same list as plain text and exits without opening a window or a data folder. The release smoke test (`scripts/ci/smoke-bundle.sh`, run by CI and by the release on the bundle, the AppImage and the `.deb`) uses it and fails when a bundled runtime that is present is not listed with the version its own files name (`python3 --version` and the `*.dist-info` folders, `jre/release`, `spark/RELEASE`), when an absent one is not "not bundled", when the engine or `hds-runtime` is not the workspace version, or when Flutter or the Rust compiler differ from the workflow's pinned `FLUTTER_VERSION` and `RUST_VERSION`.

## [0.2.0-alpha.3] - 2026-12-24

### Security

These fix the findings of the security scan of 2026-12-22 (`docs/security/scan-2026-12-22.md`, ISSUE_REGISTER HDS-119 to HDS-122). They were tested on Linux only.

- **Projects from other people can no longer write or read outside their folder through symbolic links.** Saving, deleting and versioning models, recipes, pipelines, notebooks and catalogue files, project backups, and Git checkouts, merges, stashes, staging and conflict resolution all refuse to follow a link out of the project. A link to a trusted notebook is not trusted. Known gaps: a link planted at the name libgit2 gives a rename conflict (HDS-127), and a link created between the check and the write (HDS-128).
- **Project files that are pipes or devices no longer hang the app.** Model, catalogue, project, recipe, pipeline and image files are read only when they are ordinary files, and only up to a size limit; recipe sources and warehouse loads from a file must be ordinary files. SQL that names such a file can still block (HDS-129).
- **Trust and schedule pins now cover everything that runs.** A notebook's warehouse and Python environment are part of what you trust. Saving a notebook keeps its trust only if what you edited came from the trusted version. **Approve** approves the rule you were shown, not a later change, and switching a rule on or off approves nothing. An approval is tied to the check's kind and table. A pipeline file cannot bring its own pinned copy of a child pipeline. Data-quality triggers act only on quality runs recorded on this computer.
- **Windows network shares are refused in more places.** Paths such as `\\server\share` (opening one on Windows sends your sign-in hash) are refused in Check integrity, the Catalogue, warehouse loads, connection files, recipe SQL and calculated columns, the views of DuckDB files, pipeline SQL and Copy destinations, and every export.
- **SQL Studio's confirmation for data-changing statements reads SQL the way the database does.** It follows each database's rules for comments, strings and escapes, including MySQL and MariaDB executable and versioned comments, and asks for more kinds of statement (`PREPARE`/`EXECUTE`, `EXPLAIN ANALYZE`, `COPY`, `LOAD`, `CREATE OR REPLACE`, `DO`, `CALL`). The formatter no longer moves code into a MySQL `#` comment.
- **Read-only connections are harder to get around.** Read-only MySQL and MariaDB refuse `OUTFILE` and `DUMPFILE` in any spelling. Read-only PostgreSQL refuses a list of functions that act outside the read-only transaction. DuckDB connections check that an export is one statement.
- **Shared DuckDB SQL cannot load extensions or import databases.** `IMPORT DATABASE`, DuckDB external resources and attach types that name an extension file are refused.
- **Pipelines from other people ask before they change data.** SQL that changes data, Local DuckDB activities, SQLite settings that write (also behind `EXPLAIN`) and destinations outside the project need your approval. Copy queries run in the database's read-only mode, except in a MySQL or MariaDB transaction that is already open and on DuckDB connections (HDS-126). On a writable PostgreSQL connection, SQL that only calls functions with side effects is not yet asked about (HDS-124).
- **The offline Python install cannot be tricked into building a package from a local file.** Names that pip would read as archives are refused, and pip runs in an empty private folder.
- **Notebook output is no longer readable by other users of the same computer** on Linux (the same code is used on macOS, where it has not been tested): kernels talk to the app through private local sockets instead of network ports. On Windows they still use local network ports. With network access blocked, kernels also cannot accept connections.
- **Connection exports tie each password to its connection.** An export whose host or other settings were changed is refused. Passwords in exports from earlier versions are imported only after you confirm.
- **CSV exports protect against spreadsheet formulas.** Text that starts with `=`, `+`, `-`, `@`, a tab or a carriage return gets a leading `'`. This is on by default and can be turned off in the export menus.
- Exports write through a temporary file with a random name and never replace a file that appeared in the meantime.
- From an AppImage, the background runtime's startup unit runs a private copy of the runtime, not the AppImage's temporary mount.
- A repository's own Git settings can no longer make the app read files elsewhere, use a folder remote you did not add, or push to an address it did not show.
- The release's signing tool is built in a separate job without access to the release secrets (not yet run on GitHub; it is checked by the next release).

### Changed

- **Linked Git hooks are refused.** A repository with a symbolic link anywhere in `.git`, `.git/hooks` included, no longer opens. Keep hook scripts in the project and set `core.hooksPath` to their folder; that is accepted. Repositories whose settings use `[include]`, or point `core.excludesFile` or `core.attributesFile` outside the project, are refused until the setting is removed with Git. Source Control no longer lists submodules.
- **Some pipeline SQL is refused.** In local SQL activities, statements other than queries may not use `PREPARE` or `EXECUTE` as plain words (put a column named `execute` or `prepare` in quotes), and a statement that is not a query must start with a keyword, so the bracketed form `(PIVOT t ON a)` is refused (write `PIVOT t ON a`). Statements with the words `EXTERNAL RESOURCE` are refused in every DuckDB session. Pipeline SQL may also use only a fixed list of table functions and pragmas, may not call macros or use `IMPORT DATABASE`, and must write the file name in `ATTACH` and `COPY` as plain text.
- **Network shares are refused for pipelines and connections.** Pipeline SQL, Copy and Run recipe destinations and warehouse loads may not name a network share. A saved connection whose database or certificate file is on a share is still listed but does not connect until you change the path: copy the file to this computer, or use a mapped drive letter. On Linux, paths that start with `//` are refused too.
- **Notebooks need Python 3.11 or newer.** Python 3.9 and 3.10 are refused. Environments made from them earlier are kept and listed with the reason.
- **Some things ask once more after the upgrade:** custom quality rules approved earlier need approval again; notebooks that set a warehouse or environment need trusting again, and their schedules saving again; quality runs from before the upgrade start no data-quality trigger.
- Read-only PostgreSQL connections, and exports on any connection, refuse a query that only mentions one of the refused function names, for example a column called `dblink`.

### Fixed

- The Rust dependency `saa` was updated from a yanked version (HDS-115).
- The third-party notices now include libgit2's licence (with its linking exception and the LGPL text for LibXDiff) and the licence texts of RE2, Zstandard and the Parquet code inside DuckDB.

## [0.2.0-alpha.2] - 2026-12-22

### Fixed

- **KDE Plasma showed two title bars and two close buttons** (HDS-113). On Linux the app now keeps the desktop's own title bar and draws no window buttons of its own, on Wayland and X11 (ADR-0057). Windows and macOS keep the app-drawn frame.
- **KDE showed a generic "W" icon** for the window (HDS-114): the window's application id and the desktop entry now match (`com.handu.handuforge`).
- **Small windows clipped the title bar and Home page.** At the minimum size (800×560) the title bar was 195 px too wide and the Home welcome header 413 px too tall. The title bar now drops its labels and collapses the search box as the window narrows, and the welcome buttons move under the text.
- **Security: a saved Git token could be sent to another host** (HDS-118). A remote address such as `https://github.com?@other.example/r.git` passed the host check as github.com but was requested from other.example. Both now read the address the same way, and the final request is checked again before the token is attached.
- **Security: files beside a notebook could run inside a trusted notebook** (HDS-116). The notebook's folder is no longer searched by `import`. **Changed behaviour:** a notebook that imports its project's own modules now adds the folder itself, in a cell: `import os, sys; sys.path.append(os.getcwd())`.
- **Security: the release could pick a fork's CI run** (HDS-117). Only a run of the merged pull request, from this repository's own branch, is released.
- In dark theme, the info icon of a notification was white on a light background.

### Changed

- **New app icon** from the owner's icon package, on Linux (every hicolor size from 16 to 512 px), Windows, macOS, iOS and Android (with an adaptive icon). `scripts/brand/make_icons.py` regenerates them.
- **The last old identifiers are renamed** (ADR-0057), and data saved under the old ones is still found:
  - Passwords in the system's credential vault are saved under `com.handu.handuforge`. Ones saved earlier are still read, and copied to the new name.
  - New installs keep their data in a `handuFORGE` folder. Installs from before keep their folder.
  - New projects, catalogue, glossary and quality files carry `handuforge-…` format tags. Existing files keep theirs. **Projects created by this version do not open in 0.2.0-alpha.1 or older.**
  - Log files are named `handuforge.<date>.log`.
  - The bundle ids (macOS, iOS) and the Android application id are `com.handu.handuforge`.
- **Design** (ADR-0058): in light theme the title bar and sidebar are light too. The decorative tiles use one accent colour, and colour is kept for state. Settings has a section index. "FORGE" in the wordmark and the splash use the blue of the new logo. Every workspace uses the shared type, colour and spacing tokens.

## [0.2.0-alpha.1] - 2026-12-21

This release is published for Linux only (AppImage and `.deb`); Windows and macOS builds are paused (ADR-0056). CI now runs once, on the pull request to `main`, compiles the engine once and runs the end-to-end tests against the release-built engine; the release packages the bundle CI built and tested, smoke tests the AppImage and the `.deb`, attests build provenance for every file, and publishes from a checked draft.

### Changed

- **The product is now handuFORGE** (ADR-0055), with a new logo as the app icon on every platform.
  - The program is `handu_forge`, and release files are named `handu-forge-<version>-<os>-<arch>…`.
  - The Linux package is `handu-forge`; it replaces `handu-data-studio`.
  - Settings, saved connections and passwords, projects and the background runtime carry over: their folders and identifiers keep their earlier names.
  - Versions 0.1.0-alpha.4 and older do not offer this version as an update, because of the new file names. Install it once by hand; it upgrades in place.
- The title bar shows the logo, the name and the running version at the top left.
- A splash screen with the logo shows while the app starts, and fades into the workbench as soon as it is ready.
- Everything that loads or runs shows the same spinner or activity bar, so the app never looks stuck.

### Fixed

- The release build failed on a lint added in Rust 1.100 (HDS-103), then on a test that assumed the older Cargo folder layout (HDS-104), then on a test that did not compile on Windows (HDS-105), and its packaging steps stopped at the licence notices (HDS-110).
- On Windows, a schedule pinned to a Git commit no longer refuses an unchanged recipe or script because Git converted its line endings (HDS-106).
- Deleting a trusted notebook now also removes its trust record on macOS and Windows (HDS-106).
- A failed update download is closed before it is deleted, so Windows removes it (HDS-106).
- The macOS app now links the system zlib and iconv that Git sync needs; the macOS build failed without them (HDS-109).
- Two tests that the full local run caught: the SQL Studio integration test waited forever on the confirmation for data-changing statements (HDS-101), and the Spark kernel test sometimes failed on Spark's own log lines (HDS-102).

### Security

- In offline mode, or with the new **Block network access for Python** button in Notebooks > Python, Python kernels and Python script activities can no longer reach the network on Linux 6.7 or later (ADR-0047). That covers TCP connections (even to this machine), binding other ports, UDP and other internet sockets, and the same for programs they start.
  - Where this cannot be enforced (older Linux, Windows, macOS), such kernels are refused instead of running unrestricted.
- `scripts/scenario_g.sh` checks offline operation against captured traffic (Scenario G). The app's work runs in a network namespace with no route out, under `strace`. Every destination is checked: with offline mode on, nothing may leave the computer.

### Added

- **`hds.emit("name")`** in notebooks, Python scripts and Spark scripts raises a custom event that schedules wait for (ADR-0054). A schedule never restarts its own pipeline for an event that pipeline raised.
- **Spark in local mode** (ADR-0053), in the Linux packages: a bundled Eclipse Temurin JRE 17 and Apache Spark 4.2.1, checked against pinned checksums when the package is built.
  - `hds.spark()` and `%%spark_sql` cells in notebooks;
  - `hds.spark_table()` to read warehouse tables, and `hds.write()` to write Spark results back;
  - a **Spark script** pipeline activity.

  Spark has no web UI, downloads nothing, and listens only on this computer. It does not run in offline mode.
- **Zoom, Fit and an overview map in the pipeline editor** (ADR-0052). The pipeline editor and the Data Modeler now use one shared canvas.
- **Python is bundled in the Linux packages** (ADR-0051): CPython 3.12 with ipykernel, pandas and pyarrow. Notebooks and Python activities work without installing Python. Everything is pinned by SHA-256 and fetched only when the package is built, never by the app.
- **Sign In with GitHub** (ADR-0050) on github.com remotes in Source Control: the OAuth device flow. Enter the code shown on GitHub's page, and the token is saved for github.com in the vault, like a pasted one. It is offered only in builds with a GitHub OAuth client id set, and refused in offline mode.
- **Schedules pinned to a Git commit** (ADR-0049). The schedule editor's **Git commit** field takes a commit, branch or tag. The schedule then runs the pipeline as that commit holds it, with its recipes, notebooks and scripts pinned to the commit's content. A run refuses inputs whose working copy differs, and the Schedules page shows which commit runs.
- **Custom Python data-quality rules** (ADR-0048). Write `check(df)` for a warehouse table; it returns the rows that break the rule, a True/False Series, or a count.
  - It runs in a fresh kernel with the kernel limits and network block.
  - Like custom SQL, it runs only once approved on this computer.

### Changed

- The app draws its whole window on Windows, Linux and macOS (ADR-0033). The system title bar and its buttons are gone.
  - Minimize, maximize or restore, and close sit at the right of the app's title bar on Windows and Linux, and at the left in the macOS style on macOS.
  - Drag the title bar's empty space or the product name to move the window, and double-click it to maximize or restore. On Linux the window can be resized from every edge.
  - The start-up screen, the start-up failure screen and narrow windows keep a title bar that can be dragged, with the window buttons.
  - `HDS_SYSTEM_FRAME=1` keeps the system's title bar, for window managers that cannot move or resize an undecorated window.

- New visual design across the app (ADR-0018):
  - bundled Inter and JetBrains Mono fonts (OFL), so the app looks the same on every platform;
  - a dark title bar and navigation around light or dark work surfaces;
  - compact outlined controls with square corners;
  - labelled primary toolbar actions that fall back to icons when space is short.
- Data grid: stronger column headers, with an icon for each column type family (number, text, date, nested…).
- Connections:
  - with nothing selected, the pane shows an overview table of every saved connection (type, target, access, live status) instead of an empty page;
  - folders start expanded;
  - connection details use property cards.
- SQL Studio:
  - the editor has a line-number gutter and no form-field outline;
  - Run, Run all and Explain carry labels;
  - the query library switches Saved/History with compact tabs.
- Settings is rebuilt from section cards and full-width setting rows; the theme switch shows icons.
- The Data Modeler inspector's dropdowns are outlined like its text fields.
- The Data Explorer and SQL Studio share one document tab strip (ADR-0019). It offers:
  - middle-click to close;
  - a context menu with Close, Close Others, Close to the Right and Close All;
  - drag to reorder;
  - a dot for unsaved text and a busy indicator.

  Closing several SQL tabs with unsaved text asks once.

### Added

- **User documentation:** [USER_GUIDE.md](USER_GUIDE.md), [INSTALLATION.md](INSTALLATION.md) and [KNOWN_ISSUES.md](KNOWN_ISSUES.md); the README lists every workspace.
- **Performance and soak tests:**
  - a Data Explorer benchmark on CSV and Parquet, 1 and 10 million rows (PERFORMANCE_REPORT.md);
  - a simulated week of scheduled work through the job service, with a restart, a sleep and a change to summer time.
- **Software bill of materials and third-party notices** (ADR-0046).
  - Each release attaches a CycloneDX SBOM listing every Rust crate, Dart package and font that ships.
  - Every package includes `THIRD_PARTY_NOTICES.txt`, `LICENSE` and `NOTICE`.
  - CI and the release check that each shipped component's licence is on the allow-list.
- **Background runtime in the Linux packages:** the `.deb` and the AppImage include `hds-runtime` next to the app, so schedules can run with the app closed. Windows and macOS packages do not include it yet.
- **Draining stops:**
  - On `SIGTERM` (systemd, or a package upgrade) the background runtime starts nothing new and lets runs in progress finish, for up to 60 seconds, before stopping.
  - `hds-runtime stop --drain` does the same from a terminal.
  - The `.deb` stops running runtimes this way before an upgrade or removal.
- **Login and wake triggers** (ADR-0045): a trigger can run when you log in to the computer (Linux, read from systemd-logind; network logins optional) or when the computer wakes from sleep.
- **Custom-event triggers** (ADR-0044): a trigger can wait for an event by name. Raise it with Raise event on the trigger's page or from a terminal with `hds-runtime raise-event NAME`. Each event starts one run; events raised while the trigger is off do not count.
- **SQL-condition triggers** (ADR-0043): a trigger can check one read-only query on a connection every 1 minute to once a day. It starts its pipeline when the first value becomes true or whenever it changes. Queries that write are refused. Only a hash of the value is kept. The background runtime checks only on connections allowed for it.
- **Schedules calendar:** the calendar button lists the runs due over the next 7 days, by day, with the runs a maintenance window holds or skips marked.
- **Maintenance windows** (ADR-0042): a timed schedule can name times of the week when its runs do not start. A window holds runs until it ends, then the missed-run setting decides, or skips them. The preview marks affected runs, and the history says which window held or skipped each one.
- **Pipelines:** drag the dot on an activity's right edge onto another activity to make it run after the first. Links that exist already or would make a loop are refused with the reason.
- **Load to warehouse activity** (ADR-0041): pipelines load a CSV, JSON Lines or Parquet file into a warehouse table, replacing it, appending, appending rows past a watermark, or merging on key columns. The rows inserted, updated and deleted are the activity's output, so an If activity can act on them. Scenario A (SQLite and PostgreSQL sources, loads, data-quality checks and a conditional summary) now runs end to end as a test.
- **Kernel limits** (ADR-0040): Notebooks > Python sets the most memory and processor time a kernel may use, for notebooks and Notebook and Python script activities. Linux enforces them; the app says when the operating system does not. Starting several kernels at once no longer fails now and then with a reset connection.
- **Python script activity** (ADR-0039): runs a Python file from the project's `scripts` folder in a fresh kernel, with the same `hds` SDK as notebooks. A script runs only after you review its code in the activity and choose Trust; any later change needs a new review, and schedules refuse a script that changed since they were saved.
- **For each and Until activities** (ADR-0038): For each runs another pipeline once for each item of a list (a variable or an earlier output), up to 8 at once; Until runs one again, with the variables it ended with, until a test of how it ended holds, at most a set number of times. Both are pinned into schedules like Run pipeline.
- **Run pipeline activity** (ADR-0037): runs another pipeline of the project to the end as part of the run, setting its variables. It fails when the other pipeline fails. A schedule keeps a copy of every pipeline it calls as it was when the schedule was saved; a pipeline cannot run itself, directly or through others.
- **If activity** in pipelines (ADR-0036): tests a run variable or an earlier activity's output (equals, greater than, contains, is empty…) against a value. Activities that depend on it **when true** or **when false** run on one branch; the others are skipped. A test that cannot be made (a missing value, a text compared with a number) fails the activity instead of choosing a branch.
- **Notebook activity** in pipelines (ADR-0035): runs every code cell of a project notebook in a fresh kernel, with parameters that replace the notebook's own (`hds.params()`). Only a notebook trusted on this computer runs, and a schedule refuses a notebook that changed after the schedule was saved. The run stops at the first failing cell and names it; cell outputs are not written back to the file; values passed to `hds.output()` become the activity's output. Cancelling or timing out stops the kernel. It runs in the app and in the background runtime (where warehouses are read-only), so a data-quality trigger can start a remediation notebook.
- **Audit log** (ADR-0034): Settings → Audit log lists what was done in the app on this computer: connection changes and exports, data-changing SQL (statement kinds only), Git commits, pushes, pulls, merges and discards, schedules, quality rules and approvals, notebook trust, Python packages, warehouse drops and restores, update installation, network settings and the background runtime. Entries hold no SQL text, data or secrets, cannot be changed or removed in the app, and are hash-chained: **Check integrity** finds an entry changed, inserted or removed outside the app. **Export…** writes JSON Lines.
- Data quality, a tab of the Catalogue (ADR-0031): rules about warehouse and connection tables, checked when you ask.
  - Thirteen checks: no missing values, unique keys, duplicate rows, value type, value range, allowed values, patterns, references to another table, freshness, the expected columns, row counts, row counts reconciled with another table, and your own SQL.
  - Each rule fails or warns, as you choose. Row checks take a threshold: a number of failing rows, a share of rows, or both.
  - Rules are kept in the project's `catalog/quality.json`, so they travel with the project and with Git. Results stay on this computer.
  - Scorecards for each table and for all tables, the pass rate of each run over time, each rule's history, and what each rule found ("51 of 5000 rows have no amount").
  - Up to 20 failing rows are shown as examples. Values of columns or tables flagged sensitive in the catalogue are hidden, and examples are never saved.
  - Checks only read. Connection tables are checked only while you have the connection open. Your own SQL must be a single query that reads, and a query that arrives another way (for example a pull) runs only after you review and approve it on this computer.
- Data quality in pipelines and schedules (ADR-0032):
  - a **Data quality** pipeline activity checks the rules of a table, or of every table, and fails when a rule fails (or warns, if you choose), could not be checked, or was skipped. Its results appear in Catalogue, Quality with the others, and its message names the rules and the quality run;
  - a **When data-quality rules fail** trigger starts a pipeline each time checks find a failed rule of a table, or of any table, with warnings counting too if you choose. Checks from the Catalogue, from your own runs and from pipelines count;
  - checks made by a run such a trigger started are noted in the history, not run, so a fix that checks again and still fails does not start itself over and over;
  - scheduled checks and triggers never upgrade a project on their own: a project from an older version is refused until you open it in the app;
  - in the background runtime, warehouses are opened read-only for the check and closed after it.
  Remediation notebooks are planned; they need a Notebook pipeline activity.
  - An asset's details have a Quality button. Custom Python rules are listed as planned.
- Lineage, a tab of the Catalogue (ADR-0030): where an asset's data comes from and where it goes.
  - Built from what the project already holds: warehouse loads, views and external tables; pipeline SQL, Copy and Run recipe activities and their runs; Data Preparation recipes; data models; and what notebooks read and write through the `hds` module and their SQL cells. Nothing is connected to or run to find out.
  - Every link says how it is known: **observed** (the app did it: a load from a file, a pipeline run, a notebook's `hds.table` or `hds.write`), **declared** (a definition the app runs, or a link you declared) or **inferred** (read from SQL text, or matched by name). Lines are solid, dashed or dotted to match.
  - Gaps are shown, not filled in: SQL the parser cannot read, a view whose definition cannot be read, a notebook with nothing seen, or a connection not saved on this computer gets a warning mark and a note.
  - Column-level lineage where it can be read reliably (a single SELECT whose columns name their tables): pick a column to highlight where it comes from and goes, copied as is or computed.
  - "Declare Lineage…" records what an asset comes from and feeds, for example what a notebook's Python reads, or a report another tool exports. It is kept with the asset's other notes in `catalog/assets.json`.
  - Up to 10 steps each way and 150 nodes. Pan and zoom, focus on any node, and open catalogued nodes in Assets. An asset's details have a Lineage button.
- SQL reading for lineage uses the `sqlparser` crate (Apache-2.0) with each engine's dialect.
- The warehouse load history now names the tables and files a query load read, without keeping its SQL text.
- Catalogue workspace (Governance, ADR-0029): find, describe and classify the project's data.
  - Lists the project's files, pipelines, recipes, notebooks and designed tables, and the tables and views of the local warehouses. Refresh reads them again; nothing is sent anywhere.
  - Read a Connection lists the tables and views of a database you have connected to, with their columns, never their rows, up to a limit you set. The catalogue never connects on its own.
  - For each asset: a description, owner, classification (public, internal, confidential, restricted), sensitive-data categories, tags, glossary terms, notes on each column, and a retention period that is declared only (the app never deletes data because of it). Changes are saved when you press Save, and you are asked before unsaved changes are dropped.
  - All of this is kept in the project's `catalog/` folder as readable JSON, so it travels with the project and with Git. What this computer found is kept in the project database and is not committed.
  - Column names such as `email`, `iban` or `password` suggest a sensitivity, never applied until you mark it.
  - Schema changes (columns added, removed, retyped, made nullable or not, reordered) are recorded at each read and shown until you mark them reviewed.
  - Assets that disappear are marked missing, not removed; Forget removes this computer's record, and Move Notes moves the notes of a renamed table to its new name.
  - Search by name, column, description, tag, term or synonym, owner or classification, with filters for kind, classification, sensitivity, tag, owner, term, sensitive data, schema changes and missing assets.
  - A glossary of business terms with definitions, synonyms and owners; a term in use cannot be removed.
- Background runtime (ADR-0028, Linux): `hds-runtime` runs schedules and event triggers while the app is closed.
  - Set it up in Settings, Background runtime, which installs a systemd user unit that starts it at login. The card shows the start mode systemd reports (at login, at boot with lingering, manual or not installed), and it can stop or remove the runtime.
  - While it runs, the app defers to it. App starts, Run now and cancellations reach it over a private local socket (owner-only, token-checked, no TCP).
  - It opens only the connections you allow for runs without the app, with passwords from the system vault.
  - The command line has `hds-runtime status` and `hds-runtime stop`.
  - Not yet included in the installers, and not available on Windows or macOS.

- Schedules workspace (Ctrl+0, ADR-0026): triggers that run a pipeline on a schedule while the app is open.
  - Every N minutes or hours, daily, weekdays or weekly at a time, a cron expression (in an IANA time zone, by default the computer's), once, or consecutive time windows. The editor previews the next five runs and refuses an invalid schedule with the reason.
  - Saving a trigger publishes the pipeline as it is and pins that version; later edits to the pipeline take effect when the trigger is saved again.
  - Runs missed while the app was closed follow the trigger's policy: skip, run the latest once, or catch up (oldest first, up to a limit). Runs at once can be limited per trigger (and to two overall).
  - Run now (also on a turned-off trigger), turn on or off, cancel runs in progress, and remove with confirmation; removal keeps the history.
  - A history for each trigger lists every occurrence with when it was due, whether it ran or was skipped and why, and the run it started with its outcome. Scheduled runs also appear in the pipeline's run history and can be stopped there.
  - The scheduler stops cleanly when the window closes; runs left running by a crash are recorded as failed at the next start.
- Event triggers in the Schedules workspace (ADR-0027):
  - When the app starts: runs once each time the app starts.
  - When a pipeline finishes: runs after another pipeline's run succeeds, fails, or ends either way. Only runs started by triggers count, unless you also count runs you start yourself. Chains that would make pipelines start each other in a loop are refused.
  - When a file arrives: watches a folder you choose (optionally with its subfolders) for files matching a pattern such as `*.csv; *.parquet`. A file runs once it has stayed unchanged for a settle time you set; a file replaced with new content runs again. Files already in the folder when the trigger starts watching are noted in the history, not run. A folder that cannot be read is shown on the trigger. File contents are never read and nothing is uploaded.
  - Each event runs at most once, also after a crash or restart, and the history says which run or file started it. Events while a trigger is turned off are not counted.
- Notebooks workspace (Ctrl+9, ADR-0025): Jupyter notebooks in the project's `notebooks` folder, run by a local Python kernel.
  - Python, SQL, Markdown and raw cells, with run, run all (stops at the first error), interrupt, restart and shut down, execution counts and timings. Shift+Enter runs a cell and moves to the next.
  - Outputs: text, errors, tables, PNG images and Markdown. HTML, JavaScript and SVG are never rendered.
  - `input()` prompts are answered in the cell.
  - SQL cells run in a chosen warehouse.
  - The `hds` module reads warehouse tables (`hds.table`, `hds.sql`), writes DataFrames back (`hds.write`), and reads parameters (`hds.params`). `hds.output` records values.
  - Notebooks made elsewhere are imported untrusted and cannot run until you review and trust them.
  - The app never searches for or downloads Python: you choose an interpreter. Environments are created in the app's data folder and get packages only from wheel files you pick, offline.
  - Interrupting a kernel is not available on Windows yet; restart instead.
- Warehouse workspace (Ctrl+8, ADR-0024): local DuckDB warehouses in the app's data folder.
  - An explorer of schemas, tables, views and external tables, with columns and the first 500 rows, and a SQL tab.
  - Loads from a local file or a query, each in one transaction that rolls back completely on any error:
    - replace, append, incremental by a watermark column;
    - merge by key columns, optionally deleting rows whose key is missing from the source.
  - An SCD2 helper keeping `valid_from`, `valid_to` and `is_current`, with tracked columns, closing of missing keys and an effective time.
  - External tables over local Parquet, CSV or JSON files (globs and Hive partitioning). Removing one never touches the files.
  - Backups as full copies. Restore saves the current state first, and deleting a backup asks first.
  - A load history, and storage usage: file, write-ahead log, backups and approximate per-table size.
  - Removing a warehouse moves its folder to `warehouses/.deleted` instead of erasing it.
  - Extension installation stays blocked, and remote addresses are refused.
- Source Control workspace (Ctrl+7, ADR-0023) for the open project:
  - start version control with a `.gitignore` that keeps local history, backups, the project database and secret files out;
  - stage, unstage and discard (tracked files only, after confirmation), and commit with a name and email kept in the repository;
  - a diff viewer for text and, cell by cell, for notebooks;
  - history with each commit's files and changes; branches (create, switch, merge, delete); stashes;
  - merges that stop on conflicts, with the three versions side by side and Keep Ours, Take Theirs or Mark Resolved, and Abort Merge;
  - remotes that are folders on this computer or `https://` addresses, with a token kept in the system vault or the encrypted credential file;
  - fetch, pull, and push after a review of the destination, commits, files and scanner findings;
  - clone a repository and open it as a project.
- A secret scanner stops commits and pushes of key files, `.env` files and known token formats, and asks before committing lines that may hold passwords. Findings never show the secret.
- Git sync is a new kind of network use (`GitSync`). Offline mode blocks it; repository hooks never run.
- Pipelines workspace (Ctrl+6, ADR-0022):
  - pipelines are project files (`pipelines/<id>.hdp.json`) with import, export and delete to the project history;
  - a canvas of activities with dependency arrows labelled by condition; drag to move;
  - an inspector for SQL, Copy to file, Run recipe, Wait, Set variable and Fail activities, their dependencies and conditions, timeouts, retries and the enabled flag;
  - problems are listed as you edit, and Run stays off until they are fixed;
  - **Run** saves and runs the pipeline in the app; **Stop run** cancels it; **Resume** reruns a failed, cancelled or interrupted run;
  - a run monitor with the pipeline's runs and, for each, every attempt with status, duration, message and a timeline bar;
  - SQL and Copy run on an open connection or on Local DuckDB (Parquet copies on Local DuckDB only); output files are not replaced unless Replace is on.
- Pipeline runtime library (`hds-runtime`, ADR-0021). It provides:
  - pipeline documents and validation;
  - a DAG executor with success, failure, completion and skip conditions, parallel branches, retries with backoff, timeouts, cancellation, and resuming failed runs;
  - immutable published versions;
  - run history in `runtime.sqlite`, recorded as runs progress, with crash recovery.
- Data Preparation reads a sheet of an Excel or OpenDocument workbook, or a table or view of an open connection, as a recipe's input or as a join or union source (ADR-0020):
  - the rows are copied into the recipe's session once;
  - a changed workbook is read again on its own, and **Read database tables again** refreshes table copies;
  - **Stop** cancels a table read;
  - recipes that use these sources are saved as format 2, and all other recipes stay format 1.
- Home is an overview:
  - project statistics, quick actions and recent projects;
  - an environment card showing the engine version, network policy and credential store as reported by the engine.
- Title bar command search (opens the command palette, Ctrl+K), plus project and network chips.
- Open tabs come back on the next launch:
  - Explorer files, database tables and SQL consoles;
  - SQL Studio queries with their target and row limit;
  - the active tab of each workspace.

  Results, filters and sort order are not kept. Restoring never opens a database connection. Tabs whose files have moved are skipped, and one message lists how many.
- Ctrl+Tab and Ctrl+Shift+Tab cycle the tabs of the current workspace.
- The SQL Studio library, the Data Modeler inspector and the Data Preparation step list can be resized, and keep their widths between launches.
- Data Modeler **Compare with database**: compares the model with a connection's tables and lists the ALTER statements that would make the database match. Each step is marked when it may lose data; changes the database cannot make in place are listed with the reason. The script can be copied, or run after a confirmation that counts the risky statements. Dropping tables that are not in the model is opt-in.
- SQL Studio exports the full result of a query on a connection to CSV or JSON Lines. Rows stream from the database to the file without the row limit, the export can be cancelled, and only a single reading query is accepted.
- SQL Studio signature help: inside a function call, a hint shows the parameters and underlines the one being typed. It covers common built-ins per engine, plus a PostgreSQL database's own functions.
- Data Modeler alignment guides: a dragged table snaps into line with the edges or centres of nearby tables, shown by a dashed guide.
- A keyboard-only test covers moving around the app with Tab, Enter, Space, the palette and shortcuts.
- Golden image tests in light and dark for the design system's surfaces, the Home overview and SQL Studio (run on Linux).
- `integration_test/ui_tour_test.dart`: a real-engine tour of every workspace in light, dark and 1280×720, with optional screenshots (`--dart-define=HDS_SHOTS=<dir>`).

### Fixed
- After a `.deb` upgrade the background runtime stayed stopped until the next login (HDS-100). Services registered from this version on are started again by systemd.
- Accessibility (HDS-097, HDS-098, HDS-099):
  - text meets WCAG AA contrast in both themes: primary buttons in the dark theme, NULL markers, success chips and selected items;
  - every button, menu, status-bar item and search field is at least 24 px tall;
  - Settings switches carry their names for screen readers.
- Two activities of one background run that used the same warehouse at the same time each opened their own copy, and one load's rows could be lost without an error (HDS-096). They now share one open warehouse.
- Security: a recipe from a shared project could run hidden DuckDB statements when opened, by hiding them in a nested comment or an `E'…'` string (HDS-063). DuckDB's own parser now decides what one statement is before anything runs.
- Security: read-only PostgreSQL and MySQL/MariaDB connections could be made to write with backslash-escaped strings (HDS-064). Each engine's SQL is now split by its own rules, and the server prepares each statement before it runs on a read-only connection.
- Security: a Data Modeler default such as `0, DROP COLUMN x`, or a model name with a line break, could add statements to the DDL that **Apply** runs (HDS-065).
- Security: a cloned repository's configuration (`pushurl`, `insteadOf`) could send your Git token to another server; tokens now go only to the host they were saved for, and the push review shows where the push goes (HDS-067).
- Security: `git://`, SSH and network-share remotes from a cloned repository are refused, so Git never connects without the network policy (HDS-068); a repository whose working folder is not the project folder (`core.worktree`) is not opened (HDS-069).
- Security: the push review scans every commit sent, names in any case and UTF-16 text, and blocks the project database (HDS-070).
- Security: a file planted beside a notebook in a shared project (`ipykernel_launcher.py`) ran when a kernel started, before the notebook was trusted. Kernels now start in a private folder, only for trusted notebooks (HDS-071).
- Security: an offline package install could follow URLs and options in a requirements file; requirements are now package names and versions only (HDS-072). Files that are links to devices are no longer read as pipelines, recipes or notebooks (HDS-073), and release builds ignore the background runtime's test variables (HDS-074).
- Security: new server connections check the server's certificate ("verify full") by default, and the dialog warns when a weaker mode would send the password to a server whose identity is not checked (HDS-075). Saved connections keep their mode.
- Security: saving a connection as read-only now closes its open session instead of leaving it writable until a manual reconnect, and **Test** no longer sends the saved password to a newly typed host (HDS-076).
- Security: connection exports with passwords need an 8-character passphrase typed twice, use a stronger key derivation and are written readable by you only (HDS-077).
- Security: database libraries no longer write statement text or server notices to the log, and the app's data, log and cache folders are private to your user (HDS-078). Blocking database connections now also stops new connections of open sessions (HDS-079).
- Security: **Keep Ours** and **Take Theirs** ask before discarding the other side of a conflict (HDS-080). SQL Studio asks before running statements that change data or structure on a writable connection (HDS-081). Release links from the update check open only pages of this repository, and the app opens only GitHub pages over HTTPS (HDS-082).
- Security: a schedule runs a recipe only as it was when the schedule was saved; after a change (for example a Git pull) the run fails until the schedule is saved again (HDS-083). Custom SQL rule approvals are tied to this computer, so a copied project cannot carry its own; **approvals made before this version must be given once more** (HDS-084). **Trust** in a notebook covers the version you were shown and its parameters; notebooks with parameters must be trusted once more (HDS-085).
- Security: the text viewer reads files with bounded memory and stops at 100,000 lines (HDS-086); temporary files for project, notebook and trust writes get random names (HDS-087); network shares, device paths and URLs are refused as file and recipe sources (HDS-088); images over 64 MiB or 50 million pixels are not decoded (HDS-090).
- Spreadsheet sources in Data Preparation were cut to their first 10,000 rows without a word; every row is now read (HDS-089).
- Security: releases are built and signed only from `main`, the signing key is never present while code is compiled, and the AppImage tools are pinned by checksum (HDS-092). The updater cuts off a download larger than announced, installs an AppImage only from the copy it hashed, and refuses an offer that is not newer than the running version (HDS-093).
- Security: workbooks that declare more than 1 GiB of unpacked data are refused before they are read (HDS-094), and the GitHub Actions in CI and release are pinned to commit SHAs (HDS-095).
- A custom SQL step that starts with a comment holding a multi-byte character and then `WITH` no longer crashes (HDS-066).
- Closing the window while something was animating could crash the app on its way out on Linux (HDS-062). No data was affected; the crash came after schedules had stopped.
- Connection exports, pipeline Copy activities and recipes that read a connection table no longer shorten text longer than 4,096 characters or binary values longer than 32 bytes (HDS-058). The grid still shortens what it shows.
- A DuckDB column of NULL type (`SELECT NULL`) reads as NULL, not empty text (HDS-059).
- Descriptions typed with Windows line endings are accepted in the catalogue (HDS-050).

- A second window of the app no longer marks the first window's runs in progress as interrupted when it starts; runs record the process that carries them out (HDS-048).

- Text buttons, menu-bar and menu items, badge counts and input hints used the platform's default font instead of Inter.
- DuckDB models with `ON DELETE CASCADE` or `SET NULL` relationships produced DDL that DuckDB rejects; validation now explains the limit (HDS-040).
- Home could keep showing "Credential store: Checking…", and stale project statistics, until something else redrew the page.

## [0.1.0-alpha.4] - 2026-12-18

The rest of Phase 3: SQL Studio, the Data Modeler and Data Preparation, plus the scheduler core library (not yet used by the app). Before release, the whole suite was run locally on Linux (TEST_REPORT.md); Windows and macOS are checked by the release's CI run.

### Testing this release

- **SQL Studio** (Ctrl+4): open a project, run `CREATE TABLE t AS SELECT 1 AS x; SELECT * FROM t` with Ctrl+Shift+Enter. Each statement gets its own result tab. Ctrl+E on a `SELECT` shows its plan without running it.
- **Data Modeler:** import a schema from a connected database, add a table and a relationship, then **Generate DDL**. Undo once reverts a renamed column.
- **Data Preparation** (Ctrl+5): create a recipe from a CSV file. Add a filter and **Group and aggregate**; the preview updates at each step and **Count rows** counts the whole result. Type an unknown column into a calculated column: that step turns red and **Run** is disabled. **Run → Run to CSV file…** on an existing file asks before replacing it.

### Added

- **Data Modeler** (Data Modeler in the navigation; it needs an open project). Models are stored in the project as `models/<id>.hdm.json`.
  - Design tables with columns, primary keys, NOT NULL, UNIQUE, defaults and calculated columns. Tables can be marked as fact, dimension or bridge.
  - Relationships are one-to-one, one-to-many or many-to-many, with ON DELETE rules. Adding one creates the foreign key column. A many-to-many relationship resolves into a bridge table with one click.
  - Canvas: pan, zoom, fit to screen, minimap, find. Tables are dragged with grid snapping, several at a time with Shift-click. Lines use crow's-foot notation.
  - Undo and redo (Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y). Changes are saved automatically, and always before the project is closed or switched.
  - The engine checks the model as you edit. Issues are listed with the table or relationship they concern.
  - DDL preview for SQLite, PostgreSQL, MySQL/MariaDB and DuckDB, with Copy. "Apply to connection…" runs it only on an open, writable connection after a confirmation naming the target.
  - Import a schema from a connected database (tables, keys, foreign keys and SQLite/PostgreSQL ON DELETE rules), with automatic layout.
  - Relationship suggestions from column names and types. Each is added only when you tick it.
  - Named versions with restore. Import and export of model files; an export never replaces an existing file. Deleting a model moves it to the project's history folder.
- **SQL Studio** (SQL Studio in the navigation, Ctrl+4; new query Ctrl+Shift+T):
  - Query tabs run against Local DuckDB (files on this computer) or any open connection. Read-only connections stay read-only.
  - Run the statement at the cursor or the selection (Ctrl+Enter), or the whole script (Ctrl+Shift+Enter). Statements run one by one, each with its own result tab: rows, rows affected, or the error. The first error stops the run. Esc cancels.
  - EXPLAIN (Ctrl+E) shows the plan of the current statement without running it (PostgreSQL, MySQL/MariaDB, SQLite, DuckDB).
  - Completion of tables, views, schemas, columns (including after `alias.`) and keywords, from the target's catalog. Names that need quoting are inserted quoted.
  - Formatter (Ctrl+Shift+F) that changes only layout and keyword case.
  - Project query history with target, duration, rows and status; open an entry in a new tab; clear it after confirmation.
  - Saved queries remember their target. Ctrl+S saves changes; rename and delete them from the library. Tabs with unsaved text ask before closing.
  - Full-result export for Local DuckDB queries.
- **Data Preparation** (Data Preparation in the navigation, Ctrl+5; it needs an open project). Recipes are stored in the project as `recipes/<id>.hdr.json` and never change the files they read.
  - A recipe starts from a CSV, TSV, Parquet, JSON or JSON Lines file and applies steps in order. Steps: keep, remove and rename columns; change type; calculated and conditional columns; filter (all or any of several conditions); sort; remove duplicates; remove rows with missing values; fill missing values (a value, mean, median or mode); text transforms (trim, case, spaces, replace, regex, substring, split, pad, length); date and time parts and formats; replace values; group and aggregate; pivot; unpivot; window functions and ranking; join another file (inner, left, right, full, cross, semi, anti); append rows from other files; custom SQL over the previous step. Python and Spark steps are listed as planned.
  - Each step is edited in a form with column pickers that know the columns at that point. The engine checks every step as you edit; a failing step is marked, the steps after it are marked as not checked, and Run is disabled until it is fixed.
  - Preview of any step (first 100, 1,000 or 10,000 rows, or its columns and types), using the same query as the full run with a row limit. Count rows counts the whole result. Stop cancels a preview, count or run.
  - Undo and redo (Ctrl+Z, Ctrl+Y), disable, duplicate, move and delete steps. Changes are saved automatically, and always before the project is closed or switched.
  - Show the query of any step, copy it, or open it in SQL Studio.
  - Run the recipe to a CSV, Parquet or JSON Lines file; an existing file is replaced only after confirmation.
  - Import and export recipe files; an export never replaces a file. Deleting a recipe moves it to the project's history folder.
- Queries run on connections are recorded in the project's query history.
- The SQLite connector reports foreign key ON UPDATE and ON DELETE rules in table details.
- Scheduler core library (`hds-scheduler`) for the planned background runtime: cron schedules in any IANA time zone with explicit daylight-saving rules, intervals, tumbling windows, missed-run policies (skip, run latest, catch up), and a crash-safe run ledger that never queues the same run twice. Not yet used by the app.

### Changed

- Error messages no longer end with a Rust stack backtrace.
- Data Modeler: **Add table** in the toolbar puts the new table in free space near the centre of the view instead of on top of another table.
- CI and release jobs on GitHub Actions run one at a time instead of in parallel. CI now runs only as part of a release (or when started by hand): pushes to `dev` and pull requests no longer start it, and the release run checks the merged commit.

### Fixed

- Data Modeler: a change typed in the inspector and confirmed with Enter took two Undo steps to revert.
- Data Modeler: relationship lines could run behind other tables. They are now routed around them.
- Data Modeler: the model list showed the raw saved timestamp (with nanoseconds and time zone). It now shows local date and time, as the recipe list does.
- Data Modeler: the column editor's move and remove buttons no longer wrap onto a line of their own for key columns, and the issue count reads "1 error" rather than "1 errors".

## [0.1.0-alpha.3] - 2026-12-18

The rest of the Phase 1 stabilisation fixes, and the first pass of Phase 2 (the workbench shell and design system). It also contains everything listed under 0.1.0-alpha.2, which was never published. Before release, the whole test suite was run (see TEST_REPORT.md); the problems that run found are fixed below.

### Testing this release

- **SQL console isolation:** open two SQL consoles. In the first, run `CREATE TABLE t AS SELECT 1 AS x; SELECT * FROM t`. In the second, `SELECT * FROM t` fails because the table doesn't exist there. Start a slow query in the second (for example `SELECT count(*) FROM range(10000000000)`) and press Cancel in the first: the second keeps running until you cancel it there.
- **Running panel:** while a query runs, the results area shows "Running query", an elapsed-time counter and a Cancel button.
- **Export cancel:** export a large file to Parquet. While it runs, the export button shows a spinner and a stop button. Press it: you're told nothing was written, and no file appears.
- **Open dialog:** File → Open Data File… now lists `.xlsb`, `.sqlite`, `.db`, `.duckdb`, `.md` and image files.
- **Sidebar:** the left navigation shows labelled groups. Collapse it with the button at the bottom or Ctrl+B. Quit and reopen: it stays collapsed, and the app opens on the workspace you last used.
- **Messages:** trigger a notice (for example Project → Back Up Project). The status bar shows "1 unread" and the sidebar bell shows a badge. Press Ctrl+J: the Messages panel lists the notice with its time. Resize the panel, quit and reopen: it comes back open at the same height.
- **Database filter:** open a SQLite file, type in the table filter, switch to another tab and back. The filter text is still shown.
- **New connection:** create a connection. It is selected and its details show immediately.
- **Update install (Windows/macOS/Linux):** when installing an update from the dialog, the app closes its tabs, connections and project before exiting.

### Added

- Workbench shell: grouped, collapsible navigation with labels (Ctrl+B). Only working workspaces are listed; the planned SQL Studio and Data Modeler items are hidden until they exist.
- Messages panel (Ctrl+J, or the status bar indicator): this session's notices with timestamps, an unread badge that turns red for errors, and Clear. Notices are not saved to disk.
- The window layout is remembered between launches: sidebar collapsed or expanded, Messages panel open state and height, Data Explorer file panel width, and the last workspace.
- Long-running SQL queries and column profiles show a status panel with the stage, elapsed time and Cancel.
- Design system: type scale, radii, motion durations that are skipped when the OS asks for reduced motion, elevation tokens, and loading widgets (skeleton, busy button, labelled progress, long-operation panel).

### Changed

- "Connection Manager" is labelled "Connections" in the navigation.
- On Android, update checks are turned off and point to the releases page; no APK is offered (HDS-022).

### Fixed

- Sidebar items no longer overflow by a pixel while the sidebar animates or is collapsed (HDS-031).
- Release pipeline: bridge bindings are generated rather than hand-edited, Dart sources pass the formatter, and a release now requires the full CI workflow (Dart and Flutter checks included) to pass (HDS-030).
- Branch model: changes land on `dev`, and `dev` is merged into `main` by pull request; every merge to `main` with a new version publishes a release. Dependabot targets `dev`.
- Each SQL console now has its own DuckDB session. Cancelling or closing one console no longer stops a query in another, and tables created in one console are not visible in others (HDS-005).
- Exports can be cancelled; a cancelled export leaves no file behind (HDS-020).
- The "N of M rows match" count can no longer show the count for an earlier filter or search (HDS-015).
- The database table filter keeps its text when you switch tabs (HDS-017).
- A newly created connection is selected and shown immediately (HDS-018).
- The Open Data File dialog lists every format the app can open, and a test keeps it in step with the engine (HDS-019).
- Connection passwords are zeroed in memory when dropped (HDS-021).
- Installing an update closes tabs, database sessions and the project before the app exits (HDS-023).
- Double-clicking Connect no longer opens two sessions, and connection health checks no longer overlap (HDS-024).
- Theme colour transitions interpolate smoothly instead of snapping half-way (HDS-026).
- The navigation, status bar and mobile bottom bar now refresh when the workspace, project, busy state or update availability changes; before, they could show stale state (HDS-029).
- Documentation corrected: README, architecture overview, project file name (`metadata.sqlite`), and the search, filter and spreadsheet type-inference descriptions (HDS-028).

### Known issues

- Not yet verified by CI or on any machine; see TEST_REPORT.md for which fixes have tests.
- Open tabs are not restored on launch. The shared tab strip and the inspector panel planned for Phase 2 are not built yet.
- No golden (screenshot) tests yet.

## [0.1.0-alpha.2] - 2026-12-16

Stabilisation release (Phase 1 of IMPLEMENTATION_PLAN.md). No new features. This build was not run on any machine before publishing; please smoke-test it (see "Testing this release" below).

### Testing this release

- **Save As guard:** Project → Save Project As… and choose a folder inside the open project. It is refused with a message, and nothing is copied.
- **Grid error:** open a CSV, delete or rename the file on disk, then sort a column. An error banner with **Retry** appears instead of grey cells.
- **Tab closing:** start a long query in a SQL console (for example a `CROSS JOIN` of a large file with itself) and close the tab while it runs. Nothing errors.
- **Duplicate open:** open the same file twice in quick succession; one tab opens.
- **Passphrase change:** Connections → credential menu → Change passphrase…. You are asked twice, and a mismatch is refused.
- **Ctrl+W:** with an Explorer tab open, switch to Connections and press Ctrl+W. The Explorer tab stays open.

### Fixed

- Save Project As or backup into a folder inside the project no longer copies the project into itself without end; it is refused with an explanation (HDS-001).
- The status bar no longer opens a DuckDB instance on the UI thread on every rebuild (HDS-002).
- Data grid: a page that fails to load is no longer re-requested in a loop; the error is shown with a Retry button (HDS-003).
- Data Explorer: closing a tab while its query, profile or sheet load is running no longer raises errors or leaks a grid source; quickly opening the same file twice opens one tab; quickly switching sheets cannot show the wrong sheet's rows (HDS-004, HDS-007, HDS-008, HDS-016).
- Changing the credential file passphrase now asks for it twice, so a typo can't lock you out of saved passwords (HDS-006).
- Ctrl+W only closes Data Explorer tabs while the Data Explorer is visible (HDS-010).
- Leaked text controllers in connection dialogs and unsafe state updates after dialogs close (HDS-009, HDS-011–013).
- macOS: the Network menu (offline mode) is present in the menu bar (HDS-025).
- Menu, shortcut and command-palette actions that fail now show an error notice instead of failing silently (HDS-014).

### Known issues

- All SQL consoles share one DuckDB session: cancelling or closing one console also cancels a query running in another (HDS-005). Remaining open defects are listed in ISSUE_REGISTER.md.

## [0.1.0-alpha.1] - 2026-12-15

First preview release: Phases 0–2 and the Phase 3 Connection Manager (see DEVELOPMENT_STATUS.md for what is complete, partial and pending). Linux is verified; Windows and macOS packages are built by CI and not yet verified on hardware.

### Added

- Monorepo with Rust workspace (`crates/*`) and Flutter app and packages (`apps/desktop`, `packages/*`).
- Rust engine: application identity and paths, local rotating logs, central network policy with offline mode.
- SQLite metadata store with backup-first, transactional, validated migrations; newer schemas refused.
- `.hdw` project format: create, open, rename, Save As, backup, integrity check, recent projects, saved queries, query history.
- Data Explorer: CSV, TSV, Parquet, JSON, JSON Lines (DuckDB), Excel/ODS (calamine), text/log paging, images; virtualized paged grid; sort, search, column visibility, profiling, copy; SQL console with cancellation and row limits.
- Data Explorer: read-only browsing of SQLite and DuckDB database files (tables and views).
- Data Explorer: column filters with removable chips and match counts.
- Export of the filtered, sorted, visible rows (CSV, Parquet, JSON Lines; CSV for SQLite tables) and of full SQL console results. Existing files are only replaced after explicit confirmation; exports are written to a temporary file and renamed on success.
- Connection Manager: PostgreSQL, MySQL, MariaDB, SQLite and DuckDB connectors (ADR-0011) with capability-driven navigator (databases, schemas, tables, views, materialized views, functions, procedures, sequences), columns, indexes, constraints, DDL and data preview.
- Connection profiles with nested folders, favorites, tags, colours and descriptions; create, edit, duplicate, delete (with confirmation), test, connect, disconnect, reconnect; several simultaneous sessions with health indicators.
- SSL/TLS (prefer, require, verify-full with OS trust store or CA file, client certificates), read-only connections enforced server- and client-side, connect and query timeouts, query cancellation.
- Passwords saved in the OS credential vault or in an encrypted credential file (Argon2id + XChaCha20-Poly1305; ADR-0012); never in plain text.
- Import and export of connection configurations; passwords only when sealed with an export passphrase.
- GitHub Releases updater: semver channels, platform artifact matching, Ed25519-signed SHA-256 manifest, verified downloads, install planning per platform, skip / remind later, release history. `hds-sign-manifest` tool for CI.
- Settings: theme, offline mode, database-connection block, update preferences.
- CI (format, lint, tests on three OSes, MSRV, desktop builds) and a tag-gated release workflow producing signed checksums.
- Architecture documentation and ADRs 0001–0010.

### Changed

- Minimum supported Rust version is now 1.89 (required by calamine and rusqlite).

### Fixed

- macOS: the app failed to link because the Rust static library needs `libc++`; the bridge podspecs now link it.

- Linux: C++ exceptions thrown by the native engine (any DuckDB error, e.g. a SQL typo) terminated the application, because `libflutter_linux_gtk.so` exports part of LLVM's libunwind ahead of libgcc. The runner now links `libgcc_s` first. Covered by an end-to-end test.

### Security

- Explicit `INSTALL`/`LOAD` of DuckDB extensions from the SQL console is now refused and the DuckDB configuration is locked; previously `INSTALL httpfs` would attempt a download.
