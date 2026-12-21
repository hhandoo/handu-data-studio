# ADR-0044: Custom-event triggers

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 6 lists custom-event and local API/CLI triggers: a pipeline should start when something outside the scheduler says so. Examples are a script that finished a file drop, or a person pressing a button. The app has no network API and must not grow one (network policy). The background runtime's local socket needs a per-start token that only the app reads (ADR-0028). Both processes already share `runtime.sqlite`, and event triggers already record each event once per key (ADR-0027).

## Decision

1. **Shape:** `{ "type": "custom_event", "name": "orders_ready" }`. A name is 1 to 64 ASCII letters, digits, `_`, `.` or `-`, and starts with a letter or digit. It is checked when a trigger is saved and when an event is raised. It is an event trigger: no times to preview and no missed-run policy.
2. **Raising an event** writes one row in the existing `scheduler_events` table: kind `custom_event`, no trigger, detail `<name> raised <source>`. No schema change is needed, and the event shows in the history. There are two ways to raise one:
   - **From the app:** Raise event on the trigger's page (`scheduler_raise_event`, recorded in the audit log). The app wakes its own scheduler and the background runtime.
   - **From a terminal or another program:** `hds-runtime raise-event NAME [--data-dir D]`. It writes the row in the shared ledger, then wakes the background runtime through its socket if it runs. It works whether or not the runtime runs. No new socket method and no network listener were added.
3. **Detection:** the process that leads the schedules reads events of the trigger's name raised after it was last evaluated. Each event becomes one run, keyed `event:<row id>`, so a look back over the last minute cannot run one twice. The leader looks every 5 seconds while a custom-event trigger exists, because another process may raise events without waking it. The history says `the event "orders_ready" was raised from the command line`.
4. **Off and on:** events raised before a trigger is saved, or while it is off, do not count. Saving or turning on restarts its evaluation at that moment, as for upstream and data-quality triggers.

## Consequences

- Any program running as the same user can raise an event by running `hds-runtime`. This is the same trust boundary as the user's files and `runtime.sqlite`. Nothing is reachable from another user or another computer.
- A pipeline activity that raises an event is not built. It would need a loop guard like the data-quality one (ADR-0032).
- Events carry no payload: a trigger knows that an event happened, not data about it.
