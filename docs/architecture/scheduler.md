# Scheduler core (`hds-scheduler`)

A library that decides **when** work is due and records each decision durably. It does not run work itself: `hds_runtime::JobService` hosts it and dispatches the execution requests it queues (see [Schedules in the app](#schedules-in-the-app)). Decision records: [ADR-0015](../adr/0015-scheduler-core.md) (core) [ADR-0026](../adr/0026-schedules-hosted-in-the-app.md) (hosting, targets, dispatch) and [ADR-0027](../adr/0027-event-triggers.md) (event triggers).

## Trigger definition (JSON, stored in `runtime.sqlite`)

```json
{
  "schedule": { "type": "cron", "expression": "30 2 * * *", "timezone": "Europe/Berlin",
                "dst": { "gap": "run_after", "fold": "first" } },
  "missed": { "policy": "run_latest" },
  "grace_secs": 60,
  "active_from": null,
  "active_until": null,
  "backfill_from": null
}
```

Other schedules:
- `{"type":"one_time","at":"…"}`;
- `{"type":"interval","every_secs":900,"anchor":"…"}`;
- `{"type":"tumbling_window","size_secs":3600,"start":"…","delay_secs":300}`.

Event schedules (no occurrences on the clock; see [Event triggers](#event-triggers)):
- `{"type":"app_start"}`;
- `{"type":"pipeline_finished","pipeline_id":"…","on":"succeeded","include_manual":false}` (`on`: `succeeded`, `failed` (also interrupted) or `completed`);
- `{"type":"file_arrival","folder":"/abs/path","pattern":"*.csv; in/*.json","stable_secs":10,"recursive":false}`;
- `{"type":"quality_result","asset":"warehouse:w/main/orders","on":"failed"}` (`asset` empty for any table; `on`: `failed` or `warning`, which also counts failures).

Missed-run policies: `{"policy":"skip"}`, `{"policy":"run_latest"}`, `{"policy":"run_all","max":24}`.

## A tick

1. Take or renew the lease (`holder`, TTL 90 s). If another holder's lease is valid, do nothing.
2. For each enabled trigger, compute occurrences in `(last_evaluated_at, now]`. A new trigger starts from its creation time, or from `backfill_from` if set.
3. Split them into on time (≤ `grace_secs` late) and missed, and apply the missed-run policy.
4. Commit in one transaction: check the lease, record occurrences (run or skipped, with a reason), queue execution requests for new runs, and advance `last_evaluated_at`.
5. Report what was queued, skipped or duplicated, any invalid definitions, clock regressions, triggers with a backlog, and the next wake-up time.

## Diagnostics ("why did or didn't this run?")

- `occurrences(trigger_id)`: every decided occurrence, with `decision` and `reason`. The reasons are `due`, `missed; run by the missed-run policy` and `missed; skipped by the missed-run policy`.
- `events(trigger_id)`: for example `missed_skipped` ("8 missed occurrence(s) between … and … skipped") and `clock_went_back`.
- `requests(state)` and `transition_request(id, from, to)`: the work queue, with compare-and-set state changes.

## DST examples (Europe/Berlin)

| Schedule | 2026-03-29 (02:00 → 03:00) | 2026-10-25 (03:00 → 02:00) |
| --- | --- | --- |
| `30 2 * * *`, gap `run_after` | runs at 03:00 local (01:00 UTC) | fold `first`: 02:30 CEST (00:30 UTC) |
| `30 2 * * *`, gap `skip` | does not run | fold `both`: 00:30 and 01:30 UTC |
| `*/30 * * * *` | 02:00, 02:30 and 03:00 local collapse into one run at 03:00 | every half hour of both 02:xx passes with fold `both` |

## Schedules in the app

Decision record: [ADR-0026](../adr/0026-schedules-hosted-in-the-app.md). The app hosts the scheduler while it is open, unless the [background runtime](#the-background-runtime) runs: then the app defers to it.

```
Flutter SchedulerController ──FRB──▶ bridge api/scheduler.rs ──▶ hds_runtime::JobService
                                                                   ├─ Scheduler (Ledger: runtime.sqlite)
                                                                   ├─ RunStore (same file)
                                                                   └─ JobHost → RunHost (open sessions, DuckDB, recipes)
```

### Lifecycle

- **Start:** the app calls `scheduler_start` once the engine is ready. It marks runs of stopped processes `interrupted` and the requests they leave `dispatched` as failed (`abandoned` events), then starts the loop thread. Runs of a live process (the background runtime) are left alone; see [Run hosts](#run-hosts).
- **Loop:** each pass calls `step` (one tick, then dispatch). It then sleeps until the next due occurrence, for at most 30 s. "Run now", a save and a finished run wake it at once. The 90 s lease is renewed on every tick.
- **Stop:** `scheduler_stop` runs on the window's exit request, from `prepareForExit`, and from the page's stop button. It cancels runs in progress, waits up to 5 s, and releases the lease. A run still going after that is marked `interrupted` by the next recovery, in whichever process leads.

### Targets

`trigger_targets(trigger_id, kind='pipeline', pipeline_id, snapshot_id, project_path, max_concurrent)` is migration 3 of `runtime.sqlite` (backup first). Saving a trigger publishes the pipeline file as it is and pins that snapshot. Recipes are read from `project_path`.

**Pinned to a Git commit** ([ADR-0049](../adr/0049-schedules-pinned-to-git-commits.md)). With a commit, branch or tag in the editor's **Git commit** field, saving resolves it to a full id. It then exports that commit's `pipelines/`, `recipes/`, `notebooks/` and `scripts/` to a temporary folder (regular files only), and reads and pins the pipeline from there. The snapshot records `source_commit`, which is part of its content hash. A run still reads inputs from the project folder, and refuses any whose content differs from the commit.

### Dispatch

Queued requests are taken oldest first. They are subject to the global limit (2) and each trigger's `max_concurrent`; a request over a limit stays queued. Then:

| Request | Outcome |
| --- | --- |
| Trigger removed | `cancelled`, event `request_cancelled` |
| Trigger turned off (scheduled, not run now) | `cancelled`, event `request_cancelled` |
| Trigger without a target | `failed`, event `request_failed` |
| Run cannot be prepared (snapshot missing…) | `failed`, event `request_failed` with the reason |
| Otherwise | `dispatched` → a pipeline run with `request_id` → `succeeded` / `failed` / `cancelled` as the run ends |

Runs are recorded as started by `schedule: <trigger>` or `run now: <trigger>`. They show in the pipeline's run history too, and a scheduled run can be cancelled from the Pipelines run monitor.

### History

`Ledger::history(trigger)` joins `occurrences` → `execution_requests` → `pipeline_runs`. Each row has:
- the key and due time;
- the decision and reason (`due`, `missed; run by the missed-run policy`, `missed; skipped by the missed-run policy`, `run now, by you`);
- the request state;
- the run id, status, message and times.

Removed triggers keep their history (`deleted_at`).

### Limits of this slice

- Without the background runtime, schedules run only while the app is open. Missed occurrences are reconciled at the next launch by each trigger's policy.
- In the app, SQL and Copy activities on a database connection need that connection open. Otherwise the run fails, naming the connection. (In the background runtime they need it allowed instead.)
- SQL-condition triggers (ADR-0043) check one read-only query on a connection every 60 s to once a day. They run when its first value becomes true or changes. Only a hash of the value is kept. In the app they check on open connections; in the background runtime only on connections allowed for it.
- Custom-event triggers (ADR-0044) start when an event of their name is raised: with Raise event in the app, `hds-runtime raise-event NAME` (which writes the shared ledger and wakes the runtime), or `hds.emit("NAME")` in a notebook or a Notebook, Python or Spark activity (ADR-0054). Each event runs once. A trigger does not start its pipeline for an event raised by a run of that same pipeline: the occurrence is recorded as skipped, with the reason.
- Login triggers (ADR-0045) start for each new login session of this user, read from systemd-logind on Linux; Windows and macOS have no reader yet. Resume triggers start when the computer wakes after at least 90 s asleep.

### Calendar

The calendar button of the Schedules list shows the runs that turned-on timed triggers are due to start over the next 7 days, by day in this computer's time, with what a maintenance window does to each (`scheduler_calendar`, `hds_runtime::calendar`: within each trigger's active period, at most 500 per trigger and 5000 in all). Event triggers are not on it. Choosing a run opens its trigger.

### Maintenance windows

Decision record: [ADR-0042](../adr/0042-maintenance-windows.md). A timed trigger may have up to 16 windows in its definition: `"maintenance": [{ "name": "Backups", "days": ["sat", "sun"], "start": "22:00", "end": "02:00", "time_zone": "Europe/Berlin", "action": "skip" }]`.

- No days: every day. An end at or before the start ends the next day. A DST gap moves a start forward an hour; in a fold the earlier start and the later end count.
- `hold` (the default) stops the trigger's evaluation before an occurrence due inside until the window ends (the tick wakes then); the late occurrences then follow the missed-run policy. `skip` records them as skipped.
- The history names the window (`held by the maintenance window "Backups"; …`, `due in the maintenance window "Backups", which skips runs`). The editor's preview marks held and skipped runs. A window that does not compile makes the trigger invalid in the tick.

## Event triggers

Detected by `JobService` in each step while it holds the lease (after the tick, before dispatch). They are recorded with `Ledger::commit_events`: occurrences once per key, requests, an optional summary event and `last_evaluated_at`, all in one transaction under a lease check.

| Kind | Key | Detected | Notes |
|---|---|---|---|
| App start | `start:<instant>` | first step after the loop's first start in a process | dropped if another process holds the lease |
| Pipeline finished | `run:<run id>` | runs of the upstream pipeline that finished after the watermark with a matching status | only trigger-started runs unless `include_manual`; watermark = now − 60 s; loops refused at save |
| File arrival | `file:<rel path>:<size>:<mtime ms>` | a scan of the folder every 5 s | counts once size and time are unchanged for `stable_secs`; files there at the first look are recorded as skipped |
| Data quality (ADR-0032) | `quality:<quality run id>` | quality runs of the trigger's project finished after the watermark with a rule of the table that `failed` (or `warning`) | watermark = now − 60 s; at most 1,000 runs per step; runs recorded by remediation are recorded as skipped |

- Turning a trigger on, or saving it with a different upstream, folder, pattern, depth, table or outcome, starts detection afresh. Upstream and data quality: from now. Folder: a new first look.
- Events outside the active period are recorded as skipped.
- `started_by` is `app start: …`, `pipeline finished: …`, `file arrival: …` or `data quality: …`. The reason names the run, the file, or the quality run and its tables.
- A folder that cannot be read is reported as the trigger's `problem`, with `watch_problem` and `watch_ok` events. So are data-quality results that cannot be read (no source in the process, a project database that is missing or at another schema); the watermark then does not advance.
- **Loop guard (data quality):** a quality run recorded by a pipeline run is followed back through `Ledger::run_cause` (run → request → occurrence key), through `run:` keys of pipeline-finished triggers, for at most 32 steps. If it reaches a `quality:` key, the event is recorded as skipped: "…; it was checked by a run a data-quality trigger started, which does not start remediation again". A longer chain counts as remediation. Loops through other kinds (for example a file the remediation writes into a watched folder) are not caught.
- Errors and skipped rules do not start data-quality triggers: they are about reaching the data, not about the data.
- Scans skip hidden entries and symbolic links, read no file contents, and are capped at 10,000 matching files (a `watch_truncated` event).
- Settling is judged by size and modification time only. A tool that sets the final size first and then writes the content (preallocation) can make a file count early. Use a longer settle time, or have the producer write under another name (for example `.part`) and rename when done, with a pattern that leaves out the temporary name.
- Upstream detection reads at most 10,000 finished runs per step, already filtered by outcome and by who started the run.

## The background runtime

Decision record: [ADR-0028](../adr/0028-background-runtime.md). `hds-runtime` (crate `crates/service`) hosts the same `JobService` outside the app, so schedules and event triggers run while the app is closed.

```
hds-runtime run ──▶ JobService (holder runtime:<pid>:<random>, runtime.sqlite)
   │                  └─ JobHost → RunHost (UnattendedConnections, DuckDB, recipes)
   └─ local socket <data>/runtime/hds-runtime.sock (0600, token)  ◀── app (bridge api/background.rs), `hds-runtime status|stop` (`raise-event` writes runtime.sqlite, then pokes)
systemd user unit ~/.config/systemd/user/hds-runtime.service ──starts──▶ hds-runtime run --data-dir … --log-dir … --cache-dir …
```

### Who leads

- The lease decides, as before. While the runtime answers on its socket, the app **defers** (`JobService::set_defer`):
  - it does not tick;
  - it gives the lease up once its own runs have ended;
  - the Schedules page says "Background runtime runs the schedules".
- When the runtime stops, the app leads at its next step. If it crashes, the app leads within the 90 s lease.
- While deferring, the app passes these on over the socket:
  - **app start** (`app_started`; the runtime does not count its own starts);
  - **run now**, trigger changes and finished debug runs (`poke`);
  - **cancel** of a run (`cancel_run`) or of a removed trigger's runs (`cancel_trigger_runs`).
- One runtime per data folder (an OS lock on `runtime/runtime.lock`).

### Run hosts

Migration 4 of `runtime.sqlite` adds `pipeline_runs.host`.
- Each `RunStore` holds an OS lock on `hosts/<host>.lock` while it is open.
- `recover_orphans` marks a `running` run interrupted only if it has no host or its host's lock is free.
- `fail_abandoned` fails only `dispatched` requests with no run in progress.
- The leader runs both at start and every minute.

### Connections in the runtime

- Only connections allowed in Settings, Background runtime (preference `runtime.unattended_connections`).
- Their saved settings, and a password from the **OS vault** only. A password in the encrypted credential file fails the run with a message saying so.
- Network settings are read at each connect. Each run opens a connection once and closes it when it ends.

### Starting with the system

Linux: a systemd user unit, with `Restart=on-failure`.
- Settings shows the mode systemd reports:
  - starts at login;
  - starts at boot (lingering on);
  - installed but manual;
  - not installed.
- The app never turns lingering on.
- A unit not written by the app is left alone.
- The unit names `hds-runtime` where the app found it only when that place cannot be changed by other users (no folder above it writable by everyone or by another group, all owned by the user or root). When the app runs from an AppImage (`$APPIMAGE`), or the program is in an AppImage's temporary `/tmp/.mount_…` folder or another folder others can change, it is copied to `<data dir>/bin/hds-runtime` (folder and file 0700), through an exclusively created file whose SHA-256 must match the original, and the unit names the copy. If the data folder itself is in a folder others can change, installing is refused with a message. Settings reports a unit (for example one an earlier version wrote) that names a program in such a folder or a missing one; turning the background runtime off and on again rewrites it (F15, HDS-074). The copy is made when the runtime is installed: after updating the AppImage, turn it off and on again to run the new version. The copy has no Python or Spark next to it, so background notebook runs from an AppImage use the interpreter chosen in Notebooks > Python (or `HDS_PYTHON`) and refuse `hds.spark()` unless `HDS_SPARK_HOME`/`HDS_JAVA_HOME` are set.

macOS (launchd) and Windows (service or Task Scheduler, with a named pipe for IPC) are not built.

### IPC methods

| Method | Params | Result |
| --- | --- | --- |
| `status` | | version, pid, holder, started_at, looping, leader, running, queued, last_tick, next_wake, last_error |
| `poke` | | `true` |
| `app_started` | | `true` |
| `cancel_run` | `run_id` | whether a run there was cancelled |
| `cancel_trigger_runs` | `trigger_id` | how many runs were cancelled |
| `shutdown` | | `true`; the runtime stops (5 s grace for runs) |

Every request carries `params.token` (the content of `runtime/token`, renewed at each start).
