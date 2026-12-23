# Data Modeler

Design tables and relationships, check them, generate DDL, and import a schema from a connected database. The decision record is [ADR-0014](../adr/0014-data-modeler.md).

## Pieces

| Layer | Where | Role |
| --- | --- | --- |
| Engine | `crates/modeler` (`hds-modeler`) | Document format, validation, DDL per dialect, reverse engineering, suggestions, M:N resolution, auto layout, model files |
| Bridge | `crates/bridge/src/api/modeler.rs` | JSON in, JSON or DTOs out. The models folder is the open project's `models/` |
| App | `apps/desktop/lib/src/modeler/` | `ModelDoc` (Dart mirror), `ModelerController` (selection, undo/redo, autosave, debounced validation), canvas, inspector, dialogs |

## Model document (`models/<id>.hdm.json`, format version 1)

```json
{
  "format_version": 1,
  "id": "m3f2a…",
  "name": "Shop",
  "description": "",
  "kind": "physical",
  "dialect": "postgres",
  "entities": [
    {
      "id": "e1", "name": "customers", "schema": "public", "role": "dimension", "description": "",
      "position": { "x": 32.0, "y": 32.0 },
      "columns": [
        { "id": "e1c1", "name": "id", "data_type": "bigint", "nullable": false, "primary_key": true,
          "unique": false, "default_value": null, "expression": null, "description": "" }
      ]
    }
  ],
  "relationships": [
    { "id": "r1", "name": "", "parent": "e1", "child": "e2", "cardinality": "one_to_many",
      "columns": [ { "parent": "e1c1", "child": "e2c2" } ], "on_delete": "cascade" }
  ]
}
```

