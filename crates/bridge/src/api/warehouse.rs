//! Local DuckDB warehouses (Phase 7, ADR-0024): explorer, managed and
//! external tables, loads, SCD2, backups and storage usage.
//!
//! Warehouses live under `<data_dir>/warehouses/`. Each is opened on first
//! use and kept open by the app, which is its single writer. Nothing here
//! uses the network: external tables and file loads accept local paths
//! only, and DuckDB's extension loading stays locked.

use std::sync::Arc;

use anyhow::{anyhow, bail, Result};
use hds_warehouse::{
    BackupInfo, ExternalRequest, FileFormat, LoadMode, LoadRequest, LoadSource, ObjectKind,
    Scd2Request, WarehouseError, WarehouseInfo, WarehouseObject, WarehouseStore,
};
use parking_lot::Mutex;

use crate::api::explorer::{rowset, RowSetDto, SqlResultDto};
use crate::state::{self, OpenWarehouse};

fn store() -> Result<WarehouseStore> {
    Ok(WarehouseStore::new(
        state::get()?.paths.data_dir.join("warehouses"),
    ))
}

fn open(name: &str) -> Result<Arc<OpenWarehouse>> {
    let st = state::get()?;
    let mut map = st.warehouses.open.lock();
    if let Some(w) = map.get(name) {
        return Ok(w.clone());
    }
    let w = store()?.open(name).map_err(user_error)?;
    let ow = Arc::new(OpenWarehouse {
        interrupter: w.interrupter(),
        warehouse: Mutex::new(w),
    });
    map.insert(name.to_string(), ow.clone());
    Ok(ow)
}

/// The open warehouse `name`, for notebooks.
pub(crate) fn open_warehouse(name: &str) -> Result<Arc<OpenWarehouse>> {
    open(name)
}

fn user_error(e: WarehouseError) -> anyhow::Error {
    anyhow!(e.to_string())
}

pub struct WarehouseInfoDto {
    pub name: String,
    pub path: String,
    pub size_bytes: i64,
    pub modified_at: Option<String>,
}

fn info(i: WarehouseInfo) -> WarehouseInfoDto {
    WarehouseInfoDto {
        name: i.name,
        path: i.path,
        size_bytes: i.size_bytes as i64,
        modified_at: i.modified_at,
    }
}

pub struct WarehouseObjectDto {
    pub schema: String,
    pub name: String,
    /// `table`, `view` or `external`.
    pub kind: String,
    pub estimated_rows: Option<i64>,
    pub column_count: i64,
    pub location: Option<String>,
    pub format: Option<String>,
}

fn kind_token(k: ObjectKind) -> String {
    match k {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::External => "external",
    }
    .into()
}

fn object_dto(o: WarehouseObject) -> WarehouseObjectDto {
    WarehouseObjectDto {
        kind: kind_token(o.kind),
        schema: o.schema,
        name: o.name,
        estimated_rows: o.estimated_rows,
        column_count: o.column_count,
        location: o.location,
        format: o.format,
    }
}

pub struct WarehouseColumnDto {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
}

pub struct WarehousePreviewDto {
    pub result: RowSetDto,
    pub truncated: bool,
}

/// A load. `source_kind` is `file` or `query`; `source_format` is
/// `parquet`, `csv`, `json` or `auto` (from the extension). `mode` is
/// `replace`, `append`, `incremental` (needs `watermark`) or `merge`
/// (needs `keys`).
pub struct WarehouseLoadRequestDto {
    pub schema: String,
    pub table: String,
    pub source_kind: String,
    pub source_path: String,
    pub source_format: String,
    pub source_sql: String,
    pub mode: String,
    pub watermark: String,
    pub keys: Vec<String>,
    pub delete_missing: bool,
    pub create_if_missing: bool,
}

pub struct WarehouseLoadReportDto {
    pub created: bool,
    pub rows_inserted: i64,
    pub rows_updated: i64,
    pub rows_deleted: i64,
    pub watermark_before: Option<String>,
    pub watermark_after: Option<String>,
    pub elapsed_ms: i64,
}

pub struct WarehouseScd2RequestDto {
    pub schema: String,
    pub table: String,
    pub source_kind: String,
    pub source_path: String,
    pub source_format: String,
    pub source_sql: String,
    pub keys: Vec<String>,
    pub tracked: Vec<String>,
    pub close_missing: bool,
    /// Empty: now.
    pub as_of: String,
}

pub struct WarehouseScd2ReportDto {
    pub created: bool,
    pub inserted: i64,
    pub versioned: i64,
    pub closed: i64,
    pub unchanged: i64,
    pub as_of: String,
    pub elapsed_ms: i64,
}

