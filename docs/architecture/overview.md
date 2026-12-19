# Architecture overview

handu Data Studio is a single-process desktop application: a Flutter UI on top of a Rust engine loaded as a native library through `flutter_rust_bridge`. There is no server component.

```
┌──────────────────────────────── Flutter (apps/desktop) ────────────────────────────────┐
│ Widgets (render only)                                                                  │
│   Shell (sidebar, Messages panel, status bar) · HomePage · ExplorerPage ·             │
│   ConnectionsPage · SettingsPage · UpdateDialog                                        │
│        ▲ ChangeNotifier state                                                          │
│ Controllers: AppController (+ NotificationCentre, LayoutPrefs) · ExplorerController    │
│   (+ tab models) · ConnectionsController · UpdateController                            │
│        ▲ abstract interface Engine   (FakeEngine in tests)                             │
│ BridgeEngine → generated FRB bindings (lib/src/rust)                                    │
└───────────────────────────────────────────▲────────────────────────────────────────────┘
                                            │ FFI (flutter_rust_bridge 2.13, DTOs only)
┌───────────────────────────────── Rust (crates/*) ─────────────────────────────────────┐
│ hds_bridge   API surface + AppState (handles, cancellation, session state)           │
│   ├─ hds-core          identity, AppPaths, logging, NetworkPolicy                      │
│   ├─ hds-metadata      SQLite app store, backup-first migration engine                 │
│   ├─ hds-project       .hdw project format (manifest + metadata.sqlite + folders)      │
│   ├─ hds-file-engine   detection, DuckDB (CSV/TSV/Parquet/JSON, SQLite/DuckDB files),  │
│   │                    calamine (Excel), text paging, SQL helpers                      │
│   ├─ hds-connectors    PostgreSQL, MySQL/MariaDB, SQLite, DuckDB drivers; profiles     │
│   ├─ hds-credentials   OS vault (Keychain / WinCred / Secret Service), encrypted file  │
│   └─ hds-updater       GitHub Releases discovery, signed manifest, verified download,  │
│                        install planning                                                │
└───────────────────────────────────────────────────────────────────────────────────────┘
```

## Layering rules

1. **Widgets contain no business logic.** They read controller state and call controller methods.
2. **Controllers talk to `Engine`**, an interface. `BridgeEngine` adapts generated bindings; tests use an in-memory fake. This keeps the FFI boundary in one file.
3. **The bridge crate is thin.** `crates/bridge/src/api/*` converts between DTOs and domain types, manages handles and cancellation, and records history. Domain logic lives in the domain crates, which have no Flutter knowledge and are tested on their own.
4. **Every network path** goes through `hds_core::NetworkPolicy::check(purpose)`. Purposes are a closed enum: `UserDatabaseConnection`, `UpdateCheck`, `UpdateDownload`.
5. **Large data is never materialized.** The grid asks for pages; the engine answers with `LIMIT/OFFSET` queries over a DuckDB view or a calamine sheet range. SQL results are capped by a user-visible row limit.

## Storage

| Data | Location | Format |
| --- | --- | --- |
| Preferences (including the window layout and the open-tab list), recent projects, update state, connection profiles | `<data dir>/data/app.sqlite` | SQLite, versioned migrations |
| Saved passwords | OS credential vault, or `<data dir>/data/credentials.vault.json` (encrypted) | see [security.md](security.md) |
| Logs (local only) | `<data dir>/logs` | daily rolling JSON, 14 files kept |
| Downloaded updates | `<cache dir>/updates` | verified artifacts |
| App DB backups | `<data dir>/backups` | SQLite online backups |
| Projects | user-chosen folder `*.hdw` | see [project-format.md](project-format.md) |

The data directory is the OS-standard application data directory (`directories::ProjectDirs` for `com / Handu Corporation / handu Data Studio`), or `getApplicationSupportDirectory()` on mobile. `HDS_DATA_DIR` overrides it for development and tests. It is never inside the installation directory, so upgrades and reinstalls leave it untouched.

## Concurrency

- FRB runs each non-`sync` API call on a worker thread pool. `#[frb(sync)]` calls run on the UI isolate and must be trivially cheap; `app_info` computes the DuckDB version once per process for this reason (HDS-002).
- Each open dataset owns a DuckDB connection behind a mutex plus an `InterruptHandle`, so `cancel_dataset_work` interrupts its queries, profiles and exports from another thread.
- Each SQL console owns its own in-memory DuckDB session and interrupt handle, keyed by the console id (`AppState::sql_sessions`). Cancelling or closing one console never affects another, and objects created in one console are not visible in others.
- Open database connections are checked on a timer by `ConnectionsController`; a tick is skipped while the previous check is still running, and a second Connect for a connection that is already connecting is ignored (HDS-024).
- Update downloads stream progress through a `StreamSink` and observe an atomic cancel flag.

## Related documents

- [data-explorer.md](data-explorer.md) · [connections.md](connections.md) · [project-format.md](project-format.md) · [storage-and-migrations.md](storage-and-migrations.md)
- [network-policy.md](network-policy.md) · [updater.md](updater.md) · [security.md](security.md)
- [Architecture decision records](../adr/README.md)
