//! Login sessions and waking from sleep, for login and resume triggers
//! (ADR-0045).
//!
//! On Linux, sessions are read from systemd-logind's session files in
//! `/run/systemd/sessions`. Their format is logind's own and not a stable
//! interface, so a file that cannot be read is skipped, not trusted. Other
//! systems have no reader yet: login triggers there say so.

use std::path::PathBuf;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, TimeZone, Utc};

/// One login session of this user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginSession {
    /// logind's session id.
    pub id: String,
    pub started_at: DateTime<Utc>,
    /// Over the network (SSH and the like).
    pub remote: bool,
    /// `x11`, `wayland`, `tty` and so on.
    pub kind: String,
}

/// Where login sessions are read.
pub trait LoginSessions: Send + Sync {
    /// This user's sessions now.
    fn sessions(&self) -> Result<Vec<LoginSession>, String>;
}

/// The sessions systemd-logind keeps in `dir` for user `uid`.
pub struct LogindSessions {
    dir: PathBuf,
    uid: u32,
}

impl LogindSessions {
    pub fn new(dir: impl Into<PathBuf>, uid: u32) -> Self {
        Self {
            dir: dir.into(),
            uid,
        }
    }

    /// This process's user and logind's folder, on Linux.
    #[cfg(target_os = "linux")]
    pub fn system() -> Result<Self, String> {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata("/proc/self")
            .map_err(|e| format!("this process's user cannot be read: {e}"))?
            .uid();
        Ok(Self::new("/run/systemd/sessions", uid))
    }
}

impl LoginSessions for LogindSessions {
    fn sessions(&self) -> Result<Vec<LoginSession>, String> {
        let entries = std::fs::read_dir(&self.dir).map_err(|e| {
            format!(
                "login sessions cannot be read from {}: {e}",
                self.dir.display()
            )
        })?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            // Session files only: "<id>" without a dot (logind writes
            // "<id>.ref" pipes and temporary files beside them).
            let Some(id) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if id.contains('.') || !path.is_file() {
                continue;
            }
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Some(s) = parse_session(id, &text, self.uid)
            {
                out.push(s);
            }
        }
        out.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        Ok(out)
    }
}

/// Read one logind session file: `None` unless it is a user session of
/// `uid` with a start time.
pub fn parse_session(id: &str, text: &str, uid: u32) -> Option<LoginSession> {
    let mut owner = None;
    let mut class = None;
    let mut realtime = None;
    let mut remote = false;
    let mut kind = String::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "UID" => owner = value.parse::<u32>().ok(),
            "CLASS" => class = Some(value.to_string()),
            "REALTIME" => realtime = value.parse::<i64>().ok(),
            "REMOTE" => remote = value == "1",
            "TYPE" => kind = value.to_string(),
            _ => {}
        }
    }
    if owner != Some(uid) || class.as_deref() != Some("user") {
        return None;
    }
    let started_at = Utc.timestamp_micros(realtime?).single()?;
    Some(LoginSession {
        id: id.to_string(),
        started_at,
        remote,
        kind,
    })
}

/// The shortest sleep that counts as the computer having been asleep.
pub const RESUME_MIN_SLEEP: StdDuration = StdDuration::from_secs(90);

/// How long the computer slept between two looks, if it did: the wall
/// clock moved `wall` while the monotonic clock (which stops during sleep
/// on Linux and macOS) moved `monotonic`. A wall clock set forward by more
/// than [`RESUME_MIN_SLEEP`] looks the same and counts too.
pub fn slept(wall: Duration, monotonic: StdDuration) -> Option<StdDuration> {
    let wall = wall.to_std().ok()?;
    let gap = wall.checked_sub(monotonic)?;
    (gap >= RESUME_MIN_SLEEP).then_some(gap)
}

/// "3 h 10 min", "25 min", "2 days 4 h": how long the computer slept.
pub fn describe_span(d: StdDuration) -> String {
    let mins = d.as_secs() / 60;
    let (days, hours, m) = (mins / 1440, (mins / 60) % 24, mins % 60);
    match (days, hours, m) {
        (0, 0, m) => format!("{} min", m.max(1)),
        (0, h, 0) => format!("{h} h"),
        (0, h, m) => format!("{h} h {m} min"),
        (1, h, _) => format!("1 day {h} h"),
        (d, h, _) => format!("{d} days {h} h"),
    }
}
