# Data catalogue (`hds-governance`)

The Catalogue workspace (under Governance in the navigation, or "Go to Catalogue" in the command palette) lists the data assets of the open project: what they are, who owns them, how sensitive they are, and how their columns changed.

- Engine: the `hds-governance` crate (`crates/governance`), module `catalog`.
- Bridge API: `crates/bridge/src/api/catalog.rs`.
- UI: `apps/desktop/lib/src/catalog/`.
- Decision record: [ADR-0029](../adr/0029-data-catalogue.md).
- The Lineage tab, and the `upstream` and `downstream` lists people declare on an asset: [lineage.md](lineage.md) (ADR-0030).
- The Quality tab, its rules in `catalog/quality.json`, and how sensitive-data flags hide failing values: [quality.md](quality.md) (ADR-0031).

## Two stores

| | Notes (what people say) | Inventory (what this computer found) |
| --- | --- | --- |
| Where | `<project>/catalog/assets.json`, `<project>/catalog/glossary.json` | `<project>/metadata.sqlite`: `catalog_assets`, `catalog_drift`, `catalog_scans` |
| Shared | Yes: committed with the project | No: kept out of Git, rebuilt by reading the sources |
| Written by | Save in the asset's details; the glossary | Refresh; Read a Connection; Mark Reviewed; Forget |
| Kept when an asset disappears | Yes | Marked missing; removed only by Forget |

The search list joins both. An asset with notes that this computer has not found is listed as **Notes only**.

## Asset keys

| Asset | Key | Read by |
| --- | --- | --- |
| Warehouse table, view or external table | `warehouse:<warehouse>/<schema>/<object>` | Refresh |
| Database table or view | `connection:<connection name>/<database>/<schema>/<object>` (empty schema for SQLite) | Read a Connection |
| Dataset file | `file:<path>`, relative to the project folder when inside it | Refresh |
| Pipeline | `pipeline:<id>` | Refresh |
| Data Preparation recipe | `recipe:<id>` | Refresh |
| Notebook | `notebook:<path in the project>` | Refresh |
| Table designed in the Data Modeler | `model:<model id>/<schema.table or table>` | Refresh |

`%` and `/` inside a segment are written `%25` and `%2F`. Keys are at most 1,024 characters. Connections are keyed by their name, so two computers with a connection of the same name share its notes.

## Notes file

```json
{
  "format": "handu-data-studio-catalog",
  "version": 1,
  "assets": {
    "warehouse:sales/main/orders": {
      "description": "One row per order.",
      "owner": "Sales Operations",
      "classification": "internal",
      "tags": ["gold", "sales"],
      "sensitivity": ["financial"],
      "terms": ["order"],
      "retention": { "days": 2555, "note": "Seven years, for bookkeeping" },
      "columns": {
        "email": { "sensitivity": ["contact"] }
      },
      "updated_at": "2026-12-20T10:00:00.000Z"
    }
  }
}
```

- Classifications: `public`, `internal`, `confidential`, `restricted`.
- Sensitivities: `personal`, `contact`, `financial`, `health`, `secret`, `other`.
- Limits: descriptions 4,000 characters; owner, retention note and other short fields 200; 32 tags of up to 40 characters (letters, digits, space, `- _ . :`), compared without letter case; retention 1 to 36,500 days; 20 synonyms per term.
- Terms are glossary ids. An asset can use only terms that exist, and a term that any asset or column uses cannot be removed.
- `upstream` and `downstream` (optional) list the catalogue keys an asset is declared to come from and to feed: at most 50 each, see [lineage.md](lineage.md). Saving the other notes keeps them.
- Empty notes remove the entry. Unknown fields are kept. A file with a newer `version` is refused and left as it is.
- Each change takes the lock `history/catalog.lock`, reads the file again, changes one entry, and replaces the file atomically. Edits to different assets from several windows are all kept.

## Reading sources

**Refresh** (also run when the workspace first opens for a project):
- reads the project's datasets, pipelines, recipes, notebooks and data models;
- opens each local warehouse and lists its schemas, tables, views and external tables with their columns. A warehouse busy for 2 seconds is skipped and reported;
- marks missing the assets of warehouses that no longer exist.

**Read a Connection** reads one database of a connection the person has already opened:
- table and view names, columns, types and nullability, never rows;
- up to a limit of 1 to 10,000 objects (1,000 by default). A source read up to the limit is reported, and its unlisted assets are not marked missing;
- an object that cannot be described is skipped, and the source is recorded as read partly.

The catalogue never connects to a database on its own.

## Schema changes

Each read compares an asset's columns with the previous read, by a SHA-256 fingerprint of names, types and nullability in order. On a difference it records one event listing:
- `country added (VARCHAR)`;
- `spend removed (was DOUBLE)`;
- `score changed from INTEGER to DOUBLE` (type names are compared without letter case);
- `score no longer allows NULL` / `score now allows NULL`;
- `columns reordered`.

Events stay open until **Mark Reviewed**. Nothing else reacts to them yet.

## Sensitivity suggestions

Column names are split into words (`customerEmail`, `customer_email` and `customer-email` all give `customer`, `email`). Known words and word pairs suggest a sensitivity, for example:
- `email`, `phone`, `address`, `zip` → contact;
- `first name`, `birth`, `ssn`, `passport` → personal;
- `iban`, `card number`, `salary` → financial;
- `diagnosis`, `patient` → health;
- `password`, `token`, `api key` → secret.

A suggestion is shown until the sensitivity is declared on the column or the asset. "Mark" puts it in the unsaved edit; nothing is saved until Save. Suggestions never look at data.

## Search

- Every word of the query must match somewhere: name, location, columns, column notes, tags, glossary terms and their synonyms, description, owner, classification, sensitivity.
- Ranking: an exact name first, then a name prefix, then a name containing the word, then columns, tags, terms, descriptions, owner and location.
- Filters: kind, classification, sensitivity, tag (asset or column), owner, glossary term, sensitive only, open schema changes only, hide missing.
- The list shows the best 500 matches and the total.

## Workspace

- **Assets:** search and filters on the left, the selected asset on the right:
  - About: description, owner, classification, sensitivity, tags, glossary terms, retention ("declared for people and policies to read; the app never deletes data because of it");
  - Columns: type, notes, and suggestions to mark;
  - Schema changes;
  - Where it was found.
- Save and Discard appear when something changed; Ctrl+S (Cmd+S) saves. Selecting another asset with unsaved changes asks first.
- On a missing asset: **Forget** removes this computer's record (after a confirmation), and **Move Notes** moves its notes to the asset it became, for example a renamed table.
- **Lineage:** the graph around one asset, opened from an asset's **Lineage** button or the tab; see [lineage.md](lineage.md).
- **Quality:** data-quality rules, scorecards and trends for warehouse and connection tables, opened from an asset's **Quality** button or the tab; see [quality.md](quality.md). Examples of failing rows hide the values of columns flagged sensitive here.
- **Glossary:** terms with definition, synonyms and owner; "Used by" lists the assets that use a term.
