# `.hdw` project format (format version 1)

A project is a **folder** whose name ends in `.hdw`. Folders are diff-friendly, robust to partial corruption, and easy to back up or put under version control.

```
Sales Analytics.hdw/
├── project.json        manifest (format tag, format version, id, name, timestamps, app version)
├── metadata.sqlite     datasets, saved queries, query history (versioned migrations)
├── models/             data models (<id>.hdm.json; .history/ holds versions and deleted models), see data-modeler.md
├── diagrams/           diagram layouts, separate from models (Phase 5)
├── queries/            exported .sql files                 (Phase 4)
├── documentation/      generated documentation
├── history/
│   └── backups/        automatic pre-migration backups of metadata.sqlite
└── assets/
```

## Manifest

```json
{
  "format": "handu-data-studio-project",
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
