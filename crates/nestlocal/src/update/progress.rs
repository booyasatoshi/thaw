//! Download byte counts and installation milestones. A percentage always
//! describes the transfer alone; signature checks and flash writes have no
//! invented overall percentage.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Progress {
    pub phase: String,
    pub bytes_received: u64,
    pub total_bytes: Option<u64>,
    pub download_percent: Option<f64>,
    /// Last actual bytes or installation milestone, independent of heartbeats.
    pub updated_at: u64,
    pub started_at: u64,
    #[serde(default)]
    pub reported_at: u64,
    pub target_version: Option<String>,
    pub detail: Option<String>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            phase: "idle".into(),
            bytes_received: 0,
            total_bytes: None,
            download_percent: None,
            updated_at: 0,
            started_at: 0,
            reported_at: 0,
            target_version: None,
            detail: None,
        }
    }
}

impl Progress {
    pub fn active(&self) -> bool {
        matches!(self.phase.as_str(), "downloading" | "verifying" | "installing" | "restarting")
    }

    pub fn load(path: &Path, installed: Option<&str>) -> Self {
        let mut previous = std::fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= 4096)
            .and_then(|_| std::fs::read(path).ok())
            .and_then(|data| serde_json::from_slice::<Self>(&data).ok())
            .unwrap_or_default();
        if previous.active() {
            let finished = previous.phase == "restarting"
                && previous.target_version.as_deref().is_some_and(|target| Some(target) == installed);
            previous.phase = if finished { "complete" } else { "interrupted" }.into();
            previous.detail = Some(if finished {
                "Thaw restarted into the requested version"
            } else {
                "The previous update ended before restart was confirmed; check the installed version before retrying"
            }.into());
            previous.updated_at = now();
        }
        previous
    }

    pub fn save(&self, path: &Path) {
        // Only milestones are persisted, rather than writing flash for every
        // received packet or liveness heartbeat.
        let data = serde_json::to_vec(self).expect("update progress serializes");
        if let Err(error) = crate::system::durable::replace(path, &data, 0o600) {
            crate::logf!("update: cannot preserve progress: {error}");
        }
    }
}
