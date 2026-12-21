# ADR-0035: The Notebook pipeline activity, driven by the engine's own kernel client

- **Status:** Accepted
- **Date:** 2026-12-20

## Context

Phases 4 and 5 call for notebooks run without the editor: a pipeline step that runs a notebook top to bottom, with parameters, on a schedule or a trigger (including remediation after a data-quality trigger, ADR-0032). D8 planned headless runs through `nbclient` (a small Python runner) with Papermill-style injection of a parameters cell.

Constraints:

- **Never automatically execute untrusted repository code.** A notebook can arrive by Git pull or import. The editor only runs notebooks the person trusted (D13, a fingerprint over code, SQL cells and parameters).
- **An unattended run must not do what nobody saved.** A scheduled recipe is pinned by its SHA-256 (HDS-083); a notebook needs the same.
- **No silent downloads.** `nbclient` and `papermill` are not in the base environment or the bundled SDK, and installing them would be a dependency fetch the app does not do.
- The engine already speaks the Jupyter protocol to `ipykernel` (`hds-kernel`), with signed messages on loopback.

## Decision

1. **A `notebook` activity** in the pipeline document: `{ "type": "notebook", "notebook": "notebooks/….ipynb", "parameters": {…}, "notebook_fingerprint": "…" }`. `parameters` and `notebook_fingerprint` are left out when empty. Validation accepts only a project-relative path under `notebooks/`, made of plain names, ending in `.ipynb` and outside `.history`.
2. **The engine runs it**, in `hds-service` (`notebook.rs`), shared by the app and the background runtime: it reads the notebook, checks trust, starts a fresh kernel in the notebook's environment (or the base interpreter), runs each non-empty code cell in order, and stops the kernel when the activity ends, however it ends. No `nbclient`, no injected cell: parameters reach the code through `hds.params()`, the notebook's own parameters with the activity's values over them, as in the editor.
3. **Trust and pinning.** The notebook must be trusted on this computer with its current fingerprint. Saving a schedule pins the fingerprint into the activity (`pin_inputs`), and a run refuses a notebook whose fingerprint changed since, even if it was trusted again, until the schedule is saved again.
4. **What the run keeps.** Cell outputs are not written back to the file and are not stored. The activity's output is `{cells, outputs}`, where `outputs` holds only the values passed to `hds.output()`, at most 64 KiB. A failed cell fails the activity with `cell N of <path> failed: <Error>: <message>`, one bounded line with terminal colours and control characters removed.
5. **Nobody to answer.** A cell that asks for typed input (`input()`) gets an empty answer, and the activity then fails and says to use a parameter.
6. **Cancelling and time-outs** shut the kernel down (not only interrupt it), so a cell stops on every platform, Windows included.
7. **Warehouses.** `hds.table`, `hds.sql` and `hds.write` go through the run's warehouses: lent by the app in the app, opened read-only by the background runtime (so `hds.write` fails there and says so). Staged files live in a private folder for the activity and are removed after it.
8. **Python in the background runtime** comes from the app's setting (`python.interpreter`), then a bundled interpreter next to the runtime binary, then `HDS_PYTHON` (development). The system is never searched.
9. **Lineage** draws a declared link from the notebook to the pipeline. What the notebook reads and writes stays observed under the notebook's own node, from the editor's runs.

## Consequences

- Remediation notebooks work: a data-quality trigger starts a pipeline whose Notebook activity fixes the data.
- Deviation from D8: no `nbclient` and no injected parameters cell. Notebooks written for Papermill (a cell tagged `parameters`) keep their default values unless they read `hds.params()`.
- A notebook needs ipykernel in its environment, as in the editor; without it the activity fails with the editor's message.
- Not built: per-kernel resource limits and network enforcement (D14), and a Python activity (a script without a notebook).

## Alternatives considered

- **`nbclient` through a Python runner:** needs packages the app does not ship, and duplicates a protocol client the engine already has.
- **Writing outputs back into the notebook:** changes a user file on every scheduled run and makes Git history noisy; refused.
- **Trusting by path only:** would let a pulled change run unattended; refused.
