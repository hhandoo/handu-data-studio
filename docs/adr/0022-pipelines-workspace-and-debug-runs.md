# ADR-0022: Pipelines workspace: project pipeline files, in-process debug runs and safe resume

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

ADR-0021 added the pipeline runtime as a library. Phase 5 also asks for a pipeline canvas, debug runs from the app and a run monitor. The background runtime process (Phase 6) does not exist yet, so runs started from the app have to execute somewhere now. They must still use the same executor and history that scheduled runs will use later.

Points to settle:

- where pipeline documents live, and how they are shared;
- how the app's activity host reaches connections, Local DuckDB and recipes without holding credentials;
- what a run reuses when it resumes after the pipeline was edited.

## Decision

1. **Pipelines are project files.** Each pipeline is stored as `pipelines/<id>.hdp.json` in the project folder (`hds_runtime::files`).
   - Deleting a pipeline moves the file to the project's `.history` folder.
   - Import never overwrites: an id already in use gets a new id.
   - Export refuses to replace an existing file.
   - A pipeline names connections by profile id only. Hosts, users and passwords never enter the document.
2. **Canvas positions are part of the document but not of its identity.** `layout` maps activity ids to positions. The content hash leaves `layout` out, so moving a box does not publish a new version.
3. **Debug runs execute in the app process.** `start_pipeline_run`:
   - validates and publishes the document as edited (an unchanged document reuses its snapshot);
   - records the run in `<data dir>/runtime.sqlite`;
   - executes it on a background thread, and returns the run id at once.

   The app reads progress by polling `pipeline_runs` and `pipeline_run_attempts` every 500 ms while a run is in progress. `cancel_pipeline_run` cancels the run's token. Closing the app cancels a run in progress; a run cut short by a crash is marked `interrupted` the next time the store opens.
4. **The app's activity host** (`crates/bridge/src/api/pipelines.rs`):
   - **SQL / Copy on a connection** use a connection the user has already opened. A closed connection fails the activity with "connect it before running the pipeline". The host never connects on its own, so the network policy and credential prompts stay where they are.
   - **SQL / Copy on Local DuckDB** use an analytics session owned by the run, closed when the run ends.
   - **Run recipe** loads the project's recipe and writes it to a file.
   - **Files** are not replaced unless the activity's Replace option is on.
   - **Cancellation** goes to the connection's cancel or the session's interrupt.
5. **Resume reuses only what is still valid.** Resuming a failed, cancelled or interrupted run reuses an activity's earlier output only if all of these hold:
   - it succeeded in that run;
   - its kind, parameters, dependencies and enabled flag are unchanged since then (names, retries and timeouts do not count);
   - every enabled activity it depends on is reused too;
   - the pipeline's variables are unchanged.

   Everything else runs again.
6. **The run is gated in the UI.** Run is disabled while validation reports problems. Edits are saved before a run starts.

## Consequences

- Reuse covers outputs, not side effects that live in a session. A Local DuckDB table created by a reused activity is not in the new run's session, so an activity reading it fails. Pipelines that pass data between activities on Local DuckDB should write files or use a database connection. The UI says that resuming reuses what succeeded; the pipeline documentation spells this out.
- Debug runs stop when the app closes. Unattended runs need the runtime process (Phase 6), which will host the same executor and store.
- Status colours on the canvas are specific to this workspace; the Data Modeler canvas does not share them.
- The canvas draws dependencies but does not create them by dragging. Dependencies are added in the inspector. Drag-to-connect is left for later.
