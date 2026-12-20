//! Maintenance windows: times of the week when a trigger's timed runs do
//! not start (ADR-0042).
//!
//! A window is a local time range in a time zone, on chosen weekdays. It
//! may cross midnight (22:00–02:00 belongs to the day it starts). What
//! happens to an occurrence due inside depends on the window's action:
//!
//! - [`WindowAction::Hold`] (the default): the trigger is not evaluated
//!   past the occurrence until the window ends, as if the computer were
//!   off. When it ends the occurrence is late, so the trigger's missed-run
//!   policy decides (by default the latest one runs once).
//! - [`WindowAction::Skip`]: the occurrence is recorded as skipped, with the
//!   window as the reason.
//!
//! Local times that do not exist (a DST gap) move forward an hour; times
//! that happen twice (a DST fold) take the earlier one for a start and the
//! later one for an end, so the window is never shorter than written.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

/// Most windows one trigger may have.
pub const MAX_WINDOWS: usize = 16;

/// What happens to an occurrence due inside a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowAction {
    #[default]
    Hold,
    Skip,
}

impl WindowAction {
    fn is_hold(&self) -> bool {
        *self == Self::Hold
    }
}

/// One maintenance window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceWindow {
    /// Shown in the history ("held by the backup window").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Weekdays the window starts on, `mon` … `sun`; empty for every day.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<String>,
    /// Local start, `HH:MM`.
    pub start: String,
    /// Local end, `HH:MM`; at or before `start`, the window ends the next day.
    pub end: String,
    /// IANA time zone of `start` and `end`.
    pub time_zone: String,
    #[serde(default, skip_serializing_if = "WindowAction::is_hold")]
    pub action: WindowAction,
}

/// A window checked once, ready to test instants against.
#[derive(Debug, Clone)]
pub struct CompiledWindow {
    pub name: String,
    pub action: WindowAction,
    days: Vec<Weekday>,
    start: NaiveTime,
    end: NaiveTime,
    tz: Tz,
}

fn day(s: &str) -> Option<Weekday> {
    Some(match s {
        "mon" => Weekday::Mon,
        "tue" => Weekday::Tue,
        "wed" => Weekday::Wed,
        "thu" => Weekday::Thu,
        "fri" => Weekday::Fri,
        "sat" => Weekday::Sat,
        "sun" => Weekday::Sun,
        _ => return None,
    })
}

fn clock_time(s: &str, what: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| format!("the window's {what} time \"{s}\" is not HH:MM"))
}

impl MaintenanceWindow {
    pub fn compile(&self) -> Result<CompiledWindow, String> {
        let start = clock_time(&self.start, "start")?;
        let end = clock_time(&self.end, "end")?;
        if start == end {
            return Err("a maintenance window needs different start and end times".into());
        }
        let tz: Tz = self
            .time_zone
            .parse()
            .map_err(|_| format!("\"{}\" is not a time zone", self.time_zone))?;
        let mut days = Vec::new();
        for d in &self.days {
            let w = day(d).ok_or_else(|| format!("\"{d}\" is not a day (mon … sun)"))?;
            if !days.contains(&w) {
                days.push(w);
            }
        }
        if self.name.chars().count() > 80 || self.name.chars().any(char::is_control) {
            return Err("a window's name is at most 80 characters on one line".into());
        }
        Ok(CompiledWindow {
            name: self.name.trim().to_string(),
            action: self.action,
            days,
            start,
            end,
            tz,
        })
    }
}

/// Check a trigger's windows; the message names the first problem.
pub fn compile_windows(windows: &[MaintenanceWindow]) -> Result<Vec<CompiledWindow>, String> {
    if windows.len() > MAX_WINDOWS {
        return Err(format!(
            "a trigger has at most {MAX_WINDOWS} maintenance windows"
        ));
    }
    windows.iter().map(MaintenanceWindow::compile).collect()
}

impl CompiledWindow {
    fn local(&self, date: NaiveDate, time: NaiveTime, earliest: bool) -> DateTime<Utc> {
        let naive = date.and_time(time);
        let pick = |n| {
            let r = self.tz.from_local_datetime(&n);
            if earliest { r.earliest() } else { r.latest() }
        };
        pick(naive)
            .or_else(|| pick(naive + Duration::hours(1)))
            .map_or_else(|| naive.and_utc(), |t| t.with_timezone(&Utc))
    }

    /// When the window holding `t` ends, or `None` when `t` is outside it.
    pub fn end_if_inside(&self, t: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let today = t.with_timezone(&self.tz).date_naive();
        // A window that crosses midnight may have started the day before.
        for start_day in [today - Duration::days(1), today] {
            if !self.days.is_empty() && !self.days.contains(&start_day.weekday()) {
                continue;
            }
            let end_day = if self.end <= self.start {
                start_day + Duration::days(1)
            } else {
                start_day
            };
            let from = self.local(start_day, self.start, true);
            let until = self.local(end_day, self.end, false);
            if from <= t && t < until {
                return Some(until);
            }
        }
        None
    }

