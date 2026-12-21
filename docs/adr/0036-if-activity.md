# ADR-0036: Branching with an If activity and `true`/`false` dependency conditions

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 5 lists control flow (If, ForEach, Until, Execute pipeline) among the activities. Pipelines are a flat graph of activities with dependency conditions (succeeded, failed, completed, skipped) and run variables. Branching on a value is the first need: publish when enough rows loaded, alert otherwise.

Constraints: a pipeline file can come from someone else through Git, so a condition must not be a way to run code; and a typo in a condition must not quietly pick a branch.

## Decision

1. **An `if` activity:** `{ "type": "if", "reference": "activities.load.output.rows", "op": "ge", "value": 100 }`. It compares one value of the run with a constant and succeeds with output `{"result": true|false}`.
2. **References** are dotted paths of two kinds only: `variables.<name>[.path]` and `activities.<id>.output[.path]` (object keys, or list indexes). Validation requires the variable to exist and the activity to be upstream of the If, directly or not, so its output is known when the test runs.
3. **Operators** are fixed: `eq`, `ne`, `gt`, `ge`, `lt`, `le` (two numbers or two texts), `contains` (text in text, or item in list), `empty`, `not_empty`. Numbers compare by value (`3` equals `3.0`). There is no expression language and nothing is evaluated as code.
4. **Errors fail the activity:** a reference that leads nowhere (except with `empty`, `not_empty` and `ne`), or values that cannot be ordered or contained. Its branches are then skipped and, unless handled `on failure`, the run fails.
5. **Branches:** a dependency on an If can use the conditions `true` or `false`; validation refuses them on any other activity. The dependent runs when the If succeeded with that result and is skipped otherwise, with a message such as `"enough" found its test true, and this activity runs when it is false`. Skips flow on through `on success` dependencies as before.
6. The executor decides an If itself, in its loop, from the variables and the outputs of activities that have succeeded; no thread and no host call.

## Consequences

- Branching works in the app and in the background runtime without host changes.
- Retries and time-outs are allowed on an If but have no effect.
- Not built: ForEach, Until and Execute pipeline, which need nested activities or another pipeline's snapshot.
