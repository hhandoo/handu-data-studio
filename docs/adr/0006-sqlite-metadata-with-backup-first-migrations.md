# ADR-0006: SQLite metadata with backup-first migrations

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

Application settings and project metadata need a durable, inspectable, transactional store, and upgrades must never lose user data.

## Decision

Use SQLite through `rusqlite` 0.44 (bundled). A shared migration engine applies append-only migrations in one transaction, after an online backup when user tables exist, validates with `integrity_check` and `foreign_key_check` before commit, and refuses databases with a newer schema.

## Consequences

Safe upgrades and downgrades-by-refusal. Backups consume disk space; they are kept under the data directory's `backups/` and project `history/backups/` and are never deleted automatically.
