# ADR-0028: The background runtime: a separate `hds-runtime` process that leads through the same lease, a local socket with a token, connections opened only when allowed, and a systemd user unit on Linux

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

ADR-0026 runs schedules inside the app: they stop when the app closes, and runs missed meanwhile follow each trigger's missed-run policy at the next launch. ADR-0027 added event triggers to the same job service. The plan (D2, D3, D6) asks for:
- a background runtime process that owns the scheduler, the trigger engine, the queue and the workers while the UI is closed;
- local IPC with no TCP listener (a Unix socket, or a named pipe with an ACL on Windows), JSON-RPC 2.0 and a per-install token;
- OS service adapters (systemd, launchd, Windows) behind one interface, with a settings screen that shows the **actual** start mode.

ADR-0026 recorded the main obstacle. The activity host used the app's open connections and DuckDB sessions. A process without the app has neither, and "no connection is opened without the user" was a stated rule.

Constraints:
- **No new network path.** Runs reach only databases the user configured, under the same network policy and offline mode.
- **Secrets.** Passwords stay in the OS vault or the encrypted credential file and are never written elsewhere. The encrypted file needs a passphrase that only the app asks for.
- **Two processes, one history.** The app and the runtime both write `runtime.sqlite`. Before this change, opening the store marked every `running` run as interrupted, and starting the scheduler failed every `dispatched` request. With two live processes, each would have ended the other's runs.
- **Verifiable here.** The container runs Linux without a systemd user session. Windows and macOS cannot be built or run here.

## Decision

1. **One activity host, two sources of connections** (`hds_service::activities`):
   - `RunHost` carries out SQL, Copy and Run-recipe activities for both processes. It replaces the bridge's `AppHost`, which moves that logic out of the FFI crate.
   - A run's Local DuckDB session belongs to the host and closes with the run.
   - Connections come from a `Connections` trait:
     - **in the app**, the open sessions (`OpenSessions`), as before;
     - **in the runtime**, `UnattendedConnections`, described in point 4.

2. **The `hds-runtime` binary** (`crates/service`, package `hds-service`):
   - Commands: `hds-runtime run [--data-dir --log-dir --cache-dir]`, `status` and `stop`.
   - It hosts the same `JobService` against the same `runtime.sqlite`, as `runtime:<pid>:<random>`.
   - It logs to its own files (`hds-runtime.<date>.log`).
   - It stops cleanly on `shutdown`, SIGTERM or SIGINT: runs are cancelled with a 5-second grace, then the lease is released.
   - One runtime per data folder: it holds an OS file lock on `runtime/runtime.lock` and refuses to start if another holds it.
   - App-start triggers count **app** starts, which the app reports with `app_started`. Starts of the runtime are not counted (`set_counts_own_start(false)`).

