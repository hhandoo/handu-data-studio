//! Data Explorer: file detection, tabular datasets, workbooks, text, SQL.

use crate::api::projects::{record_history_if_open, register_dataset_if_open};
use crate::state::{self, OpenDataset};
use anyhow::{Context, Result};
use hds_file_engine::cells::RowSet;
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
    Unsupported,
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

pub struct SqlResultDto {
    pub result: RowSetDto,
    pub truncated: bool,
    pub statements_executed: u32,
    pub elapsed_ms: i64,
    pub cancelled: bool,
}

fn rowset(r: RowSet) -> RowSetDto {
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
            ViewerKind::Unsupported => ViewerType::Unsupported,
        },
        size_bytes: d.size_bytes as i64,
        note: d.note,
    })
}

// ---- tabular -------------------------------------------------------------

pub fn open_dataset(path: String) -> Result<DatasetOpened> {
    let st = state::get()?;
    let ds = TabularDataset::open(&PathBuf::from(&path), None)?;
    let info = ds.info().clone();
    let handle = st.next_id();
    let interrupt = ds.interrupt_handle();
    st.datasets.lock().insert(
        handle,
        Arc::new(OpenDataset {
            dataset: Mutex::new(ds),
            interrupt,
        }),
    );
    let name = PathBuf::from(&path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    register_dataset_if_open(&name, &info.path, &kind_token(info.kind));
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
    })
}

fn dataset(handle: i64) -> Result<Arc<OpenDataset>> {
    state::get()?
        .datasets
        .lock()
        .get(&handle)
        .cloned()
        .context("this dataset is no longer open")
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
    let req = PageRequest {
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
    };
    let page = ds.dataset.lock().page(&req)?;
    Ok(PageDto {
        offset: page.offset as i64,
        matching_rows: page.matching_rows as i64,
        rows: rowset(page.rows),
    })
}

pub fn dataset_profile(handle: i64) -> Result<Vec<ColumnProfileDto>> {
    let ds = dataset(handle)?;
    let prof = ds.dataset.lock().profile()?;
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

/// Run SQL in the shared local DuckDB session. Recorded in project history
/// when a project is open.
pub fn run_sql(sql: String, max_rows: u32) -> Result<SqlResultDto> {
    let st = state::get()?;
    let started_at = chrono::Utc::now().to_rfc3339();
    let t0 = Instant::now();
    let result = st
        .analytics
        .lock()
        .run(&sql, max_rows.clamp(1, 100_000) as usize);
    let ms = t0.elapsed().as_millis() as i64;
    match result {
        Ok(out) => {
            record_history_if_open(
                &sql,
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
            record_history_if_open(&sql, &started_at, ms, None, "cancelled", None);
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
            record_history_if_open(&sql, &started_at, ms, None, "error", Some(&msg));
            Err(e.into())
        }
    }
}

/// Cancel the running `run_sql` call, if any.
pub fn cancel_sql() -> Result<()> {
    state::get()?.analytics_interrupt.interrupt();
    Ok(())
}

/// SQL snippet that reads a file, for "Query this file".
pub fn reader_sql_for(path: String) -> Result<String> {
    let p = PathBuf::from(&path);
    let d = hds_file_engine::detect(&p)?;
    Ok(hds_file_engine::tabular::reader_sql(&p, d.kind)?)
}
