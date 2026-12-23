//! Data Explorer: file detection, tabular datasets, workbooks, text, SQL.

use crate::api::projects::{record_history_if_open, register_dataset_if_open, LOCAL_DUCKDB_TARGET};
use crate::state::{self, DatasetBackend, OpenDataset};
use anyhow::{Context, Result};
use hds_file_engine::cells::RowSet;
use hds_file_engine::database::{list_objects, DbObjectKind, SqliteTable};
use hds_file_engine::export::{ExportFormat, ExportOptions, ExportOutcome};
use hds_file_engine::format::{FileKind, ViewerKind};
use hds_file_engine::spreadsheet::Workbook;
use hds_file_engine::tabular::{ColumnFilter, FilterOp, PageRequest, SortKey, TabularDataset};
use hds_file_engine::FileEngineError;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub enum ViewerType {
    Table,
    Spreadsheet,
    Text,
    Image,
    Database,
    Unsupported,
}

pub enum ExportFormatDto {
    Csv,
    Parquet,
    JsonLines,
}

pub struct ExportResultDto {
    pub path: String,
    /// False when nothing was written because the file exists (see `already_exists`).
    pub written: bool,
    /// The destination exists and overwrite was not confirmed.
    pub already_exists: bool,
    pub rows: i64,
}

pub struct DbObjectDto {
    pub schema: String,
    pub name: String,
    pub is_view: bool,
}

pub enum FilterOperator {
    Contains,
    Equals,
    NotEquals,
    GreaterThan,
    LessThan,
    IsNull,
    IsNotNull,
}

pub struct FileDetection {
    pub path: String,
    pub file_name: String,
    pub kind: String,
    pub kind_label: String,
    pub viewer: ViewerType,
    pub size_bytes: i64,
    pub note: Option<String>,
}

pub struct ColumnDto {
    pub name: String,
    pub data_type: String,
}

pub struct RowSetDto {
    pub columns: Vec<ColumnDto>,
    /// Row-major; `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
}

pub struct DatasetOpened {
    pub handle: i64,
    pub path: String,
    pub kind_label: String,
    pub columns: Vec<ColumnDto>,
    pub row_count: i64,
    pub size_bytes: i64,
    pub source_sql: String,
    /// Column statistics are available (DuckDB-backed datasets).
    pub can_profile: bool,
    pub export_formats: Vec<ExportFormatDto>,
}

pub struct SortDto {
    pub column: String,
    pub descending: bool,
}

pub struct FilterDto {
    pub column: String,
    pub op: FilterOperator,
    pub value: String,
}

pub struct PageDto {
    pub offset: i64,
    pub matching_rows: i64,
    pub rows: RowSetDto,
}

pub struct ColumnProfileDto {
    pub name: String,
    pub data_type: String,
    pub min: Option<String>,
    pub max: Option<String>,
    pub approx_distinct: Option<i64>,
    pub mean: Option<String>,
    pub std_dev: Option<String>,
    pub q25: Option<String>,
    pub median: Option<String>,
    pub q75: Option<String>,
    pub count: i64,
    pub null_percentage: f64,
}

pub struct WorkbookOpened {
    pub handle: i64,
    pub sheets: Vec<String>,
}

pub struct SheetPageDto {
    pub sheet: String,
    pub total_rows: i64,
    pub total_columns: u32,
    pub headers: Vec<String>,
    pub inferred_types: Vec<String>,
    pub offset: i64,
    pub rows: Vec<Vec<Option<String>>>,
    pub formula_rows: Vec<u32>,
    pub formula_cols: Vec<u32>,
    pub formula_texts: Vec<String>,
    pub error_cells: u32,
}

pub struct TextPageDto {
    pub start_offset: i64,
    pub next_offset: Option<i64>,
    pub lines: Vec<String>,
    pub truncated_lines: u32,
    pub file_size: i64,
}

/// One column of a relation visible to a SQL console, for completion.
pub struct CatalogColumnDto {
    pub schema: String,
    pub table: String,
    pub column: String,
    pub data_type: String,
}

pub struct SqlResultDto {
    pub result: RowSetDto,
    pub truncated: bool,
    pub statements_executed: u32,
    pub elapsed_ms: i64,
    pub cancelled: bool,
}