    /// How the history names this window.
    pub fn label(&self) -> String {
        if self.name.is_empty() {
            format!(
                "the maintenance window {}–{}",
                self.start.format("%H:%M"),
                self.end.format("%H:%M")
            )
        } else {
            format!("the maintenance window \"{}\"", self.name)
        }
    }
}

/// The first window holding `t`, with when it ends.
pub fn window_at(
    windows: &[CompiledWindow],
    t: DateTime<Utc>,
) -> Option<(&CompiledWindow, DateTime<Utc>)> {
    windows
        .iter()
        .find_map(|w| w.end_if_inside(t).map(|end| (w, end)))
}

/// What a window does to an occurrence due at `t`, for previews and the
/// calendar ("held by the maintenance window … until …"), or `None`.
pub fn note_at(windows: &[CompiledWindow], t: DateTime<Utc>) -> Option<String> {
    window_at(windows, t).map(|(w, end)| match w.action {
        WindowAction::Hold => format!("held by {} until {}", w.label(), end.to_rfc3339()),
        WindowAction::Skip => format!("skipped: due in {}", w.label()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(days: &[&str], start: &str, end: &str, tz: &str) -> CompiledWindow {
        MaintenanceWindow {
            name: String::new(),
            days: days.iter().map(|d| (*d).to_string()).collect(),
            start: start.into(),
            end: end.into(),
            time_zone: tz.into(),
            action: WindowAction::Hold,
        }
        .compile()
        .expect("valid")
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("time")
            .with_timezone(&Utc)
    }

    #[test]
    fn windows_cover_their_days_and_cross_midnight() {
        // Sunday 22:00 to Monday 02:00, Berlin (UTC+1 in January).
        let w = window(&["sun"], "22:00", "02:00", "Europe/Berlin");
        // 2027-01-03 is a Sunday.
        assert_eq!(w.end_if_inside(at("2027-01-03T20:59:00Z")), None);
        assert_eq!(
            w.end_if_inside(at("2027-01-03T21:00:00Z")),
            Some(at("2027-01-04T01:00:00Z"))
        );
        assert_eq!(
            w.end_if_inside(at("2027-01-04T00:30:00Z")),
            Some(at("2027-01-04T01:00:00Z"))
        );
        assert_eq!(w.end_if_inside(at("2027-01-04T01:00:00Z")), None);
        // Saturday night is not in it.
        assert_eq!(w.end_if_inside(at("2027-01-02T22:00:00Z")), None);
        // Every day when no day is named.
        let daily = window(&[], "01:00", "03:00", "UTC");
        assert!(daily.end_if_inside(at("2027-01-06T02:00:00Z")).is_some());
    }

    #[test]
    fn dst_changes_never_shorten_a_window() {
        // 2027-03-28: Berlin skips 02:00–03:00. A window from 02:30 starts
        // at 03:30 local (01:30 UTC) and still ends at 04:00 (02:00 UTC).
        let gap = window(&[], "02:30", "04:00", "Europe/Berlin");
        assert_eq!(
            gap.end_if_inside(at("2027-03-28T01:30:00Z")),
            Some(at("2027-03-28T02:00:00Z"))
        );
        // 2027-10-31: 02:00–03:00 happens twice. A window to 02:30 ends at
        // the second 02:30 (01:30 UTC).
        let fold = window(&[], "01:00", "02:30", "Europe/Berlin");
        assert_eq!(
            fold.end_if_inside(at("2027-10-31T01:00:00Z")),
            Some(at("2027-10-31T01:30:00Z"))
        );
    }

    #[test]
    fn bad_windows_are_refused_with_the_reason() {
        let base = MaintenanceWindow {
            name: String::new(),
            days: vec![],
            start: "01:00".into(),
            end: "02:00".into(),
            time_zone: "UTC".into(),
            action: WindowAction::Skip,
        };
        let err = |f: &dyn Fn(&mut MaintenanceWindow)| {
            let mut w = base.clone();
            f(&mut w);
            w.compile().expect_err("refused")
        };
        assert_eq!(
            err(&|w| w.start = "25:00".into()),
            "the window's start time \"25:00\" is not HH:MM"
        );
        assert_eq!(
            err(&|w| w.end = "01:00".into()),
            "a maintenance window needs different start and end times"
        );
        assert_eq!(
            err(&|w| w.time_zone = "Mars/Base".into()),
            "\"Mars/Base\" is not a time zone"
        );
        assert_eq!(
            err(&|w| w.days = vec!["funday".into()]),
            "\"funday\" is not a day (mon … sun)"
        );
        assert!(
            compile_windows(&vec![base.clone(); MAX_WINDOWS + 1]).is_err(),
            "too many"
        );
        // The action defaults to hold and is left out when it is.
        let json = serde_json::to_string(&MaintenanceWindow {
            action: WindowAction::Hold,
            ..base
        })
        .expect("json");
        assert_eq!(json, r#"{"start":"01:00","end":"02:00","time_zone":"UTC"}"#);
    }
}
