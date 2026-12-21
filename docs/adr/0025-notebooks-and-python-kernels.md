# ADR-0025: Notebooks: Jupyter kernels over our own ZeroMQ layer, offline pip environments, trust by code fingerprint, and an SDK over stdin

- **Status:** Accepted
- **Date:** 2026-12-19

## Context

Phase 4 asks for a Python and notebook studio. The plan's decisions:

- **D7:** a bundled CPython with uv-managed, offline environments.
- **D8:** real Jupyter `.ipynb` files and ipykernel kernels.
- **D9:** rich outputs, but never HTML or JavaScript.
- **D13:** imported code is untrusted until reviewed.
- **D14:** worker isolation and per-worker network enforcement.

Constraints:

- No network except user-configured databases and update checks.
- Nothing is downloaded at runtime.
- No secrets in logs.
- `unsafe_code = "deny"` across the workspace.
- User files are never deleted without confirmation.

What exists:

- the warehouse (ADR-0024);
- the project folder;
- the bridge's handle pattern.

What does not exist:

- the background runtime (Phase 6), which D14 assumes;
- installer packaging (Phase 10), which D7's bundled Python assumes.

Points to settle:

- how the app talks to kernels;
- where Python comes from before packaging exists;
- how environments stay offline;
- how trust is recorded;
- how notebook code reaches warehouses and parameters;
- what is honestly not built.

## Decision

1. **A new crate, `hds-kernel` (`crates/kernel`), speaks the Jupyter messaging protocol (v5.3) itself.**
   - It runs over the pure-Rust `zeromq` crate (tokio runtime, TCP transport only) and signs messages with HMAC-SHA256 (`hmac` + `sha2`).
   - Every incoming message's signature is checked in constant time. Unsigned or wrongly signed messages are dropped and counted.
   - We did not use `runtimelib`/`jupyter-protocol`: they pull in a large async stack and libzmq-style features we do not need. The wire layer is about 150 lines and is tested against a known HMAC vector.

2. **A kernel is `python -m ipykernel_launcher -f <connection file>` on 127.0.0.1 with five fresh ports.**
   - The connection file holds the HMAC key. It is written mode 0600 under `<data_dir>/kernels/` and removed when the kernel stops.
   - The kernel log is kept only if start-up fails, to explain the failure. It does not contain code.
   - The child process gets:
     - `JPY_PARENT_PID`, so the kernel exits with the app;
     - `IPYTHONDIR` set to the app's own folder, so a user's IPython profile and startup scripts are not run;
     - `PYTHONPATH` pointing at the SDK;
     - `PYTHONHOME` and `PYTHONSTARTUP` removed.
   - Shell and stdin sockets share one ZeroMQ identity, so `input()` requests reach the app.
   - Start-up races the handshake (a `kernel_info_request` answered, plus iopub seen) against the process exiting, with a 60-second limit.
   - Execution:
     - a running cell is watched for the process exiting;
     - a crash ends the cell with the exit status and marks the kernel stopped.
   - Control:
     - **interrupt** is the protocol's `interrupt_request` on the control channel;
     - **restart** is shutdown plus a fresh start;
     - **shutdown** asks first, waits 5 seconds, then kills;
     - **heartbeat** is a REQ ping on its own socket.

3. **Interrupting a kernel on Windows is not supported.**
   - ipykernel on Windows interrupts through a Win32 event handle inherited by the child. Creating it needs `unsafe` FFI, which the workspace denies.
   - The bridge refuses the request with a clear message, and the UI offers restart.
   - This is recorded in ISSUE_REGISTER.md.

4. **Python is never searched for on the system.** The interpreter is, in order:
   1. one the user chose in the Notebooks workspace (stored in app preferences);
   2. a bundled `<exe dir>/python/` (not shipped yet; see below);
   3. `HDS_PYTHON`, for development.

   Each candidate is probed with `python -I -c <script>`, which reads the version and the ipykernel, pyarrow and pandas versions from package metadata. Below Python 3.9 is refused. The UI says exactly what is missing.

