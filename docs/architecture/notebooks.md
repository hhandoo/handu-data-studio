# Notebooks and Python (`hds-kernel`)

The Notebooks workspace (Ctrl+9, under Work) edits and runs Jupyter notebooks kept in the project.

- Kernel, environment, notebook-file, trust and SDK logic: the `hds-kernel` crate (`crates/kernel`).
- Bridge API: `crates/bridge/src/api/notebooks.rs`.
- UI: `apps/desktop/lib/src/notebooks/`.
- Decision record: [ADR-0025](../adr/0025-notebooks-and-python-kernels.md).

## Layout

```
<project>/notebooks/
  report.ipynb                # nbformat 4, sorted keys, sources as line lists
  .history/                   # removed notebooks, moved here, never erased

<data_dir>/
  trusted-notebooks.json      # canonical path → SHA-256 of the code cells, parameters, warehouse and environment
  python-envs/
    etl/                      # a virtual environment (python -m venv)
    .deleted/                 # removed environments, moved here
  python-sdk/hds/__init__.py  # the hds SDK, rewritten on each kernel start
  kernels/                    # mode 0700 on Unix; the kernel process starts here
    kernel-<id>.json          # connection file (mode 0600), removed at shutdown
    stage-<id>/               # Parquet staging for hds.table / hds.write (0700)
    ipython/                  # IPYTHONDIR, so user profiles are not loaded
      profile_default/startup/00-hds-workdir.py   # moves the kernel to the notebook folder
```

## Python

Python is never searched for on the system. The first of these is used:

1. the interpreter chosen in the workspace (preference `python.interpreter`);
2. the bundled `<exe dir>/python/`: Linux packages carry CPython 3.12 with ipykernel, pandas and pyarrow ([ADR-0051](../adr/0051-bundled-python-linux.md)); Windows and macOS builds do not yet;
3. `HDS_PYTHON`, for development.

Each candidate is probed with `python -I`. The probe reports the version (3.11 or newer is required; see below for why) and the ipykernel, pyarrow and pandas versions. The Python panel shows exactly what is missing.

Environments:

