# Security architecture

## Threat model (summary)

| Threat | Mitigation |
| --- | --- |
| Malicious update (compromised CDN, MITM, tampered asset) | HTTPS-only to GitHub hosts; Ed25519-signed `SHA256SUMS`; the download is cut off past the announced size (1 GiB when none); SHA-256 check; only versions newer than the running one; re-verify before install, and for an AppImage the copy moved into place is the one hashed (HDS-093). The OS installers are not code-signed yet (see the release notes). |
| Leaked signing key in the app | Only the public key is embedded. Private key is a CI secret, used by `hds-sign-manifest` in the release job only: the tool is built before the key is in the environment, the job runs only for `main` and in the `release` environment, the AppImage tools are pinned by SHA-256 and every action by commit SHA (HDS-092, HDS-095). |
| Credential disclosure | OS vault storage; `CredentialRef` in projects; `Secret` (credentials crate) and the connectors' `Password` redact `Debug` and zero their buffers on drop (copies made by the UI layer, in Dart strings, are not zeroed); `Redacted<T>` for logging; never written to logs or exports. |
| SQL injection via UI controls (sort/filter/search) | Column names validated against the schema and quoted; values bound as parameters or quoted with `quote_literal`; operators are enums. The SQL console intentionally runs user SQL — against local DuckDB only. |
| Network exfiltration through SQL | DuckDB extension auto-install/auto-load disabled, extension repositories forbidden; `httpfs` not bundled; extension statements (`INSTALL`, `LOAD`, `UPDATE EXTENSIONS`, `CREATE EXTENSION REPOSITORY`, `IMPORT DATABASE`) refused. |
| Hidden statements in SQL from a shared project (a recipe step, a calculated column, a model default) or in SQL sent to a read-only connection | Dialect-aware statement splitting, and the engine itself decides what one statement is (see "SQL statement boundaries"). |
| Data loss on upgrade | Backup-first transactional migrations, newer-schema refusal, data outside the install directory, AppImage `.previous` rollback. |
| Silent data collection | None exists; no network code paths other than updater and (future) DB drivers, each gated by `NetworkPolicy`. |

## Git repositories from other people

A cloned or pulled repository's own configuration is not trusted (review of 2026-12-20, HDS-067 to HDS-070). A token goes only to the host it was saved for, whatever `pushurl` or `insteadOf` say; `git://`, SSH and network-share remotes are refused at the transport, not only in the dialog; a repository opens only when its working folder is the project folder; and the push review shows, and scans, every commit and the address the push goes to. Hooks never run (unchanged). See [source-control.md](source-control.md#network-and-tokens).

## SQL statement boundaries

Several guards look at one statement at a time: the read-only allowlist, the refusal of DuckDB extension statements, "export runs one query", and the recipe compiler, which embeds a step's SQL inside a larger query. A guard is only as good as its idea of where a statement ends, and the engines disagree with each other about that. The 2026-12-20 security review found texts that one reader saw as one statement and the engine ran as several (HDS-063, HDS-064).

- `hds_file_engine::sql_text::tokenize` follows each engine's lexical rules byte for byte (`Dialect::{DuckDb, Postgres, MySql, Sqlite}`; the table at the top of `crates/file_engine/src/sql_text.rs` lists them). DuckDB's are those of its own tokenizer (DuckDB 2.0): `--` ends at CR or LF, block comments nest, `` `…` `` is a name, `E'…'` takes backslash escapes, bytes from 0x80 are part of words except the Unicode spaces DuckDB replaces first. PostgreSQL: `--` ends at CR or LF, nested comments, `E'…'` continued across a newline, `$tag$` with any name byte. MySQL and MariaDB: backslash escapes, `"…"` strings, `#` comments, `--` only before an ASCII space or control character and up to LF, and `/*!…*/` and `/*M!…*/` read as code. SQLite: brackets, non-nested comments, `$name(…)` parameters. Every connector splits with its own dialect. The cases are shared test vectors in `testdata/sql_lexing_vectors.json`; the DuckDB ones marked `oracle` are also checked against DuckDB's parser.
- The engine has the last word:
  - DuckDB: before a statement is prepared, executed or exported, `analytics::check_single_statement` asks DuckDB's own parser (`json_serialize_sql`). Text the splitter takes for a query must be exactly one query to DuckDB. For other text DuckDB gives no count, so every `;` the splitter reads as inside a string, a name or a comment is replaced by `}` and DuckDB parses again: if it fails, DuckDB had ended a statement there and the text is refused. Recipes and warehouse sources must compile to exactly one query (`check_single_query`). DuckDB's prepare runs every statement but the last, so this check comes first.
  - PostgreSQL: every statement, on every connection, and every export, is first prepared by the server; a prepared statement holds exactly one command. This also covers settings the text does not show (`standard_conforming_strings = off`).
  - MySQL and MariaDB: the same, with a server-side prepare of every statement just before it runs (the driver always enables multi-statement queries); a statement the prepared protocol does not support (error 1295) was still parsed as one and passes. On read-only connections, any text holding `OUTFILE` or `DUMPFILE`, in any case and also inside strings and comments, is refused: where those are code depends on the server (`/*!`, `/*M!`, `NO_BACKSLASH_ESCAPES`, `ANSI_QUOTES`).
  - SQLite: `rusqlite` refuses a prepare whose text holds more than one statement.