pub(crate) fn rowset(r: RowSet) -> RowSetDto {
    RowSetDto {
        columns: r
            .columns
            .into_iter()
            .map(|c| ColumnDto {
                name: c.name,
                data_type: c.data_type,
            })
            .collect(),
        rows: r.rows,
    }
}

fn kind_token(k: FileKind) -> String {
    serde_json::to_value(k)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
}

pub fn detect_file(path: String) -> Result<FileDetection> {
    let p = PathBuf::from(&path);
    let d = hds_file_engine::detect(&p)?;
    Ok(FileDetection {
        file_name: p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone()),
        path,
        kind: kind_token(d.kind),
        kind_label: d.kind.label().into(),
        viewer: match d.viewer {
            ViewerKind::Table => ViewerType::Table,
            ViewerKind::Spreadsheet => ViewerType::Spreadsheet,
            ViewerKind::Text => ViewerType::Text,
            ViewerKind::Image => ViewerType::Image,
            ViewerKind::Database => ViewerType::Database,
            ViewerKind::Unsupported => ViewerType::Unsupported,
        },
        size_bytes: d.size_bytes as i64,
        note: d.note,
    })
}

// ---- tabular -------------------------------------------------------------

fn export_format_dto(f: ExportFormat) -> ExportFormatDto {
    match f {
        ExportFormat::Csv => ExportFormatDto::Csv,
        ExportFormat::Parquet => ExportFormatDto::Parquet,
        ExportFormat::JsonLines => ExportFormatDto::JsonLines,
    }
}

pub(crate) fn export_options(neutralise_formulas: bool) -> ExportOptions {
    ExportOptions {
        neutralise_formulas,
    }
}

pub(crate) fn export_format(f: ExportFormatDto) -> ExportFormat {
    match f {
        ExportFormatDto::Csv => ExportFormat::Csv,
        ExportFormatDto::Parquet => ExportFormat::Parquet,
        ExportFormatDto::JsonLines => ExportFormat::JsonLines,
    }
}

pub(crate) fn export_result(o: ExportOutcome) -> ExportResultDto {
    ExportResultDto {
        path: o.path,
        written: o.written,
        already_exists: o.already_exists,
        rows: o.rows as i64,
    }
}

/// Register an open backend and describe it to the UI.
fn register_dataset(backend: DatasetBackend) -> Result<DatasetOpened> {
    let st = state::get()?;
    let info = backend.info().clone();
    let can_profile = matches!(backend, DatasetBackend::Duck(_));
    let export_formats = backend
        .export_formats()
        .iter()
        .copied()
        .map(export_format_dto)
        .collect();
    let handle = st.next_id();
    let interrupt = backend.interrupt_handle();
    st.datasets.lock().insert(
        handle,
        Arc::new(OpenDataset {
            dataset: Mutex::new(backend),
            interrupt,
        }),
    );
    Ok(DatasetOpened {
        handle,
        path: info.path,
        kind_label: info.kind.label().into(),
        columns: info
            .columns
            .into_iter()
            .map(|c| ColumnDto {
                name: c.name,
                data_type: c.data_type,
            })
            .collect(),
        row_count: info.row_count as i64,
        size_bytes: info.size_bytes as i64,
        source_sql: info.source_sql,
        can_profile,
        export_formats,
    })
}

