# Connection Manager

## Layers

| Layer | Location | Responsibility |
| --- | --- | --- |
| Drivers | `crates/connectors` (`postgres_conn`, `mysql_conn`, `sqlite_conn`, `duckdb_conn`) | Protocol, metadata catalogs, cancellation, TLS, read-only enforcement |
| Abstraction | `hds_connectors::{Connector, Capabilities, connect, execute_with_timeout}` | Uniform API; network policy check; query timeout watchdog |
| Profiles | `hds_metadata::connections` (app.sqlite migration v2), `hds_connectors::profiles` | Folders, profiles, typed settings, import/export, duplicate |
| Secrets | `hds_credentials` (`OsVault`, `EncryptedFileVault`, `sealed`) | Password storage (see ADR-0012) |
| Bridge | `crates/bridge/src/api/connections.rs` | Sessions (one per profile), health, navigator, DTOs |
| UI | `apps/desktop/lib/src/connections/` | `ConnectionsController` (state), page and dialogs (rendering only) |

Connection profiles are stored at application level (`app.sqlite`), not inside a project. That way they are available in every project and are never exported with one.

## Capabilities by driver

| | PostgreSQL | MySQL | MariaDB | SQLite | DuckDB |
| --- | --- | --- | --- | --- | --- |
| Databases → schemas | ✓ / ✓ | ✓ / – | ✓ / – | attached / – | attached / ✓ |
| Views, materialized views | ✓, ✓ | ✓, – | ✓, – | ✓, – | ✓, – |
| Functions / procedures | ✓ / ✓ | ✓ / ✓ | ✓ / ✓ | – | – |
| Sequences | ✓ | – | ✓ | – | ✓ |
| Native table DDL | – | ✓ (`SHOW CREATE`) | ✓ | ✓ | ✓ |
| TLS (prefer / require / verify) | ✓ / ✓ / ✓ | – / ✓ / ✓ | – / ✓ / ✓ | n/a | n/a |
| Cancel | protocol cancel | `KILL QUERY` | `KILL QUERY` | interrupt | interrupt |

The navigator skips the database level when an engine reports a single database and does not support multiple databases. It shows object groups only when they contain objects.

## Sessions and health

- `connect` resolves the password in this order: the one typed by the user, then the saved one from its vault, then none. An authentication failure without any password returns `PasswordRequired`, so the UI can ask for one. A locked credential file returns `VaultLocked`.
- `check_connection` pings the server. A session that is running a query is reported as busy and is not interrupted. The UI checks open sessions every 30 s and shows a red indicator when a session is unhealthy.
- `reconnect` reopens a session with the same settings and the in-memory password, for example after a server restart or a network drop.

## Files on this computer only

A SQLite or DuckDB profile's database file, and a server profile's TLS CA, client certificate and client key files, must be on this computer's own disks (HDS-088). `ConnectionConfig::validate` refuses a network share (`\\server\share\x`, `//server/share/x`), a device or NT path (`\\?\…`, `\\.\…`, `\??\…`) or a URL with the message "… is a network or device path; only files on this computer's own disks can be opened". It runs on save, on import and on connect, so a profile saved by an older version that names such a path is still listed but does not connect until the path is changed. To use a file kept on a share, copy it to a local folder, or use a drive letter mapped to the share (`Z:\data\x.duckdb`): the check is lexical, and a mapped drive the user set up is accepted. The Connection Manager previews a DuckDB view only after its stored SQL was checked (`hds_file_engine::sql_guard`, every string literal and every part of a table name treated as a path); a view that calls one of the file's macros is not previewed either.

## What is not implemented yet

- SSH tunnelling (password or key), HTTP/SOCKS proxies.
- Data editing, inserts and deletes, and transactions in the grid. Import into tables.
- DDL generation for PostgreSQL (the catalog has no `SHOW CREATE TABLE`). Structure is shown from the catalog.
- P1/P2 drivers (SQL Server, Oracle, ClickHouse, Snowflake, Databricks, BigQuery, Redshift, Trino, Hive).
- System schemas are hidden (`pg_*`, `information_schema`; MySQL `mysql`, `sys`, `performance_schema`).
