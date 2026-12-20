# ADR-0037: Execute pipeline, with child pipelines pinned into schedules

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 5's control flow includes Execute pipeline: one pipeline runs another (a shared load step, a reusable clean-up). Schedules already pin what they run: recipes by SHA-256 (HDS-083) and notebooks by fingerprint (ADR-0035), so a pulled change never runs unattended. A called pipeline is project content too, and pipelines calling each other can loop.

## Decision

1. **The activity:** `{ "type": "execute_pipeline", "pipeline_id": "…", "parameters": {…} }`. The child runs to the end inside the activity, through the same activity host (connections, warehouses, notebooks), with its variables set from `parameters` (each must be a variable of the child). Its output is `{pipeline, status, activities: {id: status}, variables}`. A failed child fails the activity with `pipeline <id> failed: <its first unhandled failure>`; a cancelled or timed-out activity cancels the child.
2. **Where the child comes from:** from the editor, the host reads `pipelines/<id>.hdp.json` of the project. When a schedule is saved, `pin_inputs` embeds a pinned copy of each child (`pinned`), recursively, with the child's own recipes, notebooks and children pinned too; a scheduled run executes the copy and never reads the file.
3. **Loops and depth:** a pipeline may not call itself (validation), nor any pipeline already running above it (refused at run time, and when a schedule is saved, naming the chain). Nesting stops at 8 levels.
4. **History:** the child's activities are not recorded as attempts of their own; the parent activity's output lists how each ended.

## Consequences

- Reuse without copying activities, with unattended runs that do exactly what was saved.
- A schedule must be saved again to pick up a changed child.
- Not built: per-activity history of child runs. ForEach and Until reuse this child run (ADR-0038).
