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
- Column types are portable names (`integer`, `bigint`, `smallint`, `decimal(p,s)`, `real`, `double`, `varchar(n)`, `char(n)`, `text`, `boolean`, `date`, `time`, `timestamp`, `timestamptz`, `uuid`, `json`, `blob`). Each dialect spells them its own way, see `crates/modeler/src/types.rs`. Any other type is passed through after a syntax check.

History lives in `models/.history/<id>/`. It holds "save version" snapshots, each named by a timestamp and carrying its label, and deleted models. Restoring a version loads it into the editor as an undoable edit.

## Validation codes

Errors block DDL:
- `duplicate_id`, `invalid_name`, `duplicate_table`, `no_columns`, `duplicate_column`, `invalid_type`;
- `invalid_default`, `invalid_expression`, `calculated_key`, `calculated_default`;
- `dangling_relationship`, `unresolved_many_to_many` (physical models), `no_join_columns`, `calculated_foreign_key`, `parent_not_key`;
- `foreign_key_cycle` (DuckDB only).

Warnings: `no_primary_key`, `nullable_key`, `type_mismatch`.

## DDL

- Tables are created parents first.
- On PostgreSQL and MySQL, foreign keys that form a cycle are added afterwards with `ALTER TABLE … ADD CONSTRAINT`. SQLite keeps them inline, since it checks keys only on writes. DuckDB refuses cycles, because it cannot add foreign keys later.
- Calculated columns use `GENERATED ALWAYS AS (…) STORED`, or `VIRTUAL` on DuckDB.
- One-to-one relationships make the child's foreign key `UNIQUE`.
- Scripts only create. Applying one runs it through `executeOnConnection` on an open, non-read-only connection after a confirmation that names the target. If a table already exists, the script stops with that database's error.

## Reverse engineering

`reverse_engineer(conn, database, schema, …)` reads tables (up to 500; the rest are reported as `truncated`), columns, primary keys, unique constraints and foreign keys through the `Connector` trait.
- Foreign keys whose table is outside the import are listed as `unresolved_foreign_keys`.
- `ON DELETE` rules are imported from SQLite (`pragma_foreign_key_list`) and PostgreSQL (`pg_get_constraintdef`). The MySQL connector does not report them yet, so they import as "no action".
- The result is laid out automatically: parents left of children, snapped to a 16 px grid.

## Canvas

- Pan and zoom (`InteractiveViewer`, 20–250%), fit to screen, and a minimap that you click or drag to move the view.
- Find highlights matching tables or columns; Enter jumps to the first match.
- Tables are dragged and snapped to a 16 px grid; dragging moves the whole selection.
- Shift-click adds to the selection. Shortcuts: Ctrl/Cmd+A, Delete/Backspace, Esc, Ctrl/Cmd+Z, Ctrl+Shift+Z or Ctrl+Y, Ctrl/Cmd+S (save now).
- Double-click the canvas to add a table. Click a line to select its relationship.
- Relationship lines are horizontal and vertical segments that leave and enter cards on the side of the key column. `relationshipRoute` tries both sides of each card, with one vertical channel (a Z) or one horizontal channel (a detour) placed in the gap or beside nearby cards. It keeps the shortest route that passes no card (12 px clearance), and adds a cost per bend. Lines may cross each other. Only cards near the two ends are considered. In a debug build, 500 relationships among 500 tables route in about 90 ms.
- **Add table** puts the new card in the nearest free space (`freeSpot`). Double-click adds it where you click.
- Crow's-foot notation: two bars mark the "one" end and a crow's foot the "many" end. Unresolved many-to-many lines are drawn in the warning colour.
- Card sizes match `hds_modeler::layout` (`CardMetrics` in Dart), so engine layout and canvas agree.

## Tests

- `cargo test -p hds-modeler`: unit tests per module, plus `tests/round_trip.rs`. That test reverse-engineers a SQLite schema, edits it, generates DDL, applies it to a new database, reverse-engineers that again and compares.
- `apps/desktop/test/modeler_test.dart`: document round trip, routing and hit-testing, and the controller and UI flows against `FakeEngine`.
- `integration_test/engine_e2e_test.dart` ("Data Modeler…"): the same flows through the real engine and SQLite.
