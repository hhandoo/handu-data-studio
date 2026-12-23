//! What a DuckDB view reads, checked before the Connection Manager
//! previews it.
//!
//! A DuckDB file can come from someone else, and a view is SQL its author
//! wrote, which runs when the view is opened. A view can name a network
//! share in a file reader (`read_csv('\\host\share\x.csv')`, `FROM
//! '//host/share/x.csv'`): on Windows opening it signs in to `host` with the
//! user's hash (HDS-088). A connection is a full DuckDB session, where SQL
//! the user types may read files, so its file access is not turned off;
//! instead a preview (one click, no SQL typed) first reads the view's
//! definition with DuckDB's own parser ([`hds_file_engine::sql_guard`],
//! with every string literal checked) and refuses it when:
//!
//! - a string literal or a table name in it is not a local path
//!   ([`hds_core::local_path`]);
//! - a table function's positional argument is not a literal (or a list of
//!   literals), so the path is only known when it runs;
//! - it calls `query`/`query_table` (SQL or a name held in a string) or
//!   any macro of the file, scalar or table (a macro's body is not checked);
//! - a view it reads fails the same check (views are followed to any
//!   depth), or the definition cannot be read.
//!
//! Views over local files keep working, as DuckDB documents.

use crate::{ConnectorError, ConnectorResult};
use duckdb::Connection;
use hds_file_engine::sql_guard::{Literals, check_view};

/// Refuse to preview `schema.name` of `database` when it is a view whose
/// SQL (or that of a view it reads) can reach beyond this computer's disks.
/// Tables and unknown names pass: they run no stored SQL.
pub(crate) fn check_preview(
    conn: &Connection,
    database: &str,
    schema: &str,
    name: &str,
) -> ConnectorResult<()> {
    check_view(conn, database, schema, name, Literals::All).map_err(|why| {
        ConnectorError::Query(format!(
            "{name} is not previewed: {why}. The view may come from someone else's file; only views \
             that read tables or files on this computer are previewed"
        ))
    })
}
