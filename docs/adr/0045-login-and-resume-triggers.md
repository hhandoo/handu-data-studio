# ADR-0045: Login and resume triggers

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Phase 6 lists triggers for "user login" and "resume" (waking from sleep). Neither is a clock time. Both depend on the operating system. The scheduler already records event triggers once per key (ADR-0027) and runs in the app or the background runtime (ADR-0028). Nothing may be sent off the computer, and no system setting may be changed to see these events.

## Decision

1. **Shapes:**
   - `{ "type": "login", "remote": false }`. With `remote`, logins over the network (SSH and the like) count too.
   - `{ "type": "resume" }`.

   Both are event triggers: no times to preview and no missed-run policy.
2. **Logins (Linux):** the process that leads the schedules reads systemd-logind's session files in `/run/systemd/sessions` every 5 seconds.
   - A session counts when it is this user's (`UID`), of class `user` (not the login screen), and has a start time (`REALTIME`).
   - Sessions that started after the trigger was last evaluated start one run each, keyed `login:<session id>:<start>`.
   - Sessions that began before the trigger was saved or turned on do not count.
   - logind calls these files private, so a file that cannot be read is skipped, and an unreadable folder is shown as the trigger's problem. No D-Bus client was added.
   - On Windows and macOS there is no reader yet, and the trigger says "logins cannot be seen on this system yet".
3. **Resume:** the scheduler loop notes the wall-clock time and the monotonic clock before each wait. On Linux and macOS the monotonic clock stops during sleep. When the wall clock moved at least 90 seconds more than the monotonic clock, the computer is taken to have slept, and resume triggers start once (`resume:<time>`). The history says how long it slept.
   - Setting the clock forward by more than 90 seconds looks the same, and counts.
   - Only a process that was running before the sleep can notice it.
4. Both work in the app and in the background runtime. Whichever leads the schedules starts the runs. A wake noticed by the process that does not lead is not passed on, as for app start.

## Consequences

- A login trigger in the background runtime sees a login only while the runtime runs. A systemd user unit without lingering starts at the first login, so that first login is before the runtime's watch. Later logins (another session, a new login after logging out with lingering) count.
- Resume detection on Windows depends on whether the monotonic clock there stops during sleep. It is not verified.
- logind's file format may change. The reader then finds no sessions or reports a problem; it never starts runs for sessions it cannot read.
