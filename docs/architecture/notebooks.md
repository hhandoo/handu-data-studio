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
  trusted-notebooks.json      # canonical path → SHA-256 of the code cells
  python-envs/
    etl/                      # a virtual environment (python -m venv)
    .deleted/                 # removed environments, moved here
  python-sdk/hds/__init__.py  # the hds SDK, rewritten on each kernel start
  kernels/
    kernel-<id>.json          # connection file (mode 0600), removed at shutdown
    stage-<id>/               # Parquet staging for hds.table / hds.write
    ipython/                  # IPYTHONDIR, so user profiles are not loaded
```

## Python

Python is never searched for on the system. The first of these is used:

1. the interpreter chosen in the workspace (preference `python.interpreter`);
2. a bundled `<exe dir>/python/` (not shipped yet);
3. `HDS_PYTHON`, for development.

Each candidate is probed with `python -I`. The probe reports the version (3.9 or newer is required) and the ipykernel, pyarrow and pandas versions. The Python panel shows exactly what is missing.

Environments:

- are created with `venv`, optionally seeing the base Python's packages;
- get packages from wheel files, or from a requirements file plus folders of wheels;
- run pip with `--no-index --only-binary :all:` and no user pip configuration;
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
| `hds.connection`, `hds.secret`, `hds.emit` | Not built: raise `HdsError` |

When a project is open, each `hds.table`, `hds.sql` and `hds.write` call, and each SQL cell that succeeds, is recorded for lineage: the notebook, the table, read or write, and when (ADR-0030, [lineage.md](lineage.md)). For SQL, only the table and file names read from the text are kept, never the text. Code that reads or writes data in other ways is not seen; its inputs and outputs can be declared in the Catalogue's Lineage view.

## Trust

- A notebook made in the app is trusted.
- An imported notebook is not trusted until the person reads it and chooses **Trust…**. Until then its cells cannot run and its outputs are shown inert.
- Trust is a SHA-256 over the code and SQL cells. A change made outside the app needs trusting again. Saving in the app keeps trust only when the replaced file was trusted.

## Outputs

- Shown: streams, errors (without terminal colours), Table Schema tables (first 200 rows), PNG, Markdown and plain text.
- Never rendered: HTML, JavaScript and SVG. A note says so instead.
- Streams keep their last 1,000,000 characters, and a cell keeps at most 8 MB of outputs.

## Tests

- `crates/kernel`: unit tests (wire signing, outputs, nbformat, trust, SDK parsing, environment names).
- `crates/kernel/tests/kernel.rs`: real kernels covering state, errors, interrupt, a crash, the SDK round trip, a missing interpreter, and offline installs.
- `crates/bridge/tests/notebooks.rs`: trust, the SDK through the bridge, and SQL cells.
- `apps/desktop/test/notebook_test.dart`: the workspace against the fake engine.
- `integration_test/engine_e2e_test.dart`: one notebook run end to end with a real kernel.

The kernel, bridge and end-to-end tests need `HDS_TEST_PYTHON`: a Python with ipykernel, pyarrow and pandas. Without it they print a note and check nothing, so a green run without it proves nothing about kernels.
