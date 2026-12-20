# ADR-0039: Python script activity, trusted per file like notebooks

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 5's activity library includes a Python script. Python can do anything the user can, so a script that arrived by a Git pull or a copy must not run unseen (D13, "never automatically execute untrusted repository code"). Notebooks already have that model (ADR-0025, ADR-0035): a trust record per file with the code's fingerprint, kernels started by the engine, the `hds` SDK, and fingerprints pinned into schedules.

## Decision

1. **Scripts are project files:** `scripts/…/name.py`, plain path components only, at most 1 MiB. The activity names one: `{ "type": "python", "script": "scripts/clean.py", "parameters": {…}, "warehouse": "…", "environment": "…" }`.
2. **Trust:** a script runs only when the trust store (the same file as notebooks') holds its current fingerprint, computed as for a notebook with one code cell of the script's text. The pipeline inspector shows the script's text and a Trust action; the app trusts the file only if it still holds exactly the text that was shown, and records it in the audit log. Any change, inside or outside the app, needs a new review.
3. **Run:** the text that was checked (not a second read) runs as one cell in a fresh kernel in the chosen environment (or the base Python), from the script's folder, with the `hds` SDK of the Notebook activity. `hds.params()` returns `parameters`; the kernel is stopped when the activity ends; a failure is one line (`scripts/clean.py failed: ValueError: …`); typed input fails the activity. Output: `{outputs}` from `hds.output()`.
4. **Schedules** pin the script's fingerprint (`script_fingerprint`); a later change is refused until the schedule is saved again.
5. **No editor:** scripts are written in the user's editor; the app reviews and runs them.

## Consequences

- One trust model for all Python the app runs.
- Not built: per-kernel resource limits and network enforcement (D14), and lineage of what a script reads or writes.
