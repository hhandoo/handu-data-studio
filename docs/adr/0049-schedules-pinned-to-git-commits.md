# ADR-0049: Schedules can be pinned to a Git commit

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

D13 says production jobs run immutable snapshots: a content hash, plus an optional Git commit. Since ADR-0026 a schedule pins the pipeline as the project folder holds it when the schedule is saved. Since ADR-0034 and ADR-0036 it also pins the recipes, notebooks, scripts and called pipelines it reads. Phase 8 asks for jobs pinned to commits: a team reviews and commits a change, and the schedule runs what was committed, not whatever is in the working folder when the schedule is saved.

## Decision

1. **A schedule may name a commit.** The editor has a **Git commit** field: empty, or a commit id, branch or tag of the project's repository. It is resolved when the schedule is saved, and the full commit id is stored. A branch therefore does not move the schedule later; saving the schedule again re-resolves it.
2. **The commit's content is pinned.** `hds_git::Repository::export_commit` writes the commit's `pipelines/`, `recipes/`, `notebooks/` and `scripts/` into a temporary folder. It writes regular files only: symbolic links and submodules are skipped, and every path must stay inside the folder. `hds_service::pin_inputs_at_commit` reads the pipeline from there and pins its inputs against the commit's files:
   - recipe SHA-256;
   - notebook and script code fingerprints;
   - called pipelines, embedded.
   The temporary folder is removed afterwards.
3. **The commit is part of the snapshot.** `Pipeline.source_commit` (serialised only when set) records the full id. It is part of the content hash, so the same pipeline pinned to another commit is a new published version. No `runtime.sqlite` migration is needed: the snapshot JSON carries it.
4. **Runs read the working folder and refuse a mismatch.** A run takes the pipeline itself from the snapshot. It reads recipes, notebooks and scripts from the project folder, as before. The existing pin checks refuse an input whose working copy no longer matches the commit ("changed since this schedule was saved"). Checking the commit out again, or discarding the edit, lets the run go.
5. **Shown and audited.** `TriggerDto.source_commit` is listed. The Schedules page shows "Runs: Git commit <12 characters>" or "the project folder as it was when saved". The audit-log entry for saving a schedule names the commit.

## Consequences

- A team can schedule exactly what was reviewed, and a run never quietly uses uncommitted edits to its inputs. It refuses instead.
- A run never checks out or writes files itself. Running a commit's inputs while the working folder holds something else would need a per-run export folder; that is not built.
- Pinning works on raw bytes for recipes. A Git `core.autocrlf` checkout that changes line endings makes the working recipe differ from the blob, so the run refuses. Notebooks and scripts compare code fingerprints. This is recorded in KNOWN_ISSUES.
- Other inputs a pipeline names (connections, warehouse tables, files outside the project) are data, not code, and are not versioned.

## Alternatives considered

- **Run from a checkout per run** (a worktree or exported folder): exact, but it adds disk use and clean-up per run, and notebooks that read relative paths would see a different folder. Deferred.
- **Store only the commit id and read the commit at run time:** this needs the repository at run time. It would also fail if history were rewritten, and it gives no content hash to show as the version.
