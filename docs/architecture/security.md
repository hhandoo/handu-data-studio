# Security architecture

## Threat model (summary)

| Threat | Mitigation |
| --- | --- |
| Malicious update (compromised CDN, MITM, tampered asset) | HTTPS-only to GitHub hosts; Ed25519-signed `SHA256SUMS`; the download is cut off past the announced size (1 GiB when none); SHA-256 check; only versions newer than the running one; re-verify before install, and for an AppImage the copy moved into place is the one hashed (HDS-093). The OS installers are not code-signed yet (see the release notes). |
| Leaked signing key in the app | Only the public key is embedded. Private key is a CI secret, used by `hds-sign-manifest` in the release job only: the tool is built before the key is in the environment, the job runs only for `main` and in the `release` environment, the AppImage tools are pinned by SHA-256 and every action by commit SHA (HDS-092, HDS-095). |
| Credential disclosure | OS vault storage; `CredentialRef` in projects; `Secret` (credentials crate) and the connectors' `Password` redact `Debug` and zero their buffers on drop (copies made by the UI layer, in Dart strings, are not zeroed); `Redacted<T>` for logging; never written to logs or exports. |
| SQL injection via UI controls (sort/filter/search) | Column names validated against the schema and quoted; values bound as parameters or quoted with `quote_literal`; operators are enums. The SQL console intentionally runs user SQL — against local DuckDB only. |
| Network exfiltration through SQL | DuckDB extension auto-install/auto-load disabled; `httpfs` not bundled; `INSTALL`/`LOAD` refused. |
| Hidden statements in SQL from a shared project (a recipe step, a calculated column, a model default) or in SQL sent to a read-only connection | Dialect-aware statement splitting, and the engine itself decides what one statement is (see "SQL statement boundaries"). |
| Data loss on upgrade | Backup-first transactional migrations, newer-schema refusal, data outside the install directory, AppImage `.previous` rollback. |
| Silent data collection | None exists; no network code paths other than updater and (future) DB drivers, each gated by `NetworkPolicy`. |

## Git repositories from other people

A cloned or pulled repository's own configuration is not trusted (review of 2026-12-20, HDS-067 to HDS-070). A token goes only to the host it was saved for, whatever `pushurl` or `insteadOf` say; `git://`, SSH and network-share remotes are refused at the transport, not only in the dialog; a repository opens only when its working folder is the project folder; and the push review shows, and scans, every commit and the address the push goes to. Hooks never run (unchanged). See [source-control.md](source-control.md#network-and-tokens).

## SQL statement boundaries

Several guards look at one statement at a time: the read-only allowlist, the refusal of DuckDB extension statements, "export runs one query", and the recipe compiler, which embeds a step's SQL inside a larger query. A guard is only as good as its idea of where a statement ends, and the engines disagree with each other about that. The 2026-12-20 security review found texts that one reader saw as one statement and the engine ran as several (HDS-063, HDS-064).

- `hds_file_engine::sql_text::tokenize` follows each engine's lexical rules (`Dialect::{DuckDb, Postgres, MySql, Sqlite}`): nested block comments on DuckDB and PostgreSQL, `E'…'` strings with backslash escapes (also straight after a number, `1E'…'`), `$tag$` quoting only on DuckDB and PostgreSQL, and on MySQL backslash escapes, `"…"` strings, `#` comments, `--` only before a space and `/*!…*/` executable comments read as code. Every connector splits with its own dialect.
- The engine has the last word:
  - DuckDB: before a statement is prepared or executed, `analytics::check_single_statement` asks DuckDB's own parser (`json_serialize_sql`). Text the splitter takes for a query must be exactly one query to DuckDB. Recipes and warehouse sources must compile to exactly one query (`check_single_query`). DuckDB's prepare runs every statement but the last, so this check comes first.
  - PostgreSQL: on read-only connections, and for every export, each statement is first prepared by the server; a prepared statement holds exactly one command.
  - MySQL and MariaDB: the same, with a server-side prepare; a statement the prepared protocol does not support (error 1295) was still parsed as one and passes. `OUTFILE` and `DUMPFILE` are refused as words, whatever comments separate them from `INTO`.
  - SQLite: `rusqlite` refuses a prepare whose text holds more than one statement.
- Data Modeler defaults and generated expressions must be one expression: no `;`, comments, comma outside brackets, backslash, `#`, `$` or `E'…'`. Names in `--` comments of generated DDL have control characters replaced, and a model name with control characters is an error.

## Credential vault

`hds_credentials::OsVault` uses `keyring` 4 (Apple Keychain, Windows Credential Manager, Secret Service via D-Bus on Linux) with service `com.handu.handuforge` (the application id). Entries saved before the rename, under `com.handu.datastudio`, are still read and copied to the new name; the old entry is removed only once it is superseded (ADR-0057). If no vault is available (e.g. a Linux desktop without Secret Service), `availability()` reports it. The user can then either type the password on each connect (nothing is stored), or use the **encrypted credential file**: Argon2id + XChaCha20-Poly1305 under a master passphrase, as described in ADR-0012. Secrets are **never** stored as plaintext on disk. Connection exports contain passwords only when they are sealed with an export passphrase.

## Database connections and TLS

