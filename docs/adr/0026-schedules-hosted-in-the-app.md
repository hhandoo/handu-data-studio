# ADR-0026: Schedules hosted in the app first: triggers pinned to published pipeline versions, a dispatcher with limits, and a history that explains each run

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 6 asks for:
- a background runtime binary with IPC (D3) and OS service adapters (D6);
- triggers of many kinds;
- missed-run policies, maintenance windows and concurrency limits;
- Scheduler Studio with "why did or didn't this run" diagnostics.

What exists:
- the scheduler core `hds-scheduler` (ADR-0015): time-based schedules, missed-run policies, the occurrence ledger and a lease in `runtime.sqlite`;
- the pipeline runtime `hds-runtime` (ADR-0021): immutable published snapshots and run history in the same file;
- debug runs in the app through the bridge's activity host (ADR-0022).

Nothing yet connects a schedule to a run.

A separate runtime process cannot be built and verified here in one step, for three reasons:
- an OS service per platform (Windows service, launchd agent, systemd user unit) needs the installers of Phase 10 and on-hardware tests;
- IPC needs an authenticated local channel and a protocol;
- the activity host depends on app state (open connections, DuckDB sessions, the project). A headless process would need its own way to open connections, including vault access without the app.

## Decision

1. **Host the scheduler in the app first.** `hds_runtime::JobService` holds:
   - a `Scheduler` (the ledger) and the `RunStore`, on the same `runtime.sqlite`;
   - a `JobHost` that supplies the activity host for each run.

   The app starts it after the engine is ready and stops it before exit. Exit covers the window's exit request and `prepareForExit`. Stopping cancels runs in progress (waiting up to five seconds) and releases the lease, so the next launch leads at once. The UI says plainly that schedules run only while the app is open. The same `JobService` is the code the background runtime will host. The binary, IPC and OS adapters remain Phase 6 work.

2. **A trigger runs a pinned version.** Each trigger has a target row (`trigger_targets`, migration 3 of `runtime.sqlite`, backup first). The row holds:
   - the pipeline id;
   - the published snapshot id;
   - the project folder it was saved in;
   - `max_concurrent` (1–16).

   Saving a trigger publishes the pipeline as it is (a new version only if the content changed) and pins that version. Editing the pipeline later does not change what the trigger runs until the trigger is saved again. Runs read recipes from the trigger's project, so a schedule keeps working when another project is open.

3. **Dispatch with limits.** `JobService::step` runs one scheduler tick, then dispatches queued requests oldest first, within:
   - a global limit (2 by default);
   - each trigger's `max_concurrent`.

   Requests that cannot start wait in the queue. A request moves `queued → dispatched` by compare-and-set and becomes one pipeline run. The run records `request_id`, and the request ends `succeeded`, `failed` or `cancelled` with its run. Requests are ended with an event, not run, when:
   - their trigger was removed;
   - their trigger was turned off, unless it is a manual run;
   - their trigger has no target.

   A run that cannot be prepared fails its request with the reason. Only the lease holder dispatches, so a second window of the app lists and edits triggers but runs nothing.

4. **Run now** is recorded like any occurrence. Its key is `manual:<instant>:<n>` and its reason is "run now, by you", so it appears in the history. It works on a turned-off trigger, to try it before turning it on.

5. **Removal keeps history.** Removing a trigger:
   - sets `deleted_at` on it (soft delete);
   - cancels its queued requests in the same transaction;
   - cancels its runs in progress;
   - records a `removed` event.

   Its occurrences, requests and runs stay readable.

6. **Recovery.** On start, requests a previous process left `dispatched` are marked failed with an `abandoned` event. `RunStore::open` already marks their runs `interrupted`.

7. **History.** `Ledger::history` joins occurrences to requests and runs. For every occurrence the Schedules page shows when it was due, the decision, the reason, and the run with its outcome and message. The page also lists scheduler events: removals, cancelled or failed requests, clock changes and missed occurrences that were skipped.

8. **Editor.** The Schedules page offers:
   - every N minutes or hours (interval);
   - daily, weekdays and weekly at a time (cron in an IANA time zone, defaulting to the computer's zone);
   - a cron expression;
   - once;
   - tumbling windows.

   It also sets the missed-run policy, the runs at once and an active period. A preview of the next five runs comes from the engine (`hds_runtime::preview`), so an invalid schedule is refused with the engine's reason before saving.

## Consequences

- Schedules work today while the app is open. Runs missed while it is closed or asleep follow each trigger's missed-run policy at the next launch. This is the same reconciliation the background runtime will use.
- Scheduled SQL and Copy activities on a database connection need that connection open in the app. A run that needs a closed connection fails, and its message names the connection. No connection is opened without the user. A headless runtime will need its own design for connections and credentials.
- No new network path. Scheduled runs use only connections the user opened. The network policy and offline mode apply as before.
- The runtime binary, IPC, OS service adapters, event triggers (file arrival, SQL condition, upstream completion…), maintenance windows and a calendar view are not built. They are recorded as gaps (ISSUE_REGISTER G-03) and are not shown in the UI.
