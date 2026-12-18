# ADR-0015: Scheduler core: wall-clock schedules, explicit DST policy, durable occurrence ledger

- **Status:** Accepted
- **Date:** 2026-12-18

## Context

The background runtime (IMPLEMENTATION_PLAN D2–D5, Phase 6) must run work on schedules that survive restarts, sleep, crashes and clock changes, without running anything twice and without silently dropping runs. The plan fixes the approach: an injectable clock, `croner` for cron and `chrono-tz` for zones, an explicit DST policy, a lease, and an occurrence ledger with `UNIQUE(trigger_id, occurrence_key)`. This ADR records how the first library, `hds-scheduler`, implements it ahead of the runtime process.

## Decision

1. **Library first.** `crates/scheduler` holds no threads, timers or I/O beyond SQLite. A host (later `hds-runtime`) calls `Scheduler::tick()` on a timer and sleeps until `TickReport::next_wake`. Everything is driven by a `Clock` trait, and tests use `ManualClock`.
2. **Schedules:** one-time; cron (five fields or `@nicknames`, no seconds) in an IANA zone; fixed interval from an anchor; tumbling windows (`[start + k·size, start + (k+1)·size)`, firing `delay` after the window closes). "Recurring" calendar schedules are expressed as cron. Each occurrence has a stable key: the UTC instant in RFC 3339, or `window:<start>`.
3. **Cron runs on local wall time** (croner over `NaiveDateTime`), and wall times map to instants through a **DST policy**:
   - **gap** (`skip`, or `run_after`, the default, which runs once at the first instant after the jump);
   - **fold** (`first`, the default, or `both`).

   Instants from different wall times can interleave inside a fold. A min-heap releases an instant only once no later wall time can map before it (offsets are bounded by ±15 h), so occurrences come out in time order.
4. **Missed runs.** An occurrence detected more than `grace_secs` (default 60) after it was due was missed. The policies are:
   - `skip`;
   - `run_latest` (the default): one catch-up run, unless an on-time run in the same evaluation already covers it;
   - `run_all { max }`: up to `max` (≤ 1000) most recent, oldest first, for backfill.

   A new trigger starts from its creation time unless `backfill_from` is set. An optional `active_from`/`active_until` bounds a trigger's lifetime.
5. **Ledger (`runtime.sqlite`)**, opened through the backup-first migration engine (WAL, busy timeout):
   - `triggers` with `last_evaluated_at`;
   - `scheduler_lease`, a single row with holder and expiry;
   - `occurrences` with `UNIQUE(trigger_id, occurrence_key)`, holding the decision (`run`/`skipped`) and a human-readable reason;
   - `execution_requests`, with states `queued → dispatched → succeeded|failed|cancelled` and a compare-and-set transition;
   - `scheduler_events`, for clock changes and summaries of skipped runs.

   Each evaluation is **one IMMEDIATE transaction** that first checks the writer still holds an unexpired lease (fencing). It then inserts occurrences with `INSERT OR IGNORE`, inserts execution requests only for newly inserted run occurrences, and advances `last_evaluated_at`, never backwards.
6. **Clock changes:**
   - When the clock reads earlier than a trigger's `last_evaluated_at`, the trigger waits and the event is recorded; nothing runs twice.
   - A jump forward is treated like downtime, so the missed-run policy applies.
   - Durations that must not jump (timeouts, heartbeats) belong to the host's monotonic clock.
7. **Bounded work:** one evaluation looks at no more than `max_scan` occurrences (default 100 000). A larger backlog continues on the next tick, which is asked for at once. Missed candidates that are still undecided are rescanned rather than decided early, so `run_latest` still runs only the very latest. Only the 100 most recent skipped occurrences per evaluation are stored individually; the rest are counted in an event.

## Consequences

- Each behaviour is covered by deterministic tests: DST gaps and folds in New York and Berlin, downtime under each policy, a crash between plan and commit, a replayed commit, two competing schedulers, clock jumps both ways, a multi-tick backfill, a newer schema.
- Time-zone data is compiled in (`chrono-tz`). Rule changes need an app update, and nothing is downloaded at runtime, as the network policy requires.
- Not covered yet: event triggers (file arrival, upstream completion, SQL condition, startup, login, resume, API/CLI), concurrency limits, maintenance windows, the runtime process and IPC, OS service integration, and the Scheduler Studio UI. These are the rest of Phase 6.