5. **Environments are virtual environments under `<data_dir>/python-envs/<name>/`, managed with pip in offline mode.**
   - Creation: `python -I -m venv`, optionally with `--system-site-packages` so the base Python's ipykernel and pyarrow are visible.
   - Every pip call runs with:
     - `--no-index`;
     - `--only-binary :all:`, so no sdist builds and no build scripts;
     - `PIP_NO_INDEX=1`;
     - `PIP_CONFIG_FILE` set to the null device, so user pip configuration cannot add an index.
   - Inputs are wheel files, or a requirements file plus folders of wheels.
   - Export writes `pip list --local --format=freeze`.
   - Removing an environment moves it to `python-envs/.deleted/<name>-<stamp>`.

   **This deviates from D7, which names uv.** uv is not bundled yet. The offline guarantees are the same, and swapping the installer later does not change the folder layout or the UI.

6. **Notebooks are `.ipynb` files (nbformat 4) in the project's `notebooks/` folder.**
   - Cells:
     - Python cells are code cells.
     - SQL cells are code cells marked with `metadata.hds.language = "sql"`, so Jupyter still opens the file.
     - Markdown and raw cells keep their type.
   - The notebook's warehouse, environment and parameters live in `metadata.hds`.
   - Saving is atomic (temp file plus rename), with sorted keys and line-list sources, so Git diffs stay small. The editor autosaves after 800 ms.
   - Opening reads at most 64 MB.
   - Removing a notebook moves it to `notebooks/.history/`.

7. **Trust (D13) is a fingerprint of the code.**
   - `<data_dir>/trusted-notebooks.json` maps a notebook's canonical path to a SHA-256 over the type and source of its code and SQL cells.
   - Outputs and Markdown do not count, so running a notebook does not lose its trust.
   - Trust rules:
     - A notebook made in the app is trusted.
     - An import is not trusted, and gets a fresh name so it never takes over an existing notebook's trust.
     - Saving keeps trust only if the file being replaced was trusted, so editing outside the app and then saving in it does not trust it.
     - A damaged trust file trusts nothing.
   - Running a code or SQL cell checks the trust of the file on disk. The editor saves before every run, so what runs is what was checked.

8. **The `hds` Python SDK talks to the app through `input()`.**
   - A request is `input()` with a marker prompt (`\x1e[hds] ` plus JSON). The app answers it in the same execution and never shows it to the person.
   - This needs no extra socket, works in any kernel, and ends with the cell.
   - Data moves as Parquet in a per-kernel staging folder:
     - `hds.table` and `hds.sql` export from the warehouse into that folder;
     - `hds.write(df, name)` writes there, and the app loads the file in one warehouse transaction, then deletes it.
   - `hds.write` only accepts files in that kernel's staging folder.
   - Built: `hds.table`, `hds.sql`, `hds.write`, `hds.params`, `hds.output`.
   - Not built: `hds.connection`, `hds.secret` and `hds.emit` raise "not available yet". They need the credential broker and the background runtime.
     - *Update 2026-12-21:* `hds.emit` is built ([ADR-0054](0054-hds-emit-custom-events.md)).

9. **Outputs follow D9.**
   - Shown: streams, errors (with terminal colour codes removed), Table Schema data resources, PNG, Markdown and plain text.
   - Never shown or run: HTML, JavaScript and SVG. The UI says so instead.
   - Limits, so a runaway cell cannot exhaust memory: a stream keeps its last 1,000,000 characters with a note, and one cell keeps at most 8 MB of outputs.
   - SQL cells return at most 1,000 rows as a data resource.

## Not built (honest scope)

- **Bundled Python and the packaging spike (D7).** The Windows/macOS/Linux bundle and its size measurement are Phase 10 work. Until then the person chooses a Python.
- **Per-kernel resource limits and network enforcement (D14).** A kernel is the user's own process with their permissions, and Python can open sockets. The trust prompt says so. Enforcement needs the runtime's worker sandbox.
- **Headless runs with nbclient** and notebook pipeline activities (Phase 5/6).
- SQL cells on a database connection (only warehouses), a notebook outline, and duplicating environments.
- Windows interrupt (item 3).
- The Phase 4 exit (the brief's notebook scenarios against the bundled Python on all three OSes in CI). It is verified only on Linux with a system Python.

## Consequences

- Kernels work with any CPython 3.9+ that has ipykernel, and files stay interoperable with Jupyter.
- No network path is added: kernels use loopback sockets only. User code inside a kernel is not network-restricted until D14, and the trust prompt and the network policy document say so.
- The SDK channel rides on the protocol's `input_request`. A cell that redirects `input` (rare) breaks the SDK for that cell only.
- Windows users can restart a kernel but not interrupt it, until a safe way to create the event exists.
