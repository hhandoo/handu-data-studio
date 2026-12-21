# ADR-0054: `hds.emit` raises custom events from notebooks and scripts

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Custom-event triggers exist (ADR-0044). Events can be raised from the app or from `hds-runtime raise-event`. Notebooks and Python scripts could not raise them: `hds.emit` raised "not available yet". A notebook that finishes loading data is the natural place to say "orders are ready". An event raised by a pipeline that the same event starts would start it again, with no end.

## Decision

1. **`hds.emit(event)`** sends an `emit` request over the kernel's stdin channel, like every SDK call. The name rules are the event-name rules of ADR-0044. It returns the event's id. It takes no data, because events carry none: the earlier signature's `**data` is gone.
2. **Where it is recorded:**
   - In the Notebooks editor, the event is raised through the app's job service, `from notebook <path>`, and audit-logged like events raised from the app.
   - In a Notebook, Python script or Spark activity, it is written to `runtime.sqlite` in the data folder, `from a run of pipeline <id> (<notebook or script>)` (`hds_runtime::event_source_of_pipeline`), and the background runtime is woken if it runs. This is the same path as the command line, so the app or the runtime, whichever leads, starts the triggers.
   - Python data-quality rules cannot raise events.
3. **No loops.** A custom-event trigger does not start its pipeline for an event raised by a run of that same pipeline. The occurrence is recorded as skipped, with the reason. Events from other pipelines, the app or the command line start it as before. Longer cycles through several pipelines are bounded by each trigger's concurrency limit, as before; they are not detected.

## Consequences

- Pipelines can hand over to each other through named events, from code.
- `hds.connection` and `hds.secret` remain unbuilt: they need a credential broker that hands secrets to kernels without exposing them, which is a separate decision.