- A relationship's **parent** is the referenced ("one") side. The **child** holds the foreign key.
- Many-to-many relationships have no column pairs. They are allowed in logical models and must be resolved into a bridge table before DDL can be generated. Resolving creates a `<parent>_<child>` table with role `bridge`, a composite primary key, and two one-to-many relationships with `ON DELETE CASCADE`.
- `kind` is `logical` or `physical`. `role` is `table`, `fact`, `dimension` or `bridge`.
- Column types are portable names (`integer`, `bigint`, `smallint`, `decimal(p,s)`, `real`, `double`, `varchar(n)`, `char(n)`, `text`, `boolean`, `date`, `time`, `timestamp`, `timestamptz`, `uuid`, `json`, `blob`). Each dialect spells them its own way, see `crates/modeler/src/types.rs`. Any other type is passed through after a syntax check: letters, digits, underscores and spaces with optional numeric arguments, and none of the words that start a clause of a column definition (`USING`, `DEFAULT`, `NOT`, `NULL`, `PRIMARY`, `KEY`, `REFERENCES`, `COLLATE`, …), so a type cannot carry SQL such as DuckDB's `ALTER COLUMN … TYPE … USING other_column`.
- Defaults and calculated-column expressions are pasted into DDL as written, so they must be one expression: no `;`, comments, backslashes, `$`, `E'…'`, comma outside parentheses, or unbalanced `[…]`, and every quote and quoted name must be closed as each of DuckDB, PostgreSQL, MySQL and SQLite reads it (SQLite reads `[x` as the start of a name that would run into the next column's definition).

History lives in `models/.history/<id>/`. It holds "save version" snapshots, each named by a timestamp and carrying its label, and deleted models. Restoring a version loads it into the editor as an undoable edit.

## Validation codes

Errors block DDL:
- `duplicate_id`, `invalid_name`, `duplicate_table`, `no_columns`, `duplicate_column`, `invalid_type`;
- `invalid_default`, `invalid_expression`, `calculated_key`, `calculated_default`;
- `dangling_relationship`, `unresolved_many_to_many` (physical models), `no_join_columns`, `calculated_foreign_key`, `parent_not_key`;
- `foreign_key_cycle` and `duckdb_on_delete` (DuckDB only: its foreign keys support neither cycles nor `ON DELETE CASCADE`/`SET NULL`).

Warnings: `no_primary_key`, `nullable_key`, `type_mismatch`.

## DDL

- Tables are created parents first.
- On PostgreSQL and MySQL, foreign keys that form a cycle are added afterwards with `ALTER TABLE … ADD CONSTRAINT`. SQLite keeps them inline, since it checks keys only on writes. DuckDB refuses cycles, because it cannot add foreign keys later.
- Calculated columns use `GENERATED ALWAYS AS (…) STORED`, or `VIRTUAL` on DuckDB.
- One-to-one relationships make the child's foreign key `UNIQUE`.
- Generated scripts only create. Applying one runs it through `executeOnConnection` on an open, non-read-only connection after a confirmation that names the target. If a table already exists, the script stops with that database's error. To change existing tables, use **Compare with database** (below).

## Diff-to-ALTER (Compare with database)

`hds_modeler::diff(model, live, options)` compares the model with a model reverse-engineered from the connection (bridge: `diff_model_with_connection`; the dialects must match) and returns a `MigrationPlan`:
- `steps`: one statement each, with a summary and a `destructive` flag. The flag is set for dropped tables and columns, and for type changes to another family or a smaller length or precision.
- `manual`: differences that are not turned into SQL, each with its reason.

Matching and comparison:
- Tables match by schema and name, columns by name, both ignoring case. A rename therefore shows as a drop plus an add, and the summary says so.
- Types are compared after folding aliases (`int4`/`integer`, `character varying`/`varchar`, …) and ignoring integer display widths.
- Defaults are compared without casts, quotes or outer parentheses, and numerically where both sides are numbers. Sequence and auto-increment defaults count as no default.

Step order:
1. drop foreign keys;
2. add, drop and alter columns;
3. create tables;
4. add foreign keys;
5. drop tables, only when asked ("Also drop tables that are not in the model"; never after a truncated import).

Per dialect:
- PostgreSQL and DuckDB use `ALTER COLUMN … TYPE / SET|DROP DEFAULT / SET|DROP NOT NULL`. PostgreSQL adds `USING col::type`.
- MySQL restates the whole column with `MODIFY COLUMN`.
- SQLite changes are left in `manual`, since it can only add and drop plain columns without rebuilding the table. Adding foreign keys to existing SQLite and DuckDB tables is left in `manual` too.
- DuckDB refuses `ALTER TABLE` on a table that other tables' foreign keys refer to, so those changes go to `manual`.

Never automated, so always reported in `manual`:
- primary-key changes;
- `NOT NULL` columns added without a default;
- key columns added to existing tables;
- calculated columns added to existing tables.

A type change may lose data (and is marked so) when the family changes, or within a family when the new type is smaller: fewer integer bytes or a change of sign (`bigint` → `integer`), `double` → `real`, `timestamp` → `date` or `timestamptz` → `timestamp`, fewer digits before or after the decimal point, or a shorter length (MySQL's `VARCHAR` without a length is 255, its `DECIMAL` is `DECIMAL(10,0)`; DuckDB's is `DECIMAL(18,3)`). Only `date` → `timestamp`, `date`/`timestamp` → `timestamptz` (not on MySQL, whose `TIMESTAMP` holds 1970–2038 only) and larger sizes count as safe.

The UI shows the plan, marks steps that may lose data, and offers to copy the script. It runs the steps on the chosen non-read-only connection only after a confirmation that counts the risky statements and recommends a backup. A failure stops the script, and the statements already run stay applied.

## Reverse engineering

`reverse_engineer(conn, database, schema, …)` reads tables (up to 500; the rest are reported as `truncated`), columns, primary keys, unique constraints and foreign keys through the `Connector` trait.
- Foreign keys whose table is outside the import are listed as `unresolved_foreign_keys`.
- `ON DELETE` rules are imported from SQLite (`pragma_foreign_key_list`) and PostgreSQL (`pg_get_constraintdef`). The MySQL connector does not report them yet, so they import as "no action".
- The result is laid out automatically: parents left of children, snapped to a 16 px grid.

## Canvas

- Pan and zoom (20–250%), fit to screen, and a minimap that you click or drag to move the view. These come from `DiagramCanvas` in `design_system`, which the pipeline editor also uses (ADR-0052).
- Find highlights matching tables or columns; Enter jumps to the first match.
- Tables are dragged and snapped to a 16 px grid; dragging moves the whole selection. Within 6 px of lining up with another table (left, centre or right; top, centre or bottom), the selection is pulled into line and a dashed accent guide shows the alignment. An aligned axis keeps its alignment on drop; the other axis snaps to the grid (`alignment.dart`).
- Shift-click adds to the selection. Shortcuts: Ctrl/Cmd+A, Delete/Backspace, Esc, Ctrl/Cmd+Z, Ctrl+Shift+Z or Ctrl+Y, Ctrl/Cmd+S (save now).
- Double-click the canvas to add a table. Click a line to select its relationship.
- Relationship lines are horizontal and vertical segments that leave and enter cards on the side of the key column. `relationshipRoute` tries both sides of each card, with one vertical channel (a Z) or one horizontal channel (a detour) placed in the gap or beside nearby cards. It keeps the shortest route that passes no card (12 px clearance), and adds a cost per bend. Lines may cross each other. Only cards near the two ends are considered. In a debug build, 500 relationships among 500 tables route in about 90 ms.
- **Add table** puts the new card in the nearest free space (`freeSpot`). Double-click adds it where you click.
- Crow's-foot notation: two bars mark the "one" end and a crow's foot the "many" end. Unresolved many-to-many lines are drawn in the warning colour.
- Card sizes match `hds_modeler::layout` (`CardMetrics` in Dart), so engine layout and canvas agree.

## Tests

- `cargo test -p hds-modeler`: unit tests per module, plus two integration tests:
  - `tests/round_trip.rs` reverse-engineers a SQLite schema, edits it, generates DDL, applies it to a new database, reverse-engineers that again and compares;
  - `tests/migrate.rs` creates a schema with rows, reverse-engineers it, edits the model, applies the migration plan, reverse-engineers again and checks that a second diff finds nothing left and the rows survived. It runs on SQLite and DuckDB, and on PostgreSQL and MySQL/MariaDB when `HDS_TEST_PG` / `HDS_TEST_MYSQL` are set.
- `apps/desktop/test/modeler_test.dart`: document round trip, routing and hit-testing, and the controller and UI flows against `FakeEngine`.
- `integration_test/engine_e2e_test.dart` ("Data Modeler…"): the same flows through the real engine and SQLite.