pub struct WarehouseLoadDto {
    pub id: i64,
    pub at: String,
    pub target: String,
    pub operation: String,
    pub source: String,
    pub rows_inserted: i64,
    pub rows_updated: i64,
    pub rows_deleted: i64,
    pub watermark: Option<String>,
    pub elapsed_ms: i64,
}

pub struct WarehouseBackupDto {
    pub id: String,
    pub path: String,
    pub size_bytes: i64,
    pub created_at: String,
    pub before_restore: bool,
}

fn backup(b: BackupInfo) -> WarehouseBackupDto {
    WarehouseBackupDto {
        id: b.id,
        path: b.path,
        size_bytes: b.size_bytes as i64,
        created_at: b.created_at,
        before_restore: b.before_restore,
    }
}

pub struct WarehouseTableUsageDto {
    pub schema: String,
    pub name: String,
    pub estimated_rows: i64,
    pub approx_bytes: i64,
}

pub struct WarehouseUsageDto {
    pub database_bytes: i64,
    pub wal_bytes: i64,
    pub backup_bytes: i64,
    pub backup_count: u32,
    pub block_size: i64,
    pub used_blocks: i64,
    pub free_blocks: i64,
    pub tables: Vec<WarehouseTableUsageDto>,
}

fn file_format(token: &str, path: &str) -> Result<FileFormat> {
    match token {
        "parquet" => Ok(FileFormat::Parquet),
        "csv" => Ok(FileFormat::Csv),
        "json" => Ok(FileFormat::Json),
        "" | "auto" => FileFormat::from_path(path).ok_or_else(|| {
            anyhow!("cannot tell the file format from its name; choose Parquet, CSV or JSON")
        }),
        other => bail!("unknown file format {other:?}"),
    }
}

fn source(kind: &str, path: &str, format: &str, sql: &str) -> Result<LoadSource> {
    match kind {
        "file" => Ok(LoadSource::File {
            path: path.trim().to_string(),
            format: file_format(format, path.trim())?,
        }),
        "query" => Ok(LoadSource::Query {
            sql: sql.to_string(),
        }),
        other => bail!("unknown source {other:?}"),
    }
}