pub fn open_dataset(path: String) -> Result<DatasetOpened> {
    let ds = TabularDataset::open(&PathBuf::from(&path), None)?;
    let kind = kind_token(ds.info().kind);
    let name = PathBuf::from(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    let opened = register_dataset(DatasetBackend::Duck(ds))?;
    register_dataset_if_open(&name, &path, &kind);
    Ok(opened)
}

// ---- database files ------------------------------------------------------

/// Tables and views of a local SQLite or DuckDB file (opened read-only).
pub fn list_database_objects(path: String) -> Result<Vec<DbObjectDto>> {
    Ok(list_objects(&PathBuf::from(path))?
        .into_iter()
        .map(|o| DbObjectDto {
            schema: o.schema,
            name: o.name,
            is_view: o.kind == DbObjectKind::View,
        })
        .collect())
}

/// Open one table or view of a database file as a read-only dataset.
pub fn open_database_table(path: String, schema: String, name: String) -> Result<DatasetOpened> {
    let p = PathBuf::from(&path);
    let backend = match hds_file_engine::detect(&p)?.kind {
        FileKind::Sqlite => DatasetBackend::Sqlite(SqliteTable::open(&p, &name)?),
        FileKind::DuckDb => {
            DatasetBackend::Duck(TabularDataset::open_duckdb_table(&p, &schema, &name)?)
        }
        other => anyhow::bail!("{} is not a database file", other.label()),
    };
    register_dataset(backend)
}

fn dataset(handle: i64) -> Result<Arc<OpenDataset>> {
    state::get()?
        .datasets
        .lock()
        .get(&handle)
        .cloned()
        .context("this dataset is no longer open")
}

fn page_request(
    offset: i64,
    limit: u32,
    sort: Vec<SortDto>,
    filters: Vec<FilterDto>,
    search: Option<String>,
) -> PageRequest {
    PageRequest {
        offset: offset.max(0) as u64,
        limit,
        sort: sort
            .into_iter()
            .map(|s| SortKey {
                column: s.column,
                descending: s.descending,
            })
            .collect(),
        filters: filters
            .into_iter()
            .map(|f| ColumnFilter {
                column: f.column,
                op: match f.op {
                    FilterOperator::Contains => FilterOp::Contains,
                    FilterOperator::Equals => FilterOp::Equals,
                    FilterOperator::NotEquals => FilterOp::NotEquals,
                    FilterOperator::GreaterThan => FilterOp::GreaterThan,
                    FilterOperator::LessThan => FilterOp::LessThan,
                    FilterOperator::IsNull => FilterOp::IsNull,
                    FilterOperator::IsNotNull => FilterOp::IsNotNull,
                },
                value: f.value,
            })
            .collect(),
        search,
    }
}

pub fn dataset_page(
    handle: i64,
    offset: i64,
    limit: u32,
    sort: Vec<SortDto>,
    filters: Vec<FilterDto>,
    search: Option<String>,
) -> Result<PageDto> {
    let ds = dataset(handle)?;
    let req = page_request(offset, limit, sort, filters, search);
    let page = ds.dataset.lock().page(&req)?;
    Ok(PageDto {
        offset: page.offset as i64,
        matching_rows: page.matching_rows as i64,
        rows: rowset(page.rows),
    })
}

/// Export the rows matching the current sort, filters and search to `dest`.
/// `columns` lists the visible columns in order (all when empty). When `dest`
/// exists and `overwrite` is false nothing is written and `already_exists` is set.
/// With `neutralise_formulas`, CSV text cells that start like a spreadsheet
/// formula (`=`, `+`, `-`, `@`, tab, CR) get a leading `'`.
#[allow(clippy::too_many_arguments)]
pub fn export_dataset(
    handle: i64,
    sort: Vec<SortDto>,
    filters: Vec<FilterDto>,
    search: Option<String>,
    columns: Vec<String>,
    dest: String,
    format: ExportFormatDto,
    overwrite: bool,
    neutralise_formulas: bool,
) -> Result<ExportResultDto> {
    let ds = dataset(handle)?;
    let req = page_request(0, 0, sort, filters, search);
    let dest = PathBuf::from(dest);
    let format = export_format(format);
    let options = export_options(neutralise_formulas);
    let out = match &*ds.dataset.lock() {
        DatasetBackend::Duck(d) => {
            d.export_with(&req, &columns, &dest, format, overwrite, options)?
        }
        DatasetBackend::Sqlite(t) => {
            anyhow::ensure!(
                format == ExportFormat::Csv,
                "SQLite tables can be exported as CSV"
            );
            t.export_csv_with(&req, &columns, &dest, overwrite, options)?
        }
    };
    Ok(export_result(out))
}

pub fn dataset_profile(handle: i64) -> Result<Vec<ColumnProfileDto>> {
    let ds = dataset(handle)?;
    let prof = match &*ds.dataset.lock() {
        DatasetBackend::Duck(d) => d.profile()?,
        DatasetBackend::Sqlite(_) => {
            anyhow::bail!("column profiles are not available for SQLite tables")
        }
    };
    Ok(prof
        .into_iter()
        .map(|c| ColumnProfileDto {
            name: c.name,
            data_type: c.data_type,
            min: c.min,
            max: c.max,
            approx_distinct: c.approx_distinct.map(|v| v as i64),
            mean: c.mean,
            std_dev: c.std_dev,
            q25: c.q25,
            median: c.median,
            q75: c.q75,
            count: c.count as i64,
            null_percentage: c.null_percentage,
        })
        .collect())
}

/// Interrupt whatever is running on this dataset (page, profile, export).
pub fn cancel_dataset_work(handle: i64) -> Result<()> {
    dataset(handle)?.interrupt.interrupt();
    Ok(())
}

pub fn close_dataset(handle: i64) -> Result<()> {
    state::get()?.datasets.lock().remove(&handle);
    Ok(())
}

// ---- workbooks -----------------------------------------------------------

pub fn open_workbook(path: String) -> Result<WorkbookOpened> {
    let st = state::get()?;
    let wb = Workbook::open(&PathBuf::from(&path))?;
    let sheets = wb.sheet_names();
    let handle = st.next_id();
    st.workbooks.lock().insert(handle, Arc::new(Mutex::new(wb)));
    Ok(WorkbookOpened { handle, sheets })
}

pub fn workbook_page(
    handle: i64,
    sheet: String,
    offset: i64,
    limit: u32,
    first_row_is_header: bool,
) -> Result<SheetPageDto> {
    let wb = state::get()?
        .workbooks
        .lock()
        .get(&handle)
        .cloned()
        .context("this workbook is no longer open")?;
    let p = wb
        .lock()
        .page(&sheet, offset.max(0) as u64, limit, first_row_is_header)?;
    let (mut fr, mut fc, mut ft) = (Vec::new(), Vec::new(), Vec::new());
    for (r, c, t) in p.formulas {
        fr.push(r);
        fc.push(c);
        ft.push(t);
    }
    Ok(SheetPageDto {
        sheet: p.sheet,
        total_rows: p.total_rows as i64,
        total_columns: p.total_columns,
        headers: p.headers,
        inferred_types: p.inferred_types,
        offset: p.offset as i64,
        rows: p.rows,
        formula_rows: fr,
        formula_cols: fc,
        formula_texts: ft,
        error_cells: p.error_cells,
    })
}

pub fn close_workbook(handle: i64) -> Result<()> {
    state::get()?.workbooks.lock().remove(&handle);
    Ok(())
}

// ---- text ----------------------------------------------------------------

pub fn text_page(path: String, start_offset: i64, max_lines: u32) -> Result<TextPageDto> {
    let p = hds_file_engine::text::read_lines(
        &PathBuf::from(path),
        start_offset.max(0) as u64,
        max_lines,
    )?;
    Ok(TextPageDto {
        start_offset: p.start_offset as i64,
        next_offset: p.next_offset.map(|v| v as i64),
        lines: p.lines,
        truncated_lines: p.truncated_lines,
        file_size: p.file_size as i64,
    })
}

// ---- SQL over files --------------------------------------------------------

/// Run SQL in the DuckDB session of one console (created on first use).
/// Recorded in project history when a project is open.
pub fn run_sql(session: i64, sql: String, max_rows: u32) -> Result<SqlResultDto> {
    let console = state::get()?.sql_sessions.get_or_create(session)?;
    let started_at = chrono::Utc::now().to_rfc3339();
    let t0 = Instant::now();
    let result = console
        .analytics
        .lock()
        .run(&sql, max_rows.clamp(1, 100_000) as usize);
    let ms = t0.elapsed().as_millis() as i64;
    match result {
        Ok(out) => {
            record_history_if_open(
                &sql,
                LOCAL_DUCKDB_TARGET,
                &started_at,
                ms,
                Some(out.result.rows.len() as i64),
                "ok",
                None,
            );
            Ok(SqlResultDto {
                truncated: out.truncated,
                statements_executed: out.statements_executed,
                elapsed_ms: out.elapsed_ms as i64,
                result: rowset(out.result),
                cancelled: false,
            })
        }
        Err(FileEngineError::Cancelled) => {
            record_history_if_open(
                &sql,
                LOCAL_DUCKDB_TARGET,
                &started_at,
                ms,
                None,
                "cancelled",
                None,
            );
            Ok(SqlResultDto {
                result: RowSetDto {
                    columns: vec![],
                    rows: vec![],
                },
                truncated: false,
                statements_executed: 0,
                elapsed_ms: ms,
                cancelled: true,
            })
        }
        Err(e) => {
            let msg = e.to_string();
            record_history_if_open(
                &sql,
                LOCAL_DUCKDB_TARGET,
                &started_at,
                ms,
                None,
                "error",
                Some(&msg),
            );
            Err(e.into())
        }
    }
}

/// Export the full result of one query (not limited by the row limit), in
/// the console's session so its tables and views are visible. See
/// [`export_dataset`] for `neutralise_formulas`.
pub fn export_sql(
    session: i64,
    sql: String,
    dest: String,
    format: ExportFormatDto,
    overwrite: bool,
    neutralise_formulas: bool,
) -> Result<ExportResultDto> {
    let console = state::get()?.sql_sessions.get_or_create(session)?;
    let out = console
        .analytics
        .lock()
        .export_with(
            &sql,
            &PathBuf::from(dest),
            export_format(format),
            overwrite,
            export_options(neutralise_formulas),
        )
        .map_err(|e| match e {
            FileEngineError::Cancelled => anyhow::anyhow!("the export was cancelled"),
            other => other.into(),
        })?;
    Ok(export_result(out))
}

/// Cancel the running `run_sql` or `export_sql` call of one console, if any.
pub fn cancel_sql(session: i64) -> Result<()> {
    state::get()?.sql_sessions.interrupt(session);
    Ok(())
}

/// Release a console's DuckDB session, stopping any query still running in it.
pub fn close_sql_session(session: i64) -> Result<()> {
    state::get()?.sql_sessions.remove(session);
    Ok(())
}

/// Most catalog columns a console's completion asks for.
const CATALOG_LIMIT: usize = 20_000;

/// Tables, views and their columns visible in a console's DuckDB session
/// (including tables the console created), for completion. Not recorded in
/// query history: the user did not run it.
pub fn sql_session_catalog(session: i64) -> Result<Vec<CatalogColumnDto>> {
    let console = state::get()?.sql_sessions.get_or_create(session)?;
    let out = console.analytics.lock().run(
        "SELECT table_schema, table_name, column_name, data_type \
         FROM information_schema.columns \
         ORDER BY table_schema, table_name, ordinal_position",
        CATALOG_LIMIT,
    )?;
    Ok(out
        .result
        .rows
        .into_iter()
        .filter_map(|r| {
            let mut it = r.into_iter();
            Some(CatalogColumnDto {
                schema: it.next()??,
                table: it.next()??,
                column: it.next()??,
                data_type: it.next().flatten().unwrap_or_default(),
            })
        })
        .collect())
}

/// SQL snippet that reads a file, for "Query this file".
pub fn reader_sql_for(path: String) -> Result<String> {
    let p = PathBuf::from(&path);
    let d = hds_file_engine::detect(&p)?;
    Ok(hds_file_engine::tabular::reader_sql(&p, d.kind)?)
}

#[cfg(test)]
mod tests {
    use hds_file_engine::format::VIEWABLE_EXTENSIONS;
    use std::collections::BTreeSet;

    #[test]
    fn open_dialog_filter_matches_the_engine() {
        let actions = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/lib/src/shell/actions.dart");
        let source = std::fs::read_to_string(&actions).expect("read actions.dart");
        let start = source
            .find("const List<String> dataFileExtensions = <String>[")
            .expect("dataFileExtensions list");
        let body = &source[start..];
        let body = &body[body.find('[').expect("[") + 1..body.find("];").expect("];")];
        let dart: BTreeSet<&str> = body
            .split(',')
            .map(|s| s.trim().trim_matches('\''))
            .filter(|s| !s.is_empty())
            .collect();
        let engine: BTreeSet<&str> = VIEWABLE_EXTENSIONS.iter().copied().collect();
        assert_eq!(dart, engine);
    }
}
