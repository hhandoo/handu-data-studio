# ADR-0048: Custom Python data-quality rules run `check(df)` in a fresh kernel

- **Status:** Accepted
- **Date:** 2026-12-21

## Context

Phase 9 lists custom Python rules next to custom SQL (ADR-0031). Some checks are easier in pandas than in SQL, for example cross-column logic, text parsing, or a library's validator. A rule's code lives in the project's `quality/` folder, so a pull can change it. Code that runs must therefore be approved on this computer, as custom SQL is.

## Decision

1. **A new check kind, `custom_python`,** with `code` that defines `check(df)`:
   - `df` is the whole table as a pandas DataFrame.
   - The function returns one of:
     - the rows that break the rule (a DataFrame);
     - a True/False Series, True where a row breaks it;
     - a count.
   - Other return values (`None`, `True`/`False`, text) are an error with a message.
2. **Warehouse tables only.** The table is read through the `hds` SDK (`hds.table`). Connection tables are refused when the rule is saved, because a kernel cannot borrow the app's database sessions.
3. **It counts rows:**
   - `checked` is the number of rows in the table, and `failed` is what `check(df)` found.
   - Both thresholds apply, including a share of rows, unlike custom SQL.
   - Up to 20 rows (50 columns, values cut at 200 characters) come back as the sample.
   - The sample is masked like custom SQL: every value is hidden when the table has anything flagged as sensitive.
4. **It runs only as approved here.**
   - Saving a rule in the app approves its code. Code that arrives another way, such as a pull, is skipped until **Review and Approve…** shows it and someone approves it.
   - The approval is the same per-computer HMAC as custom SQL (`quality_approvals`), now over the code.
5. **Where it runs:** a fresh kernel of the Python set up in Notebooks > Python, stopped afterwards. It runs with the kernel limits (ADR-0040) and the network block (ADR-0047).
   - The code runs as three cells: reading the table, the rule's code, and evaluating `check(df)`. An error names the cell it came from.
   - The result comes back through `hds.output`.
   - Stop in the Quality view and pipeline cancellation stop the kernel at once.
   - This applies in the Catalogue's Quality view, in Data quality pipeline activities, and in the background runtime.
6. Hosts without Python say so. The rule then shows as an error with the reason, as a closed connection does.

## Consequences

- Python rules read the whole table into memory: large tables need a kernel memory limit high enough, or a SQL rule instead.
- A rule's code runs with the person's permissions inside the kernel. Approval, kernel limits and the network block are the controls; there is no further sandbox.
- Tests:
  - `crates/governance/tests/quality.rs`: the approval and counting logic, with a stand-in kernel;
  - `crates/service/tests/notebook.rs`: every return type and error, with a real kernel;
  - `crates/bridge/tests/quality_python.rs`: the app path end to end;
  - `apps/desktop/test/quality_test.dart`: the dialog and re-approval.
