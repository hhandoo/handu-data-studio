# Architecture overview

handu Data Studio is a single-process desktop application: a Flutter UI on top of a Rust engine loaded as a native library through `flutter_rust_bridge`. There is no server component.

```
┌──────────────────────────────── Flutter (apps/desktop) ────────────────────────────────┐
│ Widgets (render only)                                                                  │
│   Shell · HomePage · ExplorerPage · SettingsPage · UpdateDialog                        │
│        ▲ ChangeNotifier state                                                          │
│ Controllers: AppController · ExplorerController (+ tab models) · UpdateController      │
│        ▲ abstract interface Engine   (FakeEngine in tests)                             │
│ BridgeEngine → generated FRB bindings (lib/src/rust)                                    │
└───────────────────────────────────────────▲────────────────────────────────────────────┘
                                            │ FFI (flutter_rust_bridge 2.13, DTOs only)
┌───────────────────────────────── Rust (crates/*) ─────────────────────────────────────┐
│ hds_bridge   API surface + AppState (handles, cancellation, session state)           │
│   ├─ hds-core          identity, AppPaths, logging, NetworkPolicy                      │
│   ├─ hds-metadata      SQLite app store, backup-first migration engine                 │
│   ├─ hds-project       .hdw project format (manifest + project.sqlite + folders)       │
│   ├─ hds-file-engine   detection, DuckDB (CSV/TSV/Parquet/JSON), calamine (Excel),     │
│   │                    text paging, SQL helpers                                        │
│   ├─ hds-credentials   OS vault abstraction (Keychain / WinCred / Secret Service)      │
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
| Preferences, recent projects, update state | `<data dir>/data/app.sqlite` | SQLite, versioned migrations |
| Logs (local only) | `<data dir>/logs` | daily rolling JSON, 14 files kept |
| Downloaded updates | `<cache dir>/updates` | verified artifacts |
| App DB backups | `<data dir>/backups` | SQLite online backups |
| Projects | user-chosen folder `*.hdw` | see [project-format.md](project-format.md) |

The data directory is the OS-standard application data directory (`directories::ProjectDirs` for `com / Handu Corporation / handu Data Studio`), or `getApplicationSupportDirectory()` on mobile. `HDS_DATA_DIR` overrides it for development and tests. It is never inside the installation directory, so upgrades and reinstalls leave it untouched.

## Concurrency

- FRB runs each non-`sync` API call on a worker thread pool; the UI isolate never blocks.
- Each open dataset owns a DuckDB connection behind a mutex plus an `InterruptHandle`, so `cancel_dataset_work` and `cancel_sql` interrupt running queries from another thread.
- Update downloads stream progress through a `StreamSink` and observe an atomic cancel flag.

## Related documents

- [data-explorer.md](data-explorer.md) · [project-format.md](project-format.md) · [storage-and-migrations.md](storage-and-migrations.md)
- [network-policy.md](network-policy.md) · [updater.md](updater.md) · [security.md](security.md)
- [Architecture decision records](../adr/README.md)
