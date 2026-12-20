//! What notebooks read and wrote through the `hds` module, as the app saw
//! it (project migration 3, `lineage_observed`). One row per notebook,
//! direction and asset, with when it was first and last seen and how
//! often; never the code or SQL that did it.

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::catalog::keys;
use crate::error::{GovernanceError, GovernanceResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Read,
    Write,
}

impl Direction {
    pub fn token(self) -> &'static str {
        match self {
            Direction::Read => "read",
            Direction::Write => "write",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    /// The notebook's catalogue key.
    pub process: String,
    pub direction: Direction,
    /// The catalogue key of what was read or written.
    pub asset: String,
    /// How: `hds.table`, `hds.sql`, `hds.write (replace)`.
    pub detail: String,
    pub first_at: String,
    pub last_at: String,
    pub times: i64,
}

const MAX_DETAIL: usize = 200;

/// Records that `process` read or wrote `asset` now.
/// Whether an observation's tables were read from SQL text (`hds.sql`, a
/// notebook's SQL cell) rather than named exactly (`hds.table`,
/// `hds.write`). Such a link is shown as inferred. An exact observation is
/// kept over one from SQL.
pub fn read_from_sql(detail: &str) -> bool {
    detail.starts_with("hds.sql") || detail.starts_with("SQL cell")
}

pub fn record(
    conn: &Connection,
    process: &str,
    direction: Direction,
    asset: &str,
    detail: &str,
    now: DateTime<Utc>,
) -> GovernanceResult<()> {
    keys::check(process).map_err(GovernanceError::Invalid)?;
    keys::check(asset).map_err(GovernanceError::Invalid)?;
    let detail: String = detail
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DETAIL)
        .collect();
    let at = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    conn.execute(
        "INSERT INTO lineage_observed (process, direction, asset, detail, first_at, last_at, times)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5, 1)
         ON CONFLICT (process, direction, asset) DO UPDATE SET
           detail = CASE WHEN (excluded.detail LIKE 'hds.sql%' OR excluded.detail LIKE 'SQL cell%')
                          AND NOT (lineage_observed.detail LIKE 'hds.sql%' OR lineage_observed.detail LIKE 'SQL cell%')
                         THEN lineage_observed.detail ELSE excluded.detail END,
           last_at = excluded.last_at, times = times + 1",
        params![process, direction.token(), asset, detail, at],
    )?;
    Ok(())
}

/// Everything seen, oldest notebook first.
pub fn list(conn: &Connection) -> GovernanceResult<Vec<Observation>> {
    let mut stmt = conn.prepare(
        "SELECT process, direction, asset, detail, first_at, last_at, times
         FROM lineage_observed ORDER BY process, direction, asset",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (process, direction, asset, detail, first_at, last_at, times) = row?;
        let direction = match direction.as_str() {
            "read" => Direction::Read,
            "write" => Direction::Write,
            other => {
                return Err(GovernanceError::Invalid(format!(
                    "unknown lineage direction {other:?}"
                )));
            }
        };
        out.push(Observation {
            process,
            direction,
            asset,
            detail,
            first_at,
            last_at,
            times,
        });
    }
    Ok(out)
}

/// Forgets what was seen of `process` (a notebook that was deleted).
pub fn forget(conn: &Connection, process: &str) -> GovernanceResult<usize> {
    Ok(conn.execute(
        "DELETE FROM lineage_observed WHERE process = ?1",
        params![process],
    )?)
}
