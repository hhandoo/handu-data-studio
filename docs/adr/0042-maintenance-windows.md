# ADR-0042: Maintenance windows on timed triggers

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 6 asks for maintenance windows: times when scheduled runs must not start, for example while a database is backed up. The scheduler (ADR-0015, ADR-0026) already decides each occurrence once, in a transaction, with a missed-run policy for occurrences that were late. A window has to fit that model, survive DST, and explain itself in the "why did or didn't this run" history.

## Decision

1. **Where:** windows are part of a timed trigger's definition (`maintenance`, at most 16), stored and pinned with it. No schema change is needed, and a trigger without windows serialises as before. Event triggers refuse windows.
2. **Shape:** `{ "name": "Backups", "days": ["sat", "sun"], "start": "22:00", "end": "02:00", "time_zone": "Europe/Berlin", "action": "hold" | "skip" }`.
   - No days means every day.
   - An end at or before the start ends the next day; the window belongs to the day it starts.
   - Times are local to the window's own time zone.
   - A start in a DST gap moves forward an hour. In a fold the earlier start and the later end are used, so a window is never shorter than written.
3. **Hold** (the default): the trigger is not evaluated past an occurrence due inside a window until the window ends. The tick's next wake-up is the window's end. The occurrence is then late, as if the computer had been off, and the trigger's missed-run policy decides:
   - by default the latest runs once;
   - "skip" drops them;
   - "catch up" runs them oldest first.

   The history says `held by the maintenance window "Backups"; run by the missed-run policy when it ended` or `… skipped …`.
4. **Skip:** occurrences due inside are recorded as skipped with `due in the maintenance window "Backups", which skips runs`.
5. **Checks:**
   - Saving refuses a window with a bad time, the same start and end, an unknown day or time zone, a long or multi-line name, or too many windows.
   - A stored trigger whose windows do not compile is reported invalid by the tick, never run without them.
6. **Editor:** the trigger dialog lists the windows and edits each in a small dialog. The preview of next runs marks each occurrence that a window holds or skips.

## Consequences

- Windows are per trigger. A window shared by every trigger is entered on each one.
- Runs already started are not stopped when a window begins.
- Event triggers are not held.