3. **Leadership and deferral:**
   - The lease of ADR-0015 still decides who dispatches.
   - `JobService::set_defer(check)`: while the check returns true, the service does not lead. It gives the lease up as soon as no run of its own is in progress. With runs in progress, it stops renewing, so the lease lapses.
   - The app's check is "the runtime answers on its socket", cached for 2 s. While the runtime runs, the app is a client:
     - "Run now", trigger changes and finished debug runs poke the runtime;
     - cancellations of runs (or of a trigger's runs) the app does not host are forwarded;
     - removing a trigger cancels its runs there.
   - When the runtime stops, the app leads at its next step. If the runtime crashes, the app leads within the lease's 90 s.

4. **Connections without the app** (`hds_service::unattended`):
   - The runtime opens a saved connection only if the user allowed it for runs without the app.
     - The list is the preference `runtime.unattended_connections`, set per connection in Settings, Background runtime.
     - Deleting a connection removes it from the list.
   - It uses the profile's saved settings (read-only stays read-only). The password comes only from the **OS vault**.
     - A password in the encrypted credential file is refused, with a message saying so. The runtime never asks for or stores a passphrase.
   - The network policy and offline mode are read from the app's settings each time a connection opens.
   - Each run opens a connection on first use and closes it when the run ends.
   - The app's own scheduled runs still use only open sessions (ADR-0026 is unchanged in the app).

5. **Run hosts instead of "interrupted on open"** (runtime migration 4):
   - `pipeline_runs.host` records the process that carries out each run.
   - A host holds an OS lock on `hosts/<host>.lock` beside the database while its `RunStore` is open.
   - `RunStore::recover_orphans` marks `running` runs interrupted only when they have no host, or their host's lock is free (the process stopped or crashed). The OS releases the lock of a process that exits, however it exits.
   - `Ledger::fail_abandoned` fails only `dispatched` requests with no run in progress.
   - The leader repeats this recovery every minute, so the runs of a crashed runtime are closed within a minute or two.
   - A lock that cannot be checked counts as a live host: no run is marked interrupted on a guess.

6. **Local IPC** (`hds_service::ipc`):
   - JSON-RPC 2.0, one request per connection, one line each way, at most 64 KiB.
   - **Unix:** a socket at `<data>/runtime/hds-runtime.sock`, in a 0700 folder the runtime refuses if another user owns it; the socket is 0600.
   - Every request carries `params.token`. The runtime writes a new random token (256 bits from two UUIDv4s) to `runtime/token` (0600) at each start and compares tokens in constant time. Socket and token are removed on clean exit.
   - Methods: `status`, `poke`, `app_started`, `cancel_run`, `cancel_trigger_runs` and `shutdown`. There is no TCP listener.
   - **Windows:** not built. The runtime refuses to start there, the client reports "not available on this platform yet", and Settings says so. A named pipe with an ACL is the planned transport.

7. **Starting with the OS** (`hds_service::systemd`), Linux only in this slice:
   - A **systemd user unit**, `~/.config/systemd/user/hds-runtime.service`, with `Restart=on-failure`.
     - Its `ExecStart` names the binary and the app's three folders. They are quoted for systemd, with `%` and `$` doubled; paths with control characters are refused.
     - Installing writes the unit, then runs `systemctl --user daemon-reload` and `enable --now`.
     - Removing runs `disable --now` and deletes the file.
     - The first line marks a unit the app wrote. A unit without it is never replaced or removed.
   - The **reported mode** comes from systemd, not from what the app last did:
     - `at_login` when enabled;
     - `at_boot` when enabled and lingering is on (`loginctl show-user`);
     - `manual` when installed but not enabled;
     - `not_installed`.
     - If systemd cannot be asked, Settings shows the reason.
   - The app never turns lingering on (that needs an administrator). Nothing here needs elevated rights.
   - **macOS (launchd) and Windows (service or Task Scheduler) adapters are not built.** On macOS the runtime and socket compile and could be started by hand, but this is unverified.

8. **The program's location:** `HDS_RUNTIME_BIN`, or `hds-runtime` beside the app's executable or in its `lib` folder.
   - The installers do not ship it yet (Phase 10). Settings says "Not included in this build" and the install button stays off.

## Consequences

- With the runtime set up on Linux, schedules and event triggers run while the app is closed. File-arrival triggers keep watching, and upstream triggers follow runs from either process.
- A scheduled run behaves differently depending on who hosts it:
  - in the app, connection activities need the connection open;
  - in the runtime, they need it allowed, with an OS-vault password.
  The run's message says which applies.
- Two processes never end each other's live runs. A crash of either is still recorded as interrupted, and its requests as failed, by the next recovery.
- New dependency: `signal-hook` (Unix, for SIGTERM).
- `std::fs::File::lock`/`try_lock` require Rust 1.89, which is our MSRV.

## Not verified here

- A real systemd user session: the container has no user bus. The adapter was tested against a stand-in `systemctl` and `loginctl` that record and answer.
- Reading OS-vault passwords from a service started at login or with lingering, where the Secret Service may be locked. Tested with an in-memory vault, and against PostgreSQL with that vault.
- macOS and Windows: there is no adapter for either, and Windows has no IPC.
- Shipping `hds-runtime` in the Linux bundle or any installer.
