# Getting started

## Open a data file

1. Click **Open Data File** on the start page (or press Ctrl+O / ⌘O).
2. Pick a CSV, TSV, Parquet, JSON, JSON Lines, Excel or ODS file, a text/log file, or an image.
3. The file opens in a tab in the **Data Explorer**:
   - Scroll freely — rows load in pages as you scroll, so even very large files open quickly.
   - Click a column header to sort (ascending → descending → off).
   - Type in **Search all columns** to filter rows containing the text.
   - **Profile columns** shows min/max, distinct counts, null percentages and quartiles.
   - **Show or hide columns** from the columns menu.
   - Select a cell and press Ctrl+C to copy it, Ctrl+Shift+C to copy the row.

## Query files with SQL

Use **Query this file in a SQL console** on a dataset tab, or **New SQL Console**. The console runs DuckDB SQL over local files, for example:

```sql
SELECT region, sum(amount) AS total
FROM read_csv_auto('/data/sales.csv')
GROUP BY region
ORDER BY total DESC;
```

Press Ctrl+Enter (⌘Enter) to run; if text is selected only the selection runs. Esc cancels a running query. Results are limited by the **Row limit** selector.

## Projects

A project (`.hdw` folder) keeps your saved queries and query history together. Create one with **New Project**, then save queries from a SQL console with the bookmark button. Projects never contain passwords.

## Privacy and offline use

handu Data Studio has no accounts and sends no telemetry. Under **Settings → Privacy & network**, **Offline mode** stops all network activity the application would start on its own (update checks and downloads).

## Updates

Under **Settings → Updates** you can check for updates, choose stable or pre-release builds, and see release history. Updates are only downloaded when you click **Download Update**, are verified before installation, and are never installed without your confirmation.
