//! SQL-condition triggers (ADR-0043): the query of a trigger, run through
//! the connections of the process that checks it. In the background
//! runtime those are only connections allowed for runs without the app;
//! in the app, connections it has open.
//!
//! The SQL must be one query that reads (checked for the connection's own
//! dialect before it runs), and it is asked for one row.

use std::path::Path;
use std::sync::Arc;

use hds_connectors::{ColumnMeta, ConnectorResult, RowSink};
use hds_file_engine::sql_refs::check_read_query;
use hds_governance::quality::dialect_of;
use hds_runtime::ConditionProbe;

use crate::activities::Connections;

/// Checks SQL conditions through `connections`.
pub struct SqlConditions {
    connections: Arc<dyn Connections>,
}

impl SqlConditions {
    pub fn new(connections: Arc<dyn Connections>) -> Self {
        Self { connections }
    }
}

impl SqlConditions {
    /// Check, where the connection can be reached now, that `sql` is one
    /// query that reads in the connection's dialect. `Ok(false)` when the
    /// connection cannot be reached, so the check is left to the first time
    /// the condition is checked (which reports a refusal in the trigger's
    /// events).
    pub fn check_query(&self, connection_id: &str, sql: &str) -> Result<bool, String> {
        let mut refused = None;
        let reached = self
            .connections
            .with_conn(connection_id, &mut |conn, _| {
                if let Err(e) = check_read_query(trimmed(sql), dialect_of(conn.driver())) {
                    refused = Some(format!("the condition's query is refused: {e}"));
                }
                Ok(serde_json::Value::Null)
            })
            .is_ok();
        match refused {
            Some(r) => Err(r),
            None => Ok(reached),
        }
    }
}

fn trimmed(sql: &str) -> &str {
    sql.trim()
        .trim_end_matches(|c: char| c == ';' || c.is_whitespace())
}

/// Keeps the first column of the first row.
struct First {
    value: Option<Option<String>>,
}

impl RowSink for First {
    fn columns(&mut self, _: &[ColumnMeta]) -> ConnectorResult<()> {
        Ok(())
    }

    fn row(&mut self, row: &[Option<String>]) -> ConnectorResult<()> {
        if self.value.is_none() {
            self.value = Some(row.first().cloned().flatten());
        }
        Ok(())
    }
}

impl ConditionProbe for SqlConditions {
    fn first_value(
        &self,
        _project: &Path,
        connection_id: &str,
        database: &str,
        sql: &str,
    ) -> Result<Option<String>, String> {
        let mut first = First { value: None };
        let mut refused = None;
        let outcome = self.connections.with_conn(connection_id, &mut |conn, _| {
            let sql = trimmed(sql);
            if let Err(e) = check_read_query(sql, dialect_of(conn.driver())) {
                refused = Some(format!("the condition's query is refused: {e}"));
                return Ok(serde_json::Value::Null);
            }
            let db = Some(database).filter(|d| !d.is_empty());
            // On their own lines, so a trailing comment cannot hide the
            // closing parenthesis; one row is all the database sends.
            let one = format!("SELECT * FROM (\n{sql}\n) hds_condition LIMIT 1");
            // The database refuses changes the query makes, where it can.
            conn.stream_query_read_only(db, &one, &mut first)?;
            Ok(serde_json::Value::Null)
        });
        if let Some(r) = refused {
            return Err(r);
        }
        outcome.map_err(|e| format!("the condition could not be checked: {e}"))?;
        Ok(first.value.flatten())
    }
}
