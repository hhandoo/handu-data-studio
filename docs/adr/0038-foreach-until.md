# ADR-0038: ForEach and Until run another pipeline as the loop body

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 5's control flow includes ForEach and Until. Other tools nest activities inside a loop activity, which needs a nested canvas, nested validation and nested run history. Execute pipeline (ADR-0037) already runs a whole pipeline inside an activity, through the same host, with pinned copies in schedules and loop checks.

## Decision

1. **The body of a loop is another pipeline of the project.** Both activities reuse Execute pipeline's child run: the same host, variable checks, loop and depth limits (8), cancellation, and pinning into schedules (`pinned`, recursively).
2. **ForEach:** `{ "type": "for_each", "items": "variables.tables", "pipeline_id": "…", "item_variable": "table", "parameters": {…}, "parallel": 1 }`. `items` is a reference (as for If, ADR-0036) that must name a JSON list of at most 1000 items, read when the activity starts. Each item runs the child once with `item_variable` set to it. Up to `parallel` (1–8) run at once; once one fails, no further item starts and the activity fails with `item <n> of <total>: …`. Output: `{pipeline, items, succeeded}`.
3. **Until:** `{ "type": "until", "pipeline_id": "…", "reference": "variables.done", "op": "eq", "value": true, "max_iterations": 10, "delay_secs": 0 }`. The child runs; then the test is checked against that run's variables and activity outputs. If it does not hold, the child runs again, starting with the variables it ended with, after `delay_secs`. It fails when a run fails, the test cannot be compared, or it still does not hold after `max_iterations` (1–1000). Output: `{pipeline, iterations, variables}`.
4. **No expressions, no code:** the list and the test are references and fixed comparisons, as for If.

## Consequences

- Loops need no new canvas concept, and a loop body can be run and debugged on its own as a pipeline.
- A body is a separate file; a two-activity loop needs a second pipeline.
- Iterations are not recorded as attempts of their own; the activity's output summarises them.
