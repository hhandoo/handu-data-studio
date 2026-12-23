# Network policy

## Permitted application-initiated traffic

1. Connections to database servers explicitly configured by the user.
2. Database operations explicitly initiated by the user.
3. Checking the official GitHub Releases API/page for updates.
4. Downloading an update after the user approves it.
5. Git sync the user starts (clone, fetch, pull, push) with an `https://` remote of a project under source control (ADR-0023), including signing in to GitHub for it with the device flow (ADR-0050, `https://github.com` only).

Nothing else. In particular: no telemetry, analytics, crash reporting, license checks, font/CDN fetches, or runtime downloads of database drivers or DuckDB extensions.

## Enforcement

`hds_core::network::NetworkPolicy` is the single gate:

```rust
pub enum NetworkPurpose { UserDatabaseConnection, UpdateCheck, UpdateDownload, GitSync }
policy.check(NetworkPurpose::UpdateCheck)?; // Err(CoreError::NetworkDisabled { .. })
```

| Setting | Blocks |
| --- | --- |
| `offline_mode` | UpdateCheck, UpdateDownload, GitSync — all traffic to services other than the user's own database servers |
| `update_checks_enabled = false` | UpdateCheck |
| `block_database_connections` | UserDatabaseConnection (user-initiated traffic; a separate switch so offline mode never silently breaks a session the user started) |

The updater calls `check` before every request; the HTTP client is constructed with `https_only(true)`. Download URLs must be HTTPS on `github.com`, `objects.githubusercontent.com` or `release-assets.githubusercontent.com`.

DuckDB connections disable extension auto-install and auto-load and lock their configuration; extension-management statements (`INSTALL`, `LOAD`, …) are rejected before execution. Tests verify that neither implicit nor explicit installs can reach the network, so SQL in the console cannot open connections.

## Warehouses

Warehouses (ADR-0024) never use the network:

- external tables and file loads accept local paths only, and addresses with a scheme (`https://`, `s3://`) are refused;
- DuckDB's extension autoinstall and autoload are off and the configuration is locked;
- `INSTALL` and `LOAD` are refused, and httpfs is not compiled in.

## Notebooks and Python

The app itself adds no network path for notebooks (ADR-0025):

- **Kernels use local channels only.** The app talks to a kernel over ZeroMQ with every message HMAC-signed with a per-kernel key: on Linux and macOS over Unix sockets in a private folder, on Windows over 127.0.0.1 ports that ipykernel binds itself.
- **Python packages are installed offline.** pip always runs with `--no-index`, `--only-binary :all:`, `PIP_NO_INDEX=1`, and `PIP_CONFIG_FILE` set to the null device. Inputs are wheel files and folders the person picks.
- **Nothing is downloaded,** and the app never looks for Python on the system: the person chooses an interpreter.

**Enforcement over user code (D14, ADR-0047):**

- In offline mode, or with **Block network access for Python** on, a kernel cannot create any internet socket (TCP, UDP, raw or other), so it can neither connect (not even to this machine) nor bind, listen or accept. This also holds for every program it starts.
- This is enforced on Linux 6.7 or later with Landlock and a seccomp filter applied before ipykernel starts. Where it cannot be enforced (older Linux, Windows, macOS), such a kernel is not started.
- Otherwise, code in a notebook runs with the person's own permissions and can open sockets like any program they run. The trust prompt for an imported notebook says so.
- Unix sockets stay open. One that leads to a proxy or container engine could still reach elsewhere.

## Verification (Scenario G)

`scripts/scenario_g.sh` (Linux) checks the policy against real traffic.

How it runs:
- It runs `crates/bridge/tests/scenario_g.rs` in a new network namespace that has only a loopback interface, with no proxy variables.
- `strace -f` records every `connect`, `sendto`, `sendmsg` and `sendmmsg` call of the app and of every process it starts.
- The test binary is built with the official release source, so the update check really tries GitHub.

What the test does:
- With offline mode on: start-up, a SQLite connection and SQL on it, analytics SQL, a data model, a warehouse and its queries.
- With `HDS_TEST_PYTHON`, also a notebook with pandas and pyarrow, and a Python script activity run by a schedule.
- Then: local Git commits, a push to a folder remote, the HTTPS remote and the update check (both refused), and the audit log.
- Then it turns offline mode off, with no internet, and checks that the update check fails by itself and the rest still works.

What the script checks:
- While offline mode is on, every destination must be a Unix socket, netlink, or loopback (the app's connection to its kernels).
- A connect the Python network block refused is listed apart: EPERM from the seccomp filter, which refuses every internet socket, or EACCES from Landlock, the second layer.
- Anything else fails the run.

## Git

libgit2 is built without TLS or SSH, so it cannot connect by itself. HTTPS remotes go through the app's own smart-HTTP transport (`hds_git::transport`), which:

- asks the policy for `GitSync` before every request;
- works only while a sync the person started is running;
- uses rustls with the OS certificate verifier, `https_only`;
- sends a token from the vault only to the host it was saved for.

`http://` and SSH remotes are refused. Remotes that are folders on this computer need no network and work offline. Before any push, the app shows what will be sent (commits, files, scanner findings) and waits for confirmation. Repository hooks never run.

## Proxies

The update client and the Git transport honour the standard `HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY` environment variables. TLS uses rustls with the operating system's certificate verifier, so enterprise root CAs installed in the OS trust store work.

## Rate limiting

GitHub API rate-limit responses (403/429 with `x-ratelimit-remaining: 0`) are reported as "rate limited — try again later" without retries in a loop. Automatic checks run at most once per configured interval (default 24 h).

## Schedules

Scheduled pipeline runs (ADR-0026) add no network path. They run inside the app, use only database connections the user has opened, and never open a connection or read a credential themselves. A scheduled SQL or Copy activity on a closed connection fails, naming the connection. Offline mode applies to them as to any other work.

The background runtime (ADR-0028) adds no network path and no listener. Its IPC is a Unix socket in the user's data folder (0600, token-checked); there is no TCP port. It opens a database connection only when the user allowed that connection for runs without the app, with its saved settings and a password from the OS vault. Each connect reads the network settings, so offline mode and "block database connections" apply as in the app. It never downloads anything.

Event triggers (ADR-0027) add no network path either. A file-arrival trigger lists the folder the user chose every few seconds through the operating system, and reads no file contents. If that folder is on a network share, the OS reaches the share, as for any file the user opens. Nothing is uploaded.
