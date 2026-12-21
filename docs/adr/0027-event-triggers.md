# ADR-0027: Event triggers: app start, upstream pipeline completion and file arrival, detected by the job service and recorded once per event key

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 6 asks for event triggers as well as timed ones. Named in the plan:
- file arrival;
- upstream pipeline completion;
- SQL conditions;
- application start and user login.

ADR-0026 hosts the scheduler in the app (`hds_runtime::JobService`). It dispatches execution requests that the scheduler tick queues, each from an occurrence recorded once per key (`UNIQUE(trigger_id, occurrence_key)`) under a lease.

An event trigger needs the same guarantees as a timed one:
- each event starts at most one run, however often it is seen, and also after a crash or a restart;
- only the process holding the lease records events;
- every event shows in the trigger's history with a reason;
- a turned-off trigger does not start runs.

Two constraints shape the design:
- **No silent background collection.** A folder trigger must look only at the folder the user chose, read no file contents, and upload nothing.
- **Testability.** A clock-driven core with a `ManualClock` keeps the behaviour deterministic. OS file-change notifications (inotify, FSEvents, ReadDirectoryChangesW) behave differently per platform. They miss events while the app is closed, and they cannot be verified here on Windows or macOS.

## Decision

1. **Event schedules are `Schedule` variants** in `hds-scheduler`:
   - `{"type":"app_start"}`;
   - `{"type":"pipeline_finished","pipeline_id","on":"succeeded|failed|completed","include_manual"}`;
   - `{"type":"file_arrival","folder","pattern","stable_secs","recursive"}`.

   They compile to `Compiled::Event`, which has no occurrences on the clock. `Scheduler::tick` skips them. The definition JSON, the missed-run policy field, the active period, enable/disable, targets, limits and history are the same as for timed triggers.

2. **The job service detects events in each step**, after the tick and before dispatch, and only while it holds the lease. It records them with `Ledger::commit_events`. In one transaction, under a lease check, that call writes:
   - one occurrence per event key (`INSERT OR IGNORE`);
   - an execution request for each occurrence decided `run`;
   - an optional summary event;
   - the trigger's `last_evaluated_at`.

   An event already recorded counts as a duplicate and starts nothing.

3. **App start** (`start:<instant>`). The first start of the loop in a process records the start. The next step that holds the lease runs each enabled app-start trigger once. A step without the lease drops it, because the process that leads had its own start. Saving a trigger is not a start.

4. **Upstream completion** (`run:<run id>`). Each step reads `pipeline_runs` of the upstream pipeline that finished after the trigger's watermark with a matching status:
   - `succeeded`;
   - `failed`, which also counts `interrupted`;
   - `completed`, which counts any of these.

   Cancelled runs never count. By default only runs started by a trigger count, meaning those with a `request_id`. `include_manual` adds debug runs. Both filters are in the query. The watermark advances to *now − 60 s*. A run whose end was being written during a step is therefore seen in the next one, and its key keeps it from counting twice. A step reads at most 10,000 runs, and a full page continues from its last run. Runs finish only while the app runs, so a step normally sees a handful.

   Saving a trigger refuses two cases:
   - a trigger whose upstream is its own pipeline;
   - a chain that would loop through other upstream triggers (a depth-first search over all triggers that are not removed).

   The bridge wakes the scheduler when a debug run ends.

5. **File arrival** (`file:<relative path>:<size>:<mtime ms>`). The watched folder is scanned every 5 seconds. This is a reconciliation scan, not OS notifications. The scan:
   - lists regular files whose name (or relative path, for patterns with `/`) matches the glob pattern(s), `;`-separated;
   - optionally descends into subfolders, up to 32 levels;
   - skips hidden entries and symbolic links;
   - looks at no more than 10,000 files, and records an event when there are more;
   - matches case-insensitively on Windows and macOS.

   A file counts as arrived once its size and modification time have stayed the same for `stable_secs` (default 10). The service tracks this in memory, so after a restart a file waits one settle time again. A replaced file with a different size or time is a new key, so it runs again. On the trigger's first look, files already in the folder are recorded as **skipped**, "already in the folder when the trigger started watching". If the folder does not exist yet, the first look records that, and every file that appears later counts. A folder that cannot be read is shown on the trigger as a *problem*, with events when the problem appears and when it clears. Nothing is opened or read. Saving refuses:
   - a relative folder;
   - an invalid pattern.

   At most 100 events per trigger become runs in one step. The rest wait for the next step.

6. **Turning a trigger on, or changing what it watches, starts detection afresh.**
   - An upstream trigger's watermark is set to now, so runs that ended while it was off do not count.
   - A file trigger looks at its folder anew, so files that arrived while it was off are noted, not run.
   - Events detected while a trigger is outside its active period are recorded as skipped, with that reason.

7. **Runs record what started them.** `started_by` is `app start: <trigger>`, `pipeline finished: <trigger>` or `file arrival: <trigger>`. The occurrence's reason names the event, for example "run 12 of the pipeline it waits for succeeded" or "orders.csv arrived (2048 bytes)". Trigger context is not passed to the pipeline as variables: activities do not yet read variables.

8. **Editor.** The Schedules page adds three kinds:
   - "When the app starts";
   - "When a pipeline finishes": a pipeline, an outcome, and "count runs you start too";
   - "When a file arrives": a folder with a Browse button, a pattern, a settle time, and "include subfolders".

   For event kinds the time preview and the missed-run policy are replaced by an explanation of what starts the trigger.

## Consequences

- Events are detected while the app is open. A file that arrives while the app is closed runs after the next launch, once it has settled. Upstream runs happen only in the app, so none are missed.
- Polling a folder every 5 seconds costs one directory listing per file trigger. Very large folders are capped at 10,000 matching files.
- A file still being written with a constant size (preallocated by the copying tool) can count early. Users can raise the settle time, or write under another name and rename. `docs/architecture/scheduler.md` says so.
- No new network path. A folder on a network share is read through the operating system like any file the user opens. Nothing is uploaded.
- SQL-condition and user-login triggers, maintenance windows, a calendar, and passing trigger context to pipelines are not built.
