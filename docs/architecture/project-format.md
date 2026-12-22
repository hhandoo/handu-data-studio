# `.hdw` project format (format version 1)

A project is a **folder** whose name ends in `.hdw`. Folders are diff-friendly, robust to partial corruption, and easy to back up or put under version control.

```
Sales Analytics.hdw/
├── project.json        manifest (format tag, format version, id, name, timestamps, app version)
├── metadata.sqlite     datasets, saved queries, query history, the catalogue inventory, data-quality results (versioned migrations; machine-local)
├── models/             data models (<id>.hdm.json; .history/ holds versions and deleted models), see data-modeler.md
├── diagrams/           diagram layouts, separate from models (Phase 5)
├── queries/            exported .sql files                 (Phase 4)
├── documentation/      generated documentation
├── recipes/            Data Preparation recipes (created when first used), see data-prep.md
├── pipelines/          pipelines (created when first used), see pipelines.md
├── notebooks/          notebooks (created when first used), see notebooks.md
├── catalog/            what people say about the project's data (created when first used), see catalog.md
│   ├── assets.json     descriptions, owners, classifications, tags, terms, column notes, retention
│   ├── glossary.json   business glossary
│   └── quality.json    data-quality rules, see quality.md
├── history/
│   ├── backups/        automatic pre-migration backups of metadata.sqlite
│   └── catalog.lock    lock taken while catalog/ files are written
└── assets/
```

`metadata.sqlite` and `history/` describe this computer. The `.gitignore` that Source Control writes when it starts a repository keeps them out of Git. Everything else, including `catalog/`, is meant to be committed.

## Project database migrations

| Version | Adds |
| --- | --- |
| 1 | datasets, saved queries, query history |
| 2 | the catalogue inventory: `catalog_assets`, `catalog_drift` (schema changes), `catalog_scans` (when each source was last read); see ADR-0029 |
| 3 | `lineage_observed`: what notebooks were seen to read and write through the `hds` module (no SQL text); see ADR-0030 |
| 4 | data quality: `quality_runs`, `quality_results` (counts and words for each rule in each run, and the fingerprint of the rule that ran; never sample rows or SQL text), `quality_approvals` (the SHA-256 of each custom SQL query approved on this computer); see ADR-0031 |

Each migration takes a backup first (`history/backups/`) and has a test that upgrades a populated database of the previous version.

## Manifest

```json
{
  "format": "handuforge-project",
  "format_version": 1,
  "id": "6f0c…",
  "name": "Sales Analytics",
  "created_at": "2026-12-14T10:00:00Z",
  "updated_at": "2026-12-14T10:00:00Z",
  "created_with": "0.1.0"
}
```

- Written atomically (temp file + rename).
- A project with a newer `format_version` than the app understands is refused with a clear message rather than opened and risked.
- The format tag is `handuforge-project`. Projects created before the rename carry `handu-data-studio-project`; they are opened as before and keep that tag when saved, so versions released before the rename can still open them (ADR-0057). Any other tag is refused.
- Unknown fields are preserved by future versions (forward-compatible additions only within a major format version).

## Credentials

Projects never contain passwords. Connection profiles live in the application database (`app.sqlite`), not in projects, and store only a `CredentialRef` (`hds-<uuid>`). The reference resolves in the OS vault, or in the encrypted credential file, on the machine where it was created. Moving connections to another machine uses the connection export, which never contains a plain password (see `docs/architecture/connections.md`).

## Operations

| Operation | Behaviour |
| --- | --- |
| Create | Refuses to overwrite an existing path. |
| Open | Recreates missing standard folders; migrates `metadata.sqlite` with a backup first. |
| Save As | Copies the folder; the database is copied with SQLite's online backup API (WAL-safe). |
| Backup | Same as Save As into `<data dir>/backups/projects/<name>-<timestamp>.hdw`. |
| Integrity check | Missing folders, `PRAGMA integrity_check`, `foreign_key_check`, missing dataset source files. Reports only; never auto-repairs or deletes. |
