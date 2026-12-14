//! Update preferences and check scheduling.

use crate::version::Channel;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePreferences {
    pub check_on_startup: bool,
    pub channel: Channel,
    /// Minimum hours between automatic checks.
    pub frequency_hours: u32,
    pub skipped_versions: Vec<String>,
    /// "Remind me later" suppresses the notification until this time.
    pub remind_after: Option<DateTime<Utc>>,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            check_on_startup: true,
            channel: Channel::Stable,
            frequency_hours: 24,
            skipped_versions: Vec::new(),
            remind_after: None,
        }
    }
}

impl UpdatePreferences {
    /// Whether an *automatic* check is due. Manual checks bypass this.
    pub fn automatic_check_due(
        &self,
        now: DateTime<Utc>,
        last_check: Option<DateTime<Utc>>,
    ) -> bool {
        if !self.check_on_startup {
            return false;
        }
        match last_check {
            None => true,
            Some(t) => now - t >= Duration::hours(i64::from(self.frequency_hours.max(1))),
        }
    }

    /// Whether an available update may be shown as a notification now.
    pub fn may_notify(&self, now: DateTime<Utc>) -> bool {
        self.remind_after.is_none_or(|t| now >= t)
    }

    pub fn skip_version(&mut self, version: &str) {
        if !self.skipped_versions.iter().any(|v| v == version) {
            self.skipped_versions.push(version.to_string());
        }
    }

    pub fn remind_later(&mut self, now: DateTime<Utc>, hours: u32) {
        self.remind_after = Some(now + Duration::hours(i64::from(hours)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduling_rules() {
        let now = Utc::now();
        let mut p = UpdatePreferences::default();
        assert!(p.automatic_check_due(now, None));
        assert!(!p.automatic_check_due(now, Some(now - Duration::hours(1))));
        assert!(p.automatic_check_due(now, Some(now - Duration::hours(25))));
        p.check_on_startup = false;
        assert!(!p.automatic_check_due(now, None));
    }

    #[test]
    fn remind_and_skip() {
        let now = Utc::now();
        let mut p = UpdatePreferences::default();
        assert!(p.may_notify(now));
        p.remind_later(now, 24);
        assert!(!p.may_notify(now));
        assert!(p.may_notify(now + Duration::hours(25)));
        p.skip_version("1.1.0");
        p.skip_version("1.1.0");
        assert_eq!(p.skipped_versions, vec!["1.1.0"]);
    }
}
