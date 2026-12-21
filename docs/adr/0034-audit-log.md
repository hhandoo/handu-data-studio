# ADR-0034: A per-computer, hash-chained audit log

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phase 9 calls for an audit log: a record a person (or their organisation's reviewer) can read later of the consequential things done with the app. It sits beside rules that constrain it:

- **No telemetry.** Nothing may leave the computer: the log is local, and exporting it is an explicit action.
- **Secrets and data stay out of logs** (CLAUDE.md rule 4): no SQL text, values, passwords, tokens or connection settings.
- **Preserve user data:** the application database changes only through a versioned, backed-up migration, with a test that upgrades a populated database.
- The background runtime (`hds-runtime`) is a second process that may write to the same database.

## Decision

1. **Where:** a table `audit_log` in the application database (`app.sqlite`, migration 3). The log describes this computer, not a project: a project is shared through Git, and its history belongs to Git.
2. **What an entry holds:** time (UTC, milliseconds), category (`connections`, `sql`, `git`, `schedules`, `quality`, `notebooks`, `warehouse`, `updates`, `settings`), action, target (a name: a connection, branch, schedule, table), outcome (`ok`, `refused`, `failed`), a short detail and the actor (`app` today). Each field is bounded and reduced to one line: control and bidirectional-override characters become spaces.
3. **What is recorded:** the bridge wraps 41 consequential calls (connection save, delete, import, export and unattended use; data-changing SQL, recorded as the statement kinds only; Git commit, push, pull, merge, resolve, discard, branch deletion, tokens; schedules; quality rules and approvals; notebook trust, import and deletion; Python packages; warehouse drops, restores and backup deletion; update installation; network settings; the background runtime). The wrapper records the call's outcome and returns its result unchanged; a failure to write the entry is logged as a warning and does not fail the call. Read-only actions are not recorded.
4. **Integrity:** every entry stores the SHA-256 of the previous entry (`prev_hash`) and its own `hash`, over the id and length-prefixed fields. `audit_verify` walks the chain and names the first entry that does not hold. Triggers make the table refuse `UPDATE` and `DELETE`. Appending reads the last hash and inserts in one `BEGIN IMMEDIATE` transaction, so two processes cannot fork the chain.
5. **Reading:** Settings → **Audit log** lists entries newest first, 200 at a time, filtered by category and by text (matched literally), with **Check integrity** and **Export…** (JSON Lines, written to a temporary file then moved into place; the export itself is recorded).

## Consequences

- The chain catches corruption and edits made by tools that ignore it. It does not stop someone who controls this user account from rewriting the whole chain or cutting entries off its end; signing entries with a key the user cannot read would need an operating-system service, which is out of scope. This is said in the app and in `docs/architecture/security.md`.
- There is no retention limit: entries are small (a few hundred bytes), and removing them would defeat the purpose. A future retention setting would archive, not delete, after confirmation.
- Schedule runs are not duplicated here: their history is in `runtime.sqlite` (ADR-0021).
- Recording more calls means wrapping them in `crates/bridge/src/api/*` with `crate::audit_log::record`; reviewers check that no SQL text, values or secrets reach an entry.