fn clean_list(v: Vec<String>) -> Vec<String> {
    v.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

// ------------------------------------------------------------------ warehouses

pub fn warehouse_list() -> Result<Vec<WarehouseInfoDto>> {
    Ok(store()?
        .list()
        .map_err(user_error)?
        .into_iter()
        .map(info)
        .collect())
}

pub fn warehouse_create(name: String) -> Result<WarehouseInfoDto> {
    let name = name.trim().to_string();
    let w = store()?.create(&name).map_err(user_error)?;
    let st = state::get()?;
    st.warehouses.open.lock().insert(
        name.clone(),
        Arc::new(OpenWarehouse {
            interrupter: w.interrupter(),
            warehouse: Mutex::new(w),
        }),
    );
    store()?
        .list()
        .map_err(user_error)?
        .into_iter()
        .find(|i| i.name == name)
        .map(info)
        .ok_or_else(|| anyhow!("the new warehouse was not found"))
}

/// Close a warehouse and move its folder to `warehouses/.deleted/`. Returns
/// where it went. The UI asks for confirmation first.
pub fn warehouse_retire(name: String) -> Result<String> {
    let st = state::get()?;
    if let Some(w) = st.warehouses.open.lock().remove(&name) {
        w.interrupter.interrupt();
        // Wait for any running call to finish before the folder moves.
        drop(w.warehouse.lock());
    }
    let dest = store()?.retire(&name).map_err(user_error)?;
    Ok(dest.display().to_string())
}

pub fn warehouse_schemas(name: String) -> Result<Vec<String>> {
    open(&name)?.warehouse.lock().schemas().map_err(user_error)
}

pub fn warehouse_objects(name: String) -> Result<Vec<WarehouseObjectDto>> {
    Ok(open(&name)?
        .warehouse
        .lock()
        .objects()
        .map_err(user_error)?
        .into_iter()
        .map(object_dto)
        .collect())
}

pub fn warehouse_columns(
    name: String,
    schema: String,
    object: String,
) -> Result<Vec<WarehouseColumnDto>> {
    Ok(open(&name)?
        .warehouse
        .lock()
        .columns(&schema, &object)
        .map_err(user_error)?
        .into_iter()
        .map(|c| WarehouseColumnDto {
            name: c.name,
            data_type: c.data_type,
            nullable: c.nullable,
        })
        .collect())
}

pub fn warehouse_preview(
    name: String,
    schema: String,
    object: String,
    limit: u32,
) -> Result<WarehousePreviewDto> {
    let (rows, truncated) = open(&name)?
        .warehouse
        .lock()
        .preview(&schema, &object, limit.clamp(1, 10_000) as usize)
        .map_err(user_error)?;
    Ok(WarehousePreviewDto {
        result: rowset(rows),
        truncated,
    })
}

pub fn warehouse_count(name: String, schema: String, object: String) -> Result<i64> {
    open(&name)?
        .warehouse
        .lock()
        .count_rows(&schema, &object)
        .map_err(user_error)
}

pub fn warehouse_query(name: String, sql: String, max_rows: u32) -> Result<SqlResultDto> {
    let w = open(&name)?;
    let result = w
        .warehouse
        .lock()
        .query(&sql, max_rows.clamp(1, 100_000) as usize);
    match result {
        Ok(out) => Ok(SqlResultDto {
            truncated: out.truncated,
            statements_executed: out.statements_executed,
            elapsed_ms: out.elapsed_ms as i64,
            result: rowset(out.result),
            cancelled: false,
        }),
        Err(WarehouseError::Cancelled) => Ok(SqlResultDto {
            result: RowSetDto {
                columns: vec![],
                rows: vec![],
            },
            truncated: false,
            statements_executed: 0,
            elapsed_ms: 0,
            cancelled: true,
        }),
        Err(e) => Err(user_error(e)),
    }
}

/// Interrupt the running query, load or SCD2 run of a warehouse.
pub fn warehouse_cancel(name: String) -> Result<()> {
    if let Some(w) = state::get()?.warehouses.open.lock().get(&name) {
        w.interrupter.interrupt();
    }
    Ok(())
}

pub fn warehouse_create_schema(name: String, schema: String) -> Result<()> {
    open(&name)?
        .warehouse
        .lock()
        .create_schema(schema.trim())
        .map_err(user_error)
}

pub fn warehouse_drop_schema(name: String, schema: String) -> Result<()> {
    let target = format!("{name}.{schema}");
    crate::audit_log::record(
        "warehouse",
        "dropped a schema",
        &target,
        "",
        warehouse_drop_schema_unaudited(name, schema),
    )
}

fn warehouse_drop_schema_unaudited(name: String, schema: String) -> Result<()> {
    open(&name)?
        .warehouse
        .lock()
        .drop_schema(&schema)
        .map_err(user_error)
}

pub fn warehouse_create_table(
    name: String,
    schema: String,
    table: String,
    sql: String,
) -> Result<i64> {
    open(&name)?
        .warehouse
        .lock()
        .create_table_as(&schema, table.trim(), &sql)
        .map_err(user_error)
}

pub fn warehouse_create_view(
    name: String,
    schema: String,
    view: String,
    sql: String,
) -> Result<()> {
    open(&name)?
        .warehouse
        .lock()
        .create_view(&schema, view.trim(), &sql)
        .map_err(user_error)
}

/// Drop a table or view; for an external table only its definition. The UI
/// asks for confirmation first. Returns the kind dropped.
pub fn warehouse_drop_object(name: String, schema: String, object: String) -> Result<String> {
    let target = format!("{name}.{schema}.{object}");
    crate::audit_log::record(
        "warehouse",
        "dropped a table or view",
        &target,
        "",
        warehouse_drop_object_unaudited(name, schema, object),
    )
}

fn warehouse_drop_object_unaudited(name: String, schema: String, object: String) -> Result<String> {
    Ok(kind_token(
        open(&name)?
            .warehouse
            .lock()
            .drop_object(&schema, &object)
            .map_err(user_error)?,
    ))
}

pub fn warehouse_register_external(
    name: String,
    schema: String,
    object: String,
    location: String,
    format: String,
    hive_partitioning: bool,
) -> Result<WarehouseObjectDto> {
    let location = location.trim().to_string();
    let format = file_format(&format, &location)?;
    Ok(object_dto(
        open(&name)?
            .warehouse
            .lock()
            .register_external(&ExternalRequest {
                schema,
                name: object.trim().to_string(),
                location,
                format,
                hive_partitioning,
            })
            .map_err(user_error)?,
    ))
}

pub fn warehouse_load(
    name: String,
    req: WarehouseLoadRequestDto,
) -> Result<WarehouseLoadReportDto> {
    let mode = match req.mode.as_str() {
        "replace" => LoadMode::Replace,
        "append" => LoadMode::Append,
        "incremental" => {
            let w = req.watermark.trim();
            if w.is_empty() {
                bail!("choose the watermark column");
            }
            LoadMode::Incremental {
                watermark: w.to_string(),
            }
        }
        "merge" => LoadMode::Merge {
            keys: clean_list(req.keys),
            delete_missing: req.delete_missing,
        },
        other => bail!("unknown load mode {other:?}"),
    };
    let r = open(&name)?
        .warehouse
        .lock()
        .load(&LoadRequest {
            schema: req.schema,
            table: req.table.trim().to_string(),
            source: source(
                &req.source_kind,
                &req.source_path,
                &req.source_format,
                &req.source_sql,
            )?,
            mode,
            create_if_missing: req.create_if_missing,
        })
        .map_err(user_error)?;
    Ok(WarehouseLoadReportDto {
        created: r.created,
        rows_inserted: r.rows_inserted,
        rows_updated: r.rows_updated,
        rows_deleted: r.rows_deleted,
        watermark_before: r.watermark_before,
        watermark_after: r.watermark_after,
        elapsed_ms: r.elapsed_ms,
    })
}

pub fn warehouse_scd2(
    name: String,
    req: WarehouseScd2RequestDto,
) -> Result<WarehouseScd2ReportDto> {
    let as_of = req.as_of.trim();
    let r = open(&name)?
        .warehouse
        .lock()
        .scd2(&Scd2Request {
            schema: req.schema,
            table: req.table.trim().to_string(),
            source: source(
                &req.source_kind,
                &req.source_path,
                &req.source_format,
                &req.source_sql,
            )?,
            keys: clean_list(req.keys),
            tracked: clean_list(req.tracked),
            close_missing: req.close_missing,
            as_of: (!as_of.is_empty()).then(|| as_of.to_string()),
        })
        .map_err(user_error)?;
    Ok(WarehouseScd2ReportDto {
        created: r.created,
        inserted: r.inserted,
        versioned: r.versioned,
        closed: r.closed,
        unchanged: r.unchanged,
        as_of: r.as_of,
        elapsed_ms: r.elapsed_ms,
    })
}

pub fn warehouse_history(name: String, limit: u32) -> Result<Vec<WarehouseLoadDto>> {
    Ok(open(&name)?
        .warehouse
        .lock()
        .load_history(limit.clamp(1, 1000) as usize)
        .map_err(user_error)?
        .into_iter()
        .map(|h| WarehouseLoadDto {
            id: h.id,
            at: h.at,
            target: h.target,
            operation: h.operation,
            source: h.source,
            rows_inserted: h.rows_inserted,
            rows_updated: h.rows_updated,
            rows_deleted: h.rows_deleted,
            watermark: h.watermark,
            elapsed_ms: h.elapsed_ms,
        })
        .collect())
}

pub fn warehouse_backup(name: String) -> Result<WarehouseBackupDto> {
    Ok(backup(
        open(&name)?.warehouse.lock().backup().map_err(user_error)?,
    ))
}

pub fn warehouse_backups(name: String) -> Result<Vec<WarehouseBackupDto>> {
    Ok(open(&name)?
        .warehouse
        .lock()
        .backups()
        .map_err(user_error)?
        .into_iter()
        .map(backup)
        .collect())
}

/// Restore a backup; the current state is backed up first and returned.
/// The UI asks for confirmation first.
pub fn warehouse_restore(name: String, backup_id: String) -> Result<WarehouseBackupDto> {
    let target = name.clone();
    let detail = format!("backup {backup_id}");
    crate::audit_log::record(
        "warehouse",
        "restored a backup",
        &target,
        detail,
        warehouse_restore_unaudited(name, backup_id),
    )
}

fn warehouse_restore_unaudited(name: String, backup_id: String) -> Result<WarehouseBackupDto> {
    Ok(backup(
        open(&name)?
            .warehouse
            .lock()
            .restore(&backup_id)
            .map_err(user_error)?,
    ))
}

/// Delete one backup file. The UI asks for confirmation first.
pub fn warehouse_delete_backup(name: String, backup_id: String) -> Result<()> {
    let target = name.clone();
    let detail = format!("backup {backup_id}");
    crate::audit_log::record(
        "warehouse",
        "deleted a backup",
        &target,
        detail,
        warehouse_delete_backup_unaudited(name, backup_id),
    )
}

fn warehouse_delete_backup_unaudited(name: String, backup_id: String) -> Result<()> {
    open(&name)?
        .warehouse
        .lock()
        .delete_backup(&backup_id)
        .map_err(user_error)
}

pub fn warehouse_usage(name: String) -> Result<WarehouseUsageDto> {
    let u = open(&name)?.warehouse.lock().usage().map_err(user_error)?;
    Ok(WarehouseUsageDto {
        database_bytes: u.database_bytes as i64,
        wal_bytes: u.wal_bytes as i64,
        backup_bytes: u.backup_bytes as i64,
        backup_count: u.backup_count,
        block_size: u.block_size,
        used_blocks: u.used_blocks,
        free_blocks: u.free_blocks,
        tables: u
            .tables
            .into_iter()
            .map(|t| WarehouseTableUsageDto {
                schema: t.schema,
                name: t.name,
                estimated_rows: t.estimated_rows,
                approx_bytes: t.approx_bytes,
            })
            .collect(),
    })
}
