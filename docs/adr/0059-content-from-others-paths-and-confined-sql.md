# ADR-0059: Paths and SQL from shared content: one local-path rule, guarded project files, confined DuckDB sessions

- **Status:** Accepted
- **Date:** 2026-12-23
- **Related:** [ADR-0008](0008-local-first-network-policy.md) (network policy), the security scan of 2026-12-22 (`docs/security/scan-2026-12-22.md`), HDS-088, HDS-119 to HDS-122; known limits in HDS-123 onwards (ISSUE_REGISTER.md).

## Context

A project folder, a pipeline, a recipe, a connection export or a DuckDB file can come from someone else: a Git clone or pull, a copied or synced folder, a file someone sent. The 2026-12-22 security scan found three kinds of problem, each in many places:

1. **Network paths.** On Windows, opening a path such as `\\server\share\x.csv`, or even asking whether it exists, makes Windows connect to that server and send the user's sign-in hash (HDS-088). Paths from shared content reached filesystem calls and DuckDB before any check.
2. **Links and special files in a project.** A checkout recreates committed symbolic links, and a copied folder on Windows can hold junctions. Following one let a project make the app write, move or read files outside the project. Opening a FIFO or a device (`/dev/zero`) blocked, or read without end.
3. **SQL that opens files.** SQL from someone else can call DuckDB's file readers with any path. That includes a view stored in a DuckDB file, a SQL step or calculated column in a shared recipe, and a pipeline's SQL. Checking the SQL text alone cannot catch every way to spell a path.

Each store and engine had its own partial checks.

## Decision

1. **One lexical rule for paths from shared content**, `hds_core::local_path::check`.
   - It refuses UNC, `//server`, `\\?\`, `\\.\` and `\??\` forms, mixed-slash forms of them, URLs and `file:` paths. It does this on every platform, so a project made on Linux is refused the same way it would be on Windows.
   - The rule never touches the filesystem, and every caller runs it **before any filesystem call**.
   - Users: the file engine (`check_local_path`), connection profiles (the SQLite or DuckDB database file and the CA, client certificate and key files), prep, project, warehouse, catalogue harvest and pipeline activities.
2. **Guarded file access inside a project**, `hds_core::fs_guard`. Every store that reads or writes project files uses it: project, manifest, modeler, prep, notebooks, runtime files, annotations and the file readers.
   - No existing component below the trusted base folder may be a symbolic link or junction (`check_within`).
   - Folders are created one level at a time, refusing links (`create_dir_all_within`), and moves stay under the base (`rename_within`).
   - Files are opened without blocking on a pipe, and the opened handle must be a regular file (`open_regular`, `open_regular_nofollow`). For the stores that read through these functions, a stat-then-open race cannot swap in a device.
   - Reads are bounded (`read_regular_bounded`).
   - A linked notebook is refused, not followed. Separately, hds-git refuses a repository with a symbolic link (or special file) anywhere in `.git`, hooks included (`check_tree` in `crates/git/src/shared.rs`).
3. **Confined DuckDB sessions for SQL from someone else**, `hds_file_engine::confined`. Recipes (Data Preparation) and browsing a DuckDB file run in such a session.
   - The session lists only the files the caller checked in `allowed_paths`, plus a private, empty scratch folder in `allowed_directories`.
   - It attaches any database to browse first, then sets `enable_external_access = false` and `lock_configuration = true`. DuckDB then refuses every other path, whatever the SQL says.
   - Exports are written to the scratch folder, then copied into the destination's exclusively created temporary file through its handle. They keep the same never-replace-unasked rule and the same export options (CSV formula marking) as every other export.
4. **A parser check before DuckDB binds the SQL**, `hds_file_engine::sql_guard`.
   - DuckDB looks a path up before it compares it with the allowlist, so the allowlist alone does not stop the Windows sign-in.
   - SQL from someone else is first read with DuckDB's own parser (`json_serialize_sql`, which parses but does not bind). It is refused when a table name, a name part or a file-reader argument is not a local path, or when the path would only be known at run time.
   - Confined sessions check every statement they run.
   - A pipeline's local SQL and Copy activities run with the session's full file access, because they may write tables the project uses. They go through `check_unconfined`. That check refuses prepared statements (`PREPARE`/`EXECUTE` as bare words outside a query), checks `EXPLAIN [ANALYZE]` as the statement it explains, and refuses the settings that change where DuckDB looks for files and `IMPORT DATABASE`. It allows only a fixed list of table functions and pragmas, no macro calls, and plain-text file names in `ATTACH` and `COPY`.

## Consequences

- Shared content can no longer name a network share, follow a link out of the project, or make the app read a project file that is a pipe or a device. The exceptions are the known limits below.
- Some things that used to work are refused:
  - pipeline destinations on UNC shares;
  - repositories with a symbolic link anywhere in `.git`, including `.git/hooks` (use `core.hooksPath` instead);
  - linked notebooks;
  - pipeline statements other than queries that contain bare `PREPARE`/`EXECUTE` words, or a parenthesised `PIVOT`, and the pipeline SQL forms listed in Decision 4.

  The messages say why.
- Known limits, recorded in ISSUE_REGISTER:
  - **Checks before writes.** The checks run before the write, so a change made in between is not seen. Examples: a link written into `.git` by a sync client, or a link created between a pipeline destination check and the write (HDS-128). The warehouse checks a load's file type with a stat and does not hold the file open, so a file swapped for a pipe in between is not seen either (HDS-128).
  - **SQL that opens a device.** A warehouse load whose source is a query, other analytics SQL, or an external table whose path later becomes a FIFO can still make DuckDB open a device and block a worker (HDS-129).
  - **Unconfined pipeline SQL.** Where DuckDB's parser cannot help, the pre-bind check is lexical. Its network-path purpose matters on Windows, which this release does not ship or test (ADR-0056) (HDS-123).
  - **Merge conflict names.** libgit2 makes the conflict-side name `path~branch` during a merge; a link planted at exactly that name is not checked (HDS-127).
  - **Database connections.** These rules cover the paths a connection profile names: the SQLite or DuckDB database file and the CA, client certificate and key files are checked before any connection attempt. They do not cover the SQL sent over a database connection. That runs on the server, or in the database file's own engine, under the connection's read-only and approval rules.
- New code that reads a path or SQL from shared content must use these modules rather than its own checks.