- are created with `venv`, optionally seeing the base Python's packages;
- get packages from wheel files, or from a requirements file plus folders of wheels;
- run pip with `--isolated --no-index --only-binary :all:`, no user pip configuration or `PIP_*` variables, and proxy variables pointing at a loopback port where nothing listens;
- accept a requirements file only if every line is a package name with extras, version specifiers, markers and `--hash` options: every other option (`-r`, `-c`, `-e`, `-f`, `--find-links`, `--index-url`, `--pre`…), wherever it is on the line, addresses, `name @ url`, `${VAR}` and paths are refused, and so is any name pip would read as a local archive file (one ending in `.whl`, `.zip`, `.tar`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tbz`, `.tar.xz`, `.txz`, `.tlz`, `.tar.lz` or `.tar.lzma`, after extras, markers and trailing dots). pip runs in an empty private temporary folder, never in the app's working folder, and is given absolute paths only. Lines are read the way pip reads them, and a file where pip and the check could disagree is refused: line breaks other than a newline (pip also breaks lines at `\r`, form feeds and other Unicode separators), other control characters, and comments continued with a trailing `\`. pip never reads the person's file: it gets a fresh file with only the checked lines (F17);
- export `pip list --local --format=freeze`.

## Cells and files

| Cell | Stored as | Runs in |
| --- | --- | --- |
| Python | code cell | the notebook's kernel |
| SQL | code cell with `metadata.hds.language = "sql"` | the notebook's warehouse, at most 1,000 rows |
| Text | markdown cell | not run |
| Raw | raw cell | not run |

- `metadata.hds` holds `warehouse`, `environment` and `parameters`.
- Saving is atomic (temporary file plus rename). The editor autosaves 800 ms after a change and before every run.
- Run All stops at the first failing cell.
- Shift+Enter runs a cell and selects the next; Ctrl+Enter runs it.

## Kernels

A kernel starts only for a trusted notebook. The Python process starts in the app's private `kernels/` folder with `PYTHONSAFEPATH=1`, so a file planted beside a notebook in a shared project (`ipykernel_launcher.py`, `json.py`) is never imported while Python and IPython start. The startup file then removes the start folder from `sys.path` and changes to the notebook's folder, so relative paths work. The folder is not added to `sys.path` (HDS-116): trust and schedule pins cover a notebook's cells, not the files beside it, so a module planted or changed there must not be importable, even by a library that imports an optional module such as pandas with `numexpr`. A notebook that imports its project's own modules adds the folder itself (`sys.path.append(os.getcwd())`) in a cell, where that line is reviewed with the rest of its code. Kernels need Python 3.11 or newer: on 3.9 and 3.10, which have no `PYTHONSAFEPATH`, a child interpreter started from that folder (multiprocessing, `%pip`, Spark workers) would search it first. The kernel's bootstrap checks the version, and that `PYTHONSAFEPATH` took effect, before it imports anything but `sys`; an older Python is refused with a message, both when it is chosen and when a kernel or scheduled run starts. Environments made earlier from an older Python are kept and listed with the reason they cannot run kernels.

Every message is signed with the connection file's key. On Linux and macOS the five kernel channels are Unix sockets (ZeroMQ `ipc`) in the app's private `kernels/` folder (0700), or in a new private temporary folder when that path is too long for a socket, so no other user of the computer can connect to them, read output or take a channel's place (F43, HDS-071; C80). ipykernel still listens on one loopback port of its own, for output of child processes made with `fork`: it only receives, and drops messages without the kernel's random token. On Windows the channels are loopback TCP ports that ipykernel binds itself and writes back to the connection file, so no port is free between being chosen and being bound; another account on the same Windows computer can still connect to them and read output messages (HDS-071 remains open there).

`Kernel::start` writes a connection file, starts `python -m ipykernel_launcher -f <file>`, connects the five channels on 127.0.0.1, and waits for a `kernel_info_reply` and iopub traffic, for at most 60 seconds. If the process exits first, the error shows the last lines of its log.

| Operation | How |
| --- | --- |
| Execute | `execute_request` on shell; outputs collected from iopub until the reply and an idle status. `input_request` on stdin is answered by the person, or by the app for SDK requests. The process is checked every 250 ms, so a crash ends the cell with its exit status. |
| Interrupt | `interrupt_request` on control (Linux and macOS). Refused on Windows; see ISSUE_REGISTER.md. |
| Restart | Shutdown, then a fresh start. Variables are lost; outputs stay. |
| Shutdown | `shutdown_request`, 5 seconds' grace, then kill. Also on project close, opening another notebook, changing the environment, and app exit (`JPY_PARENT_PID`). |

Every message is HMAC-SHA256 signed and verified in constant time. Messages that fail verification are dropped and counted.

## The `hds` SDK

Notebook code imports `hds`; it is on `PYTHONPATH`. Requests travel as `input()` calls with a marker prompt that the app answers and never shows. Data moves as Parquet through the kernel's staging folder.

| Call | Does |
| --- | --- |
| `hds.table(name, warehouse=None, limit=None)` | A warehouse table as a pandas DataFrame (or pyarrow Table) |
| `hds.sql(query, warehouse=None)` | One read-only query's result |
| `hds.write(df, name, warehouse=None, mode="replace")` | Loads a DataFrame into a warehouse table in one transaction (`replace` or `append`) |
| `hds.params()` | The notebook's parameters |
| `hds.output(**values)` | Records JSON values shown above the cells |
| `hds.spark(cores=None, memory=None)` | The kernel's local Spark session, started on first use (builds that include Spark; ADR-0053) |
| `hds.spark_table(name, warehouse=None, limit=None)` | A warehouse table as a Spark DataFrame |
| `hds.spark_sql(query, as_pandas=False)` | Spark SQL in that session |
| `hds.stop_spark()` | Stops the session |
| `hds.emit(event)` | Raises a custom event that schedules wait for (ADR-0054); returns its id |
| `hds.connection`, `hds.secret` | Not built: raise `HdsError` |

`hds.write` also takes a Spark DataFrame. A cell that starts with `%%spark_sql [rows]` runs as Spark SQL and shows up to `rows` rows (1,000 by default).

When a project is open, each `hds.table`, `hds.sql` and `hds.write` call, and each SQL cell that succeeds, is recorded for lineage: the notebook, the table, read or write, and when (ADR-0030, [lineage.md](lineage.md)). For SQL, only the table and file names read from the text are kept, never the text. Code that reads or writes data in other ways is not seen; its inputs and outputs can be declared in the Catalogue's Lineage view.

## Trust

- A notebook made in the app is trusted.
- An imported notebook is not trusted until the person reads it and chooses **Trust…**. Until then its cells cannot run and its outputs are shown inert.
- Trust is a SHA-256 over the code and SQL cells, the parameters (`metadata.hds.parameters`, which run as code), and the default warehouse and Python environment (`metadata.hds.warehouse`, `metadata.hds.environment`), which decide where trusted code reads and writes and what runs it (F27, F48). A change made outside the app needs trusting again. The **Trust…** prompt names the warehouse and environment. A notebook without a warehouse or environment has the same fingerprint as in earlier versions; one with them, trusted or pinned by an earlier version, needs trusting (and its schedule saving) once more.
- Saving in the app keeps trust only when the editor started from the trusted file it replaces: the file on disk is trusted, and the fingerprint the editor last opened or saved is that file's (F16). Content the editor still holds from an untrusted version (say, opened before a branch switch back to the trusted one) is saved untrusted, and needs **Trust…**.
- A notebook or script that is a symbolic link, or lies in a linked folder of the project, is never trusted, opened or run (see [storage-and-migrations.md](storage-and-migrations.md#links-inside-a-project-folder)).
- **Trust…** trusts the notebook as it was shown. If the file on disk changed since (a pull, another editor), trust is refused until the notebook is reopened and read again (HDS-085). Notebooks with parameters trusted by an earlier version need trusting once more.

## In pipelines

A pipeline's **Notebook** activity runs a trusted notebook cell by cell in a fresh kernel, in the app or the background runtime, without the editor ([pipelines.md](pipelines.md#notebook-activities), ADR-0035). It uses the trust above, pins the fingerprint when a schedule is saved, and never writes outputs back to the file.

## Outputs

- Shown: streams, errors (without terminal colours), Table Schema tables (first 200 rows), PNG, Markdown and plain text.
- Never rendered: HTML, JavaScript and SVG. A note says so instead.
- Streams keep their last 1,000,000 characters, and a cell keeps at most 8 MB of outputs.

## Tests

- `crates/kernel`: unit tests (wire signing, outputs, nbformat, trust, SDK parsing, environment names).
- `crates/kernel/tests/kernel.rs`: real kernels covering state, errors, interrupt, a crash, the SDK round trip, a missing interpreter, and offline installs.
- `crates/bridge/tests/notebooks.rs`: trust, the SDK through the bridge, and SQL cells.
- `crates/service/tests/notebook.rs`: the Notebook activity with a real kernel: parameters, warehouse reads and writes, read-only warehouses, trust, pinning, project paths, a failing cell, `input()`, and cancelling.
- `apps/desktop/test/notebook_test.dart`: the workspace against the fake engine.
- `integration_test/engine_e2e_test.dart`: one notebook run end to end with a real kernel.

The kernel, bridge and end-to-end tests need `HDS_TEST_PYTHON`: a Python with ipykernel, pyarrow and pandas. Without it they print a note and check nothing, so a green run without it proves nothing about kernels.

## Kernel limits

Decision record: [ADR-0040](../adr/0040-kernel-resource-limits.md). Notebooks > Python > Kernel limits sets the most memory (MiB) and processor time (seconds) a kernel may use; empty fields mean no limit. On Unix the kernel starts through a small bootstrap that sets both as hard `setrlimit` limits and then runs `ipykernel_launcher`; a limit that cannot be set stops the start. Past the memory limit allocations raise `MemoryError`; past the processor time the system stops the kernel. The limits apply to kernels started afterwards, including Notebook and Python script activities in the background runtime. Windows does not apply them yet, and the status line says so.

## Spark

Decision record: [ADR-0053](../adr/0053-bundled-spark-local-mode.md). Linux packages carry Eclipse Temurin JRE 17 and Apache Spark 4.2.1 next to the app (`jre`, `spark`), fetched and checked at packaging time by `scripts/package/bundle_spark.sh`.

`hds.spark()` starts Spark in `local[N]` mode with these settings:
- no web UI;
- the driver bound to 127.0.0.1;
- no package or jar downloads;
- scratch files in `<data folder>/spark`.

Warehouse tables reach Spark, and Spark results reach the warehouse, through the kernel's staged Parquet files.

Spark is refused in these cases:
- the build does not include it;
- Python is cut off from the network (offline mode): Spark's own processes talk over loopback ports;
- the kernel memory limit is below 2,048 MiB.

Under a memory limit, Spark's Java process is sized to fit the limit.

## Network access

Decision record: [ADR-0047](../adr/0047-python-network-block.md). In offline mode, or with **Block network access for Python** (the globe button in Notebooks > Python), kernels are cut off from the network:
- no internet socket of any kind (TCP, UDP, raw or other), so no connection, not even to this machine, and no port to bind, listen on or accept connections from (F28: `listen()` on a socket that was never bound picks a port itself, which a bind rule alone never sees);
- the same for every program a kernel starts.

The bootstrap applies Landlock (TCP connect and bind, no port allowed) and a seccomp filter (only Unix and netlink sockets can be created) before ipykernel starts (Linux 6.7 or later). The kernel's own channels are Unix sockets, so it needs no port; ipykernel's pipe for output of forked child processes cannot be opened, so that output is not shown. Where that cannot be done, the kernel is not started, and the status line explains why. The `hds` SDK, the app's own connection to the kernel, and Unix sockets keep working.
