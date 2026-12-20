# ADR-0032: Data quality in pipelines and schedules: a Data quality activity, a data-quality event trigger, and a loop guard

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

ADR-0031 built data-quality rules and checks that run when someone asks, in the Catalogue. The plan also asks for data-quality events that trigger remediation pipelines or notebooks. Two pieces are missing for that:
- a way for a pipeline to run checks, so checks can run on a schedule and remediation can follow them in the same pipeline;
- an event trigger that starts a pipeline when checks find rules that do not hold.

What already exists:
- the pipeline runtime (`hds-runtime`), with host activities carried out by a `RunHost` (`hds-service`) in the app and in the background runtime (ADR-0021, ADR-0028);
- event triggers detected by `JobService` under the scheduler lease, recorded once per key (ADR-0027);
- quality runs and results kept in the project database (project migration 4, ADR-0031);
- local warehouses opened by the app as their only writer (ADR-0024);
- sessions the person opened in the app, and connections allowed for runs without the app (ADR-0028).

Constraints:
- **Never fabricate.** An activity must not succeed when a rule could not be checked or was not run. A trigger that cannot read results must say so, not stay silent.
- **Preserve user data.** The project database changes only through `hds_metadata::migrate`, with a backup. A process that only reads results must not migrate a project on its own.
- **No network beyond what the person allowed.** Checks in the app use only open sessions; in the background runtime, only connections allowed for runs without the app.
- **Only reading.** Checks open warehouses read-only where the process does not already have them open.
- **No runaway loops.** A remediation pipeline that checks the same rules and still fails must not start itself again and again.

## Decision

1. **A `data_quality` activity** in the pipeline document: `{ "type": "data_quality", "asset": "<catalogue key>", "rule_ids": ["…"], "fail_on": "failure" | "warning" }`.
   - Every field is optional. No asset means every table with rules. No rule ids means every rule that is turned on. `fail_on` defaults to `failure`, and defaults are not written.
   - Validation refuses keys with spaces around them, keys that are not warehouse or connection tables, empty rule ids and a rule chosen twice.
   - The host carries it out (`hds_service::quality::run_checks`) through `hds_governance::quality::run_for_pipeline`.
   - It fails on any rule that failed, could not be checked (error) or was skipped (custom SQL not approved on this computer, a check of an unknown kind). It fails on warnings only with `fail_on: warning`.
   - The failure message names up to five rules and gives the quality run's id: `1 of 3 data-quality rules did not pass: "Emails present" failed (quality run 7; see Catalogue, Quality)`.
   - On success, the output is the counts and the quality run's id.
   - A chosen rule that no longer exists fails the activity with that reason, before anything is checked. So do a project with no rules, a table with no rules, and rules that are all turned off.
   - Cancelling the run stops the checks: warehouses in use are interrupted and connection queries cancelled.
   - Results are recorded like the Catalogue's, with `started_by = pipeline:<run id>:<pipeline id>`.
   - The activity draws no lineage edge: checks only read.

2. **The project database is opened without migrating it** (`hds_metadata::open_current`, `Project::database_at`).
   - It opens only a database already at this version's schema.
   - A missing file, an older schema and a newer schema are refused. Nothing is created, migrated or backed up.
   - An older project is refused with "open it in the application once to upgrade it". The background runtime and the scheduler therefore never upgrade a project on their own; the app does, with its backup, when the person opens it.

3. **Where the tables come from.**
   - In the app, warehouses are lent from the app's own open warehouses (`AppWarehouses`). The activity waits at most 30 s for one in use, then fails with "busy with other work". Connection tables need the connection open in the app, found by the profile's name. Two open sessions with that name are refused.
   - In the background runtime, each activity opens the warehouses it needs **read-only** (`RunWarehouses`) and closes them when it ends. If the app holds a warehouse open, the open fails and the message says the app may have it open. Connection tables use connections allowed for runs without the app, found by the profile's name. Two saved profiles with the same name are refused.
   - Rules name connection tables by the profile's name (ADR-0029), so the lookup is by name in both places.

4. **A `quality_result` event trigger**: `{ "type": "quality_result", "asset": "<catalogue key or empty>", "on": "failed" | "warning" }`.
   - It counts each quality run of the trigger's project in which a rule of the table (or of any table, when empty) has status `failed`, or `failed` or `warning` with `on: warning`. Errors and skipped rules do not count: they are about reaching the data, not about the data.
   - The event key is `quality:<quality run id>`, so each quality run starts the trigger at most once.
   - Detection runs with the other event triggers in each step under the lease. It reads quality runs finished after `last_evaluated_at`, at most 1,000 per step, through a `QualityRuns` source injected into `JobService` (`hds_governance::quality::ProjectQualityRuns`). The watermark trails by 60 s, as for upstream completion.
   - Turning the trigger on, or saving it with another table or outcome, starts detection afresh from that moment.
   - A source that is missing, or a project database that cannot be read, is reported as the trigger's problem, and the watermark does not advance.
   - `started_by` is `data quality: <trigger name>`. The reason names the quality run and the tables.
   - Validation refuses tables that are not warehouse or connection keys, and keys with spaces around them.

5. **The loop guard.** A quality run recorded by a pipeline run is followed back through `Ledger::run_cause` (run → request → occurrence → trigger kind). If the chain reaches a data-quality trigger, directly or through pipeline-finished triggers, the event is recorded as **skipped** with the reason "it was checked by a run a data-quality trigger started, which does not start remediation again".
   - The chain is followed at most 32 steps. A longer one counts as remediation, so the guard errs toward not running.
   - Quality runs from the Catalogue, from debug runs and from runs started by time-based or other event triggers count.
   - Remediation can still check its work (a re-check activity after the fix). The re-check's failure fails the remediation run, and is shown in history without starting it again.

6. **Remediation notebooks are not built.** The plan names notebooks too. Pipelines have no Notebook activity yet (Phase 6), so the trigger starts pipelines only. Notebook remediation will come through that activity.

## Consequences

- Checks can run on a schedule, and a failed check can stop the rest of a pipeline or lead to remediation activities in it (dependencies `on failure`).
- A team can attach one remediation pipeline to a table's rules, whoever ran the checks.
- The background runtime can check warehouse tables only while the app does not have the warehouse open. In the app, a scheduled check waits for the warehouse at most 30 s.
- A project the background runtime has not seen since an upgrade of the app is refused until the app opens it. This is shown as an activity failure or a trigger problem.
- Loops through other trigger kinds are not caught. For example, remediation that writes a file a file-arrival trigger watches, whose pipeline checks the rules again. The chain of causes stops at triggers that are not data-quality or pipeline-finished triggers.
- Not built: remediation notebooks, custom Python rules (ADR-0031), and checks of connection tables in the background runtime when the connection's password is not in the OS vault (ADR-0028).
