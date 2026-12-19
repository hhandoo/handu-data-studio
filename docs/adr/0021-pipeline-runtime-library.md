# ADR-0021: Pipeline runtime library: DAG executor, snapshots and run history in runtime.sqlite

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

Phase 5 of IMPLEMENTATION_PLAN.md starts with `crates/runtime` as a library (D2–D4). The app runs it in process for debug runs. The background runtime (Phase 6) will host the same code. The plan asks for:

- activities with dependency conditions (success, failure, completion, skipped);
- parallel branches;
- retries with backoff, timeouts and cancellation;
- checkpoints;
- immutable published snapshots.

Constraints:

- runs must be recorded durably, so a crash does not lose or duplicate history;
- the runtime must hold no connection, credential or session itself (those live in the bridge and the connectors);
- no SQL text or result rows may go into logs or history;
- behaviour must be testable without real time passing.

## Decision

1. **Pipeline documents are JSON** (`format: 1`, `hds_runtime::Pipeline`). A pipeline holds activities, run variables and a parallelism limit. Each activity has:
   - an id and a `type` with typed parameters;
   - `depends_on` entries, each naming an activity and a condition (`succeeded`, the default; `failed`; `completed`; `skipped`);
   - a retry policy (count, interval, backoff multiplier, maximum interval);
   - an optional timeout;
   - an `enabled` flag.

   Newer formats are refused.
2. **Activity kinds.** The executor carries out `wait`, `set_variable` and `fail` itself. `sql`, `copy` and `run_recipe` go to an `ActivityHost` the caller provides; the app's host will use the connectors and analytics sessions. Notebook, Python, data-quality and the remaining control-flow activities (If, ForEach, Until, Execute pipeline) come later, with their phases.
3. **Validation before anything runs** (`validate`) reports every problem:
   - empty or duplicate ids;
   - unknown or repeated dependencies, and self-dependencies;
   - dependency loops, with the path;
   - bounds: at most 100 retries, backoff of at least 1, timeouts and waits of at most 7 days;
   - parameters (empty SQL, a missing destination, unknown formats, undeclared variables).
4. **Execution semantics** (`execute`):
   - an activity starts once every dependency has ended in a way its condition accepts, and is skipped as soon as one cannot;
   - a disabled activity counts as succeeded;
   - up to `max_parallel` activities run at once, in pipeline order among those ready;
   - each attempt runs on its own thread with a `CancelToken`, which is cancelled when the run is cancelled or the attempt times out. After a grace period (5 s) the executor gives up waiting and moves on; hosts must check the token;
   - failed and timed-out attempts are retried after `interval × backoff^(n−1)`, capped;
   - a run fails when an activity failed and no activity depends on it with `failed` or `completed` (try/catch). It is cancelled when cancelled before finishing;
   - waits go through a `Sleeper`, so tests run retries and waits without real time.
5. **`runtime.sqlite`, migration 2.** The tables `pipeline_snapshots`, `pipeline_runs` and `activity_runs` join the scheduler's tables in one migration set, applied through the backup-first migration engine.
   - **Publishing** stores the canonical JSON of a valid pipeline, with a version number and a SHA-256 (`UNIQUE(pipeline_id, content_hash)`, so unchanged content is not republished).
   - A run always executes a snapshot, never the document being edited.
6. **History as checkpoints.** `RunStore::run_snapshot` writes each attempt as it starts and ends. An activity that did not run is written as attempt 0 with its reason.
   - **Resuming** a failed, cancelled or interrupted run reuses the outputs of its succeeded activities and runs the rest.
   - Opening the store marks runs and attempts a crash left `running` as `interrupted`.
   - If history cannot be written, the run continues and its message says so.

## Consequences

- One executor serves debug runs in the app and scheduled runs in the runtime process. The scheduler's execution requests and pipeline runs live in the same file, so the runtime can link and update them in one transaction (`pipeline_runs.request_id`).
- Giving up on an activity that ignores its token leaves its thread running until it returns. Hosts for SQL and file work already have cancellation (`cancel_connection_work`, `cancel_sql`), so they stop promptly.
- Activity outputs are small JSON values (rows written, statements run). Activities never hand result sets to the runtime.
- Expressions in parameters (`@variables('x')` style) are not built. Variables are passed to hosts as values. An expression language, if added, needs its own ADR.
