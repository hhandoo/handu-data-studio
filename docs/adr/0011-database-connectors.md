# ADR-0011: Database connectors behind a capability-describing abstraction

- **Status:** Accepted
- **Date:** 2026-12-15

## Context

The Connection Manager must reach PostgreSQL, MySQL, MariaDB, SQLite and DuckDB first (P0). SQL Server, Oracle, ClickHouse and cloud warehouses follow later. The engines differ in their hierarchy (catalogs, schemas), their metadata catalogs, how queries are cancelled and how a session is made read-only. The UI must not contain driver-specific code. Runtime driver downloads are forbidden by the network policy (ADR-0008).

## Decision

- A new crate, `hds-connectors`, defines `Connector`: server info, ping, databases, schemas, objects, describe (columns, indexes, constraints, DDL), preview, script execution with a row limit, and a thread-safe `CancelHandle`. Each driver reports `Capabilities`; the UI builds the navigator and enables actions from them.
- All drivers are pure Rust or statically linked and are compiled into the application. Nothing is downloaded at runtime.
  - **PostgreSQL:** `tokio-postgres` on a per-connection current-thread runtime. User SQL goes over the simple-query protocol, so values arrive as text. Cancellation uses the protocol cancel request.
  - **MySQL / MariaDB:** the `mysql` crate (text protocol). Cancellation runs `KILL QUERY` on a second connection.
  - **SQLite:** `rusqlite` (bundled), with `sqlite3_interrupt` for cancellation.
  - **DuckDB:** `duckdb-rs`, with the same hardened settings as the Data Explorer (no extension autoload or installs).
- TLS uses rustls with the aws-lc-rs provider.
  - Verify-full uses the OS trust store through `rustls-platform-verifier`, or a user-supplied CA file.
  - Require encrypts without verifying the certificate.
  - Prefer is offered only where the protocol supports it (PostgreSQL).
  - Client certificates are supported.
- Read-only connections are enforced twice:
  - Server-side: read-only sessions and transactions, or read-only open modes for SQLite and DuckDB.
  - Client-side: an allowlist of reading statements, which also blocks `SET`/`BEGIN` statements that could lift the server-side restriction.
- Query timeouts are a watchdog that cancels through the `CancelHandle`.
- Remote drivers check the network policy (`UserDatabaseConnection`) before opening a socket.

## Consequences

- New drivers are added as modules without changing the UI.
- Text transfer keeps result handling uniform. It costs some efficiency for binary types, which can be revisited with Arrow transfer in SQL Studio (Phase 4).
- SSH tunnelling and proxies are not part of this ADR. They will be added as a transport layer under the same abstraction.
