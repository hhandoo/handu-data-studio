# Pipelines (`hds-runtime`)

A pipeline is a set of activities connected by dependencies. The runtime library validates pipelines, publishes immutable versions, runs them as a DAG and records every attempt in `runtime.sqlite`. Decision record: [ADR-0021](../adr/0021-pipeline-runtime-library.md). The pipeline canvas, debug runs from the app and the run monitor are the next steps (IMPLEMENTATION_PLAN.md, Phase 5).

## Document (`format: 1`)

```json
{
  "format": 1, "id": "p1", "name": "Nightly load", "max_parallel": 4,
  "variables": { "batch": null },
  "activities": [
    { "id": "extract", "name": "Extract", "type": "copy", "connection_id": "c1", "database": "shop",
      "sql": "SELECT * FROM orders", "dest": "/data/orders.csv", "format": "csv",
      "retry": { "count": 2, "interval_secs": 30, "backoff": 2, "max_interval_secs": 300 },
      "timeout_secs": 3600 },
    { "id": "load", "name": "Load", "type": "sql", "connection_id": "", "sql": "CREATE TABLE …",
      "depends_on": [{ "activity": "extract", "condition": "succeeded" }] },
    { "id": "alert", "name": "Alert", "type": "fail", "message": "extract failed",
      "depends_on": [{ "activity": "extract", "condition": "failed" }] }
  ]
}
```

| Type | Carried out by | Parameters |
| --- | --- | --- |
| `sql` | host | `connection_id` (empty: Local DuckDB), `database`, `sql` |
| `copy` | host | `connection_id`, `database`, `sql`, `dest`, `format` (`csv`, `jsonl`, `parquet`), `overwrite` |
| `run_recipe` | host | `recipe_id`, `dest`, `format`, `overwrite` |
| `wait` | executor | `seconds` |
| `set_variable` | executor | `variable` (declared in `variables`), `value` |
| `fail` | executor | `message` |

## Dependency conditions

| Condition | The activity runs when the dependency… |
| --- | --- |
| `succeeded` (default) | succeeded, is disabled, or was reused by a resumed run |
| `failed` | failed or timed out |
| `completed` | succeeded or failed |
| `skipped` | was skipped |

An activity runs once every condition holds. It is skipped as soon as one cannot hold, with the reason recorded. A run **fails** if an activity failed and nothing depends on it with `failed` or `completed`, and is **cancelled** if it was cancelled before finishing.

## Attempts

- Retries: attempt *n* (n ≥ 2) waits `interval × backoff^(n−2)` seconds, capped at `max_interval_secs`.
- Timeouts and cancellation signal the attempt's `CancelToken`. After a 5 s grace period the executor gives up waiting. The status is `timed_out` or `cancelled`.
- Statuses: `succeeded`, `failed`, `timed_out`, `skipped`, `cancelled`, `disabled`, `reused`; plus `interrupted` for attempts a crash left open.

## `runtime.sqlite` (migration 2)

| Table | Holds |
| --- | --- |
| `pipeline_snapshots` | published versions: `version`, `content_hash` (SHA-256 of the canonical JSON), the document. Unique per `(pipeline_id, version)` and `(pipeline_id, content_hash)` |
| `pipeline_runs` | one row per run: snapshot, `resumed_from`, `request_id` (scheduler request, when scheduled), who started it, times, status, message |
| `activity_runs` | one row per attempt (attempt 0 for activities that did not run): status, times, message, JSON output |

Runs are written as they go, so the attempts table is also the checkpoint: resuming a failed, cancelled or interrupted run reuses its succeeded activities' outputs. SQL text and result rows are never stored.
