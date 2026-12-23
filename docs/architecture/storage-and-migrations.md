# Storage and migrations

Both the application store (`app.sqlite`) and each project store (`metadata.sqlite`) use the same engine, `hds_metadata::migrate::open_and_migrate`.

## Algorithm

1. Open with `journal_mode=WAL`, `foreign_keys=ON`, `busy_timeout`.
2. Read `PRAGMA user_version`. If it is **newer** than the newest known migration, refuse to open (`NewerSchema`) — an older app must never touch a newer database.
3. If migrations are pending **and the database has user tables**, take an online backup to the backup directory first (`<name>-v<from>-<timestamp>.sqlite`). If the backup fails, nothing is migrated.
4. Apply all pending migrations in one `BEGIN IMMEDIATE` transaction, recording each in `schema_migrations(version, name, applied_at)` and bumping `user_version`.
5. Before commit, run `PRAGMA integrity_check` and `PRAGMA foreign_key_check`. Any failure rolls back; the error names the backup path.

The original file is never deleted or replaced. Rollback is SQLite's transaction rollback; the pre-migration backup is an additional safety net that the user can restore manually.

## Links inside a project folder

A project folder can come from someone else: a Git clone or pull recreates committed symbolic links on Linux and macOS, and a copied folder can hold Windows junctions. Every store that writes, moves or reads project files therefore goes through `hds_core::fs_guard`:

- Writes and moves (models, recipes, pipelines, notebooks, catalogue and quality files, `.history` snapshots and deleted files, the catalogue lock) create their folders one level at a time below the project folder and refuse a symbolic link or junction at any level instead of following it. The project folder itself may be a link: that is the person's own choice.
- A project whose `metadata.sqlite`, `history` or `history/backups` is a link is not opened, so a migration never changes another database or writes its backup outside the project.
- Project files are read only when they are regular files, opened without blocking and checked on the open handle, and at most a fixed size is read: a link to `/dev/zero`, a terminal device or a FIFO is refused at once. The Data Explorer applies the same rule to files it detects, pages as text, opens as workbooks or shows as images.
- A notebook or Python script that is itself a link, or lies in a linked folder of the project, is not opened, listed, trusted or run: trust is recorded for the file a link points to, but a kernel would start in the link's folder.

Such a link is reported as an error naming the linked path; the project's files are left as they are.

## Rules for writing migrations

- Append only. Never edit a released migration.
- Additive changes (new tables/columns with defaults) are preferred. Destructive transforms copy into a new table and keep the old one until a later release.
- Every migration has a test that upgrades a database populated with the previous schema and asserts data survives.

## Application upgrades

Application data lives outside the installation directory (see [overview.md](overview.md#storage)). Installers and AppImage replacement only touch the application binaries. On first start after an upgrade, migrations run with the backup-first procedure above; the status (`migration_summary`, `migration_backup`) is reported to the UI.