- DuckDB extension statements are refused from their tokens, whatever comments and spaces separate the words and also behind `EXPLAIN [ANALYZE]`, `PREPARE … AS` and brackets: `INSTALL`, `LOAD`, `FORCE INSTALL`, `UPDATE EXTENSIONS`, `CREATE [OR REPLACE] EXTENSION REPOSITORY`, and `IMPORT DATABASE` with the `import_database` pragma (which run a folder's SQL that no check sees). The session also sets `allow_extension_repositories = 'forbidden'` before it locks the configuration.
- Read-only PostgreSQL connections refuse functions whose effects a read-only transaction does not cover, wherever their name appears: `dblink` (opens another session that can write), backend signals (`pg_terminate_backend`, `pg_cancel_backend`), session advisory locks, large-object and server-file functions, configuration and replication functions, `set_config`, and functions that run SQL given as text (`query_to_xml…`, `ts_stat`); `U&"…"` names are refused because their escapes can spell any name. Such a list cannot know every function an administrator or an extension adds: read-only mode guards against mistakes, and a database role that may only read is the real protection for a database that must not change.
- The audit log's "changed data" note reads the text with every dialect's rules and keeps the kinds of all readings, and counts a statement as reading only when it starts with a keyword known to read and nothing in it changes data (a data-changing `WITH`, `EXPLAIN ANALYZE`, `SELECT … INTO`, `PREPARE … AS`).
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
- **Local files only:** file and recipe sources must be on this computer's disks; Windows network shares (which would receive the user's sign-in hash), device paths and URLs are refused (HDS-088).
- **Bounded reading:** the text viewer reads lines through a bounded reader, pages of at most 10,000 lines and 8 MiB, regular files only, and keeps at most 100,000 lines (HDS-086). Images are checked from their header first: over 64 MiB or 50 million pixels they are not decoded (HDS-090). Workbooks declaring more than 1 GiB unpacked are not read (HDS-094).
- **Links:** release links must be pages of the configured repository, and the app opens only `https://github.com/` pages (HDS-082).
- **Atomic writes** use randomly named temporary files created exclusively (HDS-087).

Still open (HDS-091): spreadsheets are read a sheet at a time into memory; exports do not escape cell text that a spreadsheet program would read as a formula; slow bridge calls share one worker pool.

## Audit log

Consequential actions are recorded in `app.sqlite` (ADR-0034): category, action, target name, outcome and a short note, never SQL text, data, passwords, tokens or connection settings. The table refuses `UPDATE` and `DELETE`, and every entry carries the SHA-256 of the one before, so **Check integrity** finds an entry changed, inserted or removed by a tool that ignores the chain. It cannot stop someone in control of this user account from rewriting the whole chain or cutting off its end.

## Logging

Logs are local, JSON, rotated daily (14 files). Default level `info`, adjustable with `HDS_LOG`. Query text and cell values are not logged; secrets are never logged. Libraries that could log SQL, server notices, hosts or headers (`tokio-postgres`, `mysql`, `rustls`, `ureq`, `hyper`, `git2`, `duckdb`, `rusqlite`, ZeroMQ) write warnings and errors only, whatever `HDS_LOG` says (HDS-078). The data, log and cache folders are the user's alone (0700 on Unix). There is no upload mechanism.
