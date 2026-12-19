//! Network policy.
//!
//! handu Data Studio is local-first. The only application-initiated network
//! traffic allowed is:
//!
//! 1. Connections to database servers the user explicitly configured.
//! 2. Database operations the user explicitly started.
//! 3. Checking the official GitHub Releases API for updates.
//! 4. Downloading an update after the user approved it.
//! 5. Git fetch, pull and push to a remote the user configured, when the user
//!    starts them (never in the background).
//!
//! Every subsystem that can open a socket must call [`NetworkPolicy::check`]
//! first. Offline mode blocks categories 3, 4 and 5 entirely. User-configured
//! database connections (1, 2) remain possible in offline mode only when the
//! user explicitly connects, because the user asked for that traffic; the
//! `block_database_connections` switch can forbid them as well.

use crate::error::{CoreError, CoreResult};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Why a subsystem wants to use the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NetworkPurpose {
    /// A user-initiated connection or query against a configured database.
    UserDatabaseConnection,
    /// Querying the GitHub Releases API for update metadata.
    UpdateCheck,
    /// Downloading an update artifact the user approved.
    UpdateDownload,
    /// A Git fetch, pull or push the user started, to a remote they configured.
    GitSync,
}

impl std::fmt::Display for NetworkPurpose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NetworkPurpose::UserDatabaseConnection => "database connections",
            NetworkPurpose::UpdateCheck => "update checks",
            NetworkPurpose::UpdateDownload => "update downloads",
            NetworkPurpose::GitSync => "Git sync",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkSettings {
    /// Offline mode: no application-initiated networking at all.
    pub offline_mode: bool,
    /// Also forbid user-initiated remote database connections.
    pub block_database_connections: bool,
    /// Whether update checks are allowed (user preference).
    pub update_checks_enabled: bool,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            offline_mode: false,
            block_database_connections: false,
            update_checks_enabled: true,
        }
    }
}

/// Shared, thread-safe network policy. Cloning shares the same state.
#[derive(Debug, Clone, Default)]
pub struct NetworkPolicy {
    inner: Arc<RwLock<NetworkSettings>>,
}

impl NetworkPolicy {
    pub fn new(settings: NetworkSettings) -> Self {
        Self {
            inner: Arc::new(RwLock::new(settings)),
        }
    }

    pub fn settings(&self) -> NetworkSettings {
        *self.inner.read()
    }

    pub fn update(&self, settings: NetworkSettings) {
        *self.inner.write() = settings;
    }

    /// Returns an error when the given purpose is not currently permitted.
    pub fn check(&self, purpose: NetworkPurpose) -> CoreResult<()> {
        let s = self.settings();
        let denied = |reason: &str| {
            Err(CoreError::NetworkDisabled {
                purpose: purpose.to_string(),
                reason: reason.to_string(),
            })
        };
        match purpose {
            NetworkPurpose::UserDatabaseConnection => {
                if s.block_database_connections {
                    return denied("remote database connections are blocked in settings");
                }
                Ok(())
            }
            NetworkPurpose::UpdateCheck => {
                if s.offline_mode {
                    return denied("offline mode is enabled");
                }
                if !s.update_checks_enabled {
                    return denied("update checks are disabled in settings");
                }
                Ok(())
            }
            NetworkPurpose::UpdateDownload | NetworkPurpose::GitSync => {
                if s.offline_mode {
                    return denied("offline mode is enabled");
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_mode_blocks_update_traffic() {
        let p = NetworkPolicy::new(NetworkSettings {
            offline_mode: true,
            ..Default::default()
        });
        assert!(p.check(NetworkPurpose::UpdateCheck).is_err());
        assert!(p.check(NetworkPurpose::UpdateDownload).is_err());
        assert!(p.check(NetworkPurpose::GitSync).is_err());
        // User-initiated database work is still the user's call.
        assert!(p.check(NetworkPurpose::UserDatabaseConnection).is_ok());
    }

    #[test]
    fn disabled_update_checks_still_allow_approved_download() {
        let p = NetworkPolicy::new(NetworkSettings {
            update_checks_enabled: false,
            ..Default::default()
        });
        assert!(p.check(NetworkPurpose::UpdateCheck).is_err());
        assert!(p.check(NetworkPurpose::UpdateDownload).is_ok());
    }

    #[test]
    fn database_block_is_respected() {
        let p = NetworkPolicy::default();
        p.update(NetworkSettings {
            block_database_connections: true,
            ..Default::default()
        });
        assert!(p.check(NetworkPurpose::UserDatabaseConnection).is_err());
    }
}