New server connections use TLS "verify full": the certificate chain and host name are checked (PostgreSQL against the operating system's trust store or a CA file; MySQL and MariaDB against the Mozilla roots built into their driver, to which a CA file is added). "Prefer", "require" and "disable" send the password to a server whose identity is not checked, so the connection dialog says so whenever the host is not this computer. Saved settings apply at once: saving changed settings closes the open session, and **Reconnect** never reopens it with old ones. The saved password is used for a test only with the driver, host, port and TLS settings it was saved for. Every new server connection (the first, one per extra PostgreSQL database, one per cancel) checks the network policy first (HDS-075, HDS-076, HDS-079).

Connection exports with passwords need a passphrase of at least 8 characters, typed twice; they are sealed with Argon2id at 64 MiB and 3 passes, and written owner-only. A sealed file from elsewhere may ask for at most 256 MiB, 8 passes and 4 lanes (HDS-077).

## Content from other people

Projects, recipes, notebooks and files often come from someone else, through Git or a shared folder. What they can make the app do without a person's review is limited (security review part 5):

- **Confirmation before destruction:** resolving a conflict by taking one side, and running data-changing SQL on a writable connection, are confirmed first (HDS-080, HDS-081).
- **Unattended work is pinned:** a schedule stores the SHA-256 of each recipe it runs and refuses a changed one (HDS-083). Custom SQL rule approvals are an HMAC under a key that never leaves this computer (`approval.key` in the data folder, owner-only), so approvals cannot be copied in (HDS-084). Notebook trust covers the code and parameters the user was shown; a file changed on disk since then is refused (HDS-085). A pipeline's Notebook activity runs only a notebook trusted on this computer, and a schedule pins its fingerprint as it pins recipes, so a pulled change never runs unattended (ADR-0035).
- **Local files only:** file and recipe sources must be on this computer's disks; Windows network shares (which would receive the user's sign-in hash), device paths and URLs are refused (HDS-088). One lexical rule, `hds_core::local_path::check`, decides this on every platform before any filesystem call: it refuses `\\server\share`, `//server/share`, `\\?\…` (including `\\?\UNC\…`), `\\.\…`, the NT form `\??\…`, mixed-slash spellings of these, `scheme://` URLs and `file:`. It is applied to project dataset paths (Check integrity reports them as not opened, the Catalogue lists them without looking them up), warehouse load and external-table locations, connection profiles (database file, CA, client certificate and key files: refused on save, import and connect), recipe sources and the Data Explorer.
- **Shared SQL cannot open files:** SQL that comes with someone else's content is handled in two layers. First, before DuckDB binds it, `hds_file_engine::sql_guard` reads the query with DuckDB's parser (`json_serialize_sql`, which touches no file) and refuses it when a table name or a string given to a table function is not a local path, a table function's path is computed when it runs, it calls `query`/`query_table`, a resource-registering function or any user macro (scalar or table), or a view it reads (followed to any depth) fails the same check; only queries are accepted. This check is what stops the Windows sign-in: DuckDB looks a path up (`CreateFileW` to canonicalise it) *before* its allowlist refuses it, so the allowlist alone would still send the user's hash to the server of a `\\host\share` path. Second, the SQL runs in a DuckDB session confined to named files (`hds_file_engine::confined`): `allowed_paths` lists the checked files, `allowed_directories` holds only a private scratch folder (exports and spilling), and then `enable_external_access = false` and `lock_configuration = true`, so a local path the first layer accepts can still only be one of those files. A recipe's SQL steps and calculated columns can open only the recipe's own file sources; the views and macros of a DuckDB file browsed in the Data Explorer can open no file at all (exports still write where the user chose). A view of a DuckDB *connection* is previewed only after the same check, with every string literal treated as a path; SQL the user types on a connection keeps DuckDB's full file access. Text that only looks like a path in a filter value or a calculated column is data and is accepted in recipes. The parser check is lexical: a drive letter the user mapped to a share (`Z:\x.csv`) is a local path to it.
- **Bounded reading:** the text viewer reads lines through a bounded reader, pages of at most 10,000 lines and 8 MiB, regular files only, and keeps at most 100,000 lines (HDS-086). Images are checked from their header first: over 64 MiB or 50 million pixels they are not decoded (HDS-090). Workbooks declaring more than 1 GiB unpacked are not read (HDS-094).
- **Links:** release links must be pages of the configured repository, and the app opens only `https://github.com/` pages (HDS-082).
- **Atomic writes** use randomly named temporary files created exclusively (HDS-087).

Still open (HDS-091): spreadsheets are read a sheet at a time into memory; exports do not escape cell text that a spreadsheet program would read as a formula; slow bridge calls share one worker pool.

## Audit log

Consequential actions are recorded in `app.sqlite` (ADR-0034): category, action, target name, outcome and a short note, never SQL text, data, passwords, tokens or connection settings. The table refuses `UPDATE` and `DELETE`, and every entry carries the SHA-256 of the one before, so **Check integrity** finds an entry changed, inserted or removed by a tool that ignores the chain. It cannot stop someone in control of this user account from rewriting the whole chain or cutting off its end.

## Logging

Logs are local, JSON, rotated daily (14 files). Default level `info`, adjustable with `HDS_LOG`. Query text and cell values are not logged; secrets are never logged. Libraries that could log SQL, server notices, hosts or headers (`tokio-postgres`, `mysql`, `rustls`, `ureq`, `hyper`, `git2`, `duckdb`, `rusqlite`, ZeroMQ) write warnings and errors only, whatever `HDS_LOG` says (HDS-078). The data, log and cache folders are the user's alone (0700 on Unix). There is no upload mechanism.
