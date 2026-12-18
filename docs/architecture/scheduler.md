# Scheduler core (`hds-scheduler`)

A library that decides **when** work is due and records each decision durably. It does not run work. The background runtime (planned) hosts it and dispatches the execution requests it queues. Decision record: [ADR-0015](../adr/0015-scheduler-core.md).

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
