# ADR-0043: SQL-condition triggers

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 6 lists a SQL-condition trigger: start a pipeline when a query on a database says so, for example when new orders arrive or a load flag is set. Event triggers (ADR-0027) already record each event once per key in the scheduler ledger. They also keep their watch state across restarts and say in the history why they ran. A query trigger touches a user's database on a timer, so it must not write, must not run more often than is reasonable, must not keep the values it reads, and must respect where each process may connect (ADR-0028).

## Decision

1. **Shape:** `{ "type": "sql_condition", "connection_id": "…", "database": "…" (optional), "sql": "…", "every_secs": 300, "on": "becomes_true" | "changes" }`. It is an event trigger: no times to preview, no missed-run policy, and no maintenance windows.
   - Checks run every 60 seconds to once a day.
   - The query is at most 16 KiB.
2. **What runs:**
   - The query must be one statement that reads. This is checked for the connection's own dialect with the SQL reader used by data-quality rules (`check_read_query`). The check runs when the trigger is saved, if the connection is open in the app, and before every run of the query.
   - A trailing `;` is dropped. The query runs as `SELECT * FROM (<query>) hds_condition LIMIT 1`, with the query on its own lines so a trailing comment cannot hide the limit. Only the first column of the first row is read.
3. **When it holds:** a value holds unless it is absent, NULL, empty, `0`, `false`, `f`, `no`, `off` or `null` (case-insensitive).
   - `becomes_true` starts a run when the value holds after a check where it did not.
   - `changes` starts a run whenever the value differs from the last check.
   - The first check after the trigger is saved, turned on or changed only notes the value. A condition that already holds does not run at once.
4. **No values kept:** the watch state is a `sql_state` event in the ledger: `<definition signature> <0|1> <SHA-256 of the value>`. The value itself is never stored or logged; neither is the SQL. Each run's event key is `sql:<check time>`, and the history says "the condition became true" or "the condition's value changed".
5. **Off the scheduler thread:** each query runs on its own `hds-sql-condition` thread. The scheduler handles the result at its next step and never waits on a database. A check still running is not started again.
6. **Which connections:**
   - In the app, conditions are checked on connections it has open.
   - In the background runtime, conditions are checked only on connections allowed for runs without the app, with passwords from the OS vault (ADR-0028).
   - When a check fails (the connection is not open, the query is refused, or the database errors), the reason is shown on the trigger. It is checked again at its next time.
7. **Network:** a check is an explicitly configured database operation. Remote connections go through `NetworkPolicy::check(UserDatabaseConnection)` as every connection does, so offline mode stops them.

## Consequences

- A query that is expensive on the server runs as often as the user set. The minimum of 60 seconds and the one-row limit bound that, but a costly query is still the user's choice.
- A change that flips and flips back between two checks is not seen. Users who need every change should use a watermark load (ADR-0041) instead.
- Statements that only some dialects call reads, such as `SHOW`, cannot be wrapped and are refused by the database. Conditions are written as `SELECT` or `WITH`.
