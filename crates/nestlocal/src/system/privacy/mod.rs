//! Read-only privacy evidence. Configuration is separate from socket snapshots;
//! neither is an attestation of network isolation or Google account ownership.

mod boot_artwork;
mod configuration;
mod enforcement;
mod observation;

use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::thermostat::bridge::Bridge;

const INTERVAL: Duration = Duration::from_secs(60);
const STALE_AFTER: u64 = 180;

pub(crate) fn capability() -> Value {
    json!({"schema":1,"topic_suffix":"privacy","interval_seconds":INTERVAL.as_secs(),
        "stale_after_seconds":STALE_AFTER})
}

pub(crate) struct Monitor {
    configuration: configuration::Configuration,
    latest: Mutex<Option<Value>>,
    boot_id: Option<String>,
}

fn small_file(path: &str) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(257).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= 256).then(|| String::from_utf8(bytes).ok()).flatten()
}

fn boot_id(text: &str) -> Option<String> {
    let text = text.trim();
    (text.len() == 36
        && text.bytes().enumerate().all(
            |(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }
            },
        ))
    .then(|| text.to_ascii_lowercase())
}

fn uptime() -> Option<u64> {
    let text = small_file("/proc/uptime")?;
    let seconds: f64 = text.split_whitespace().next()?.parse().ok()?;
    (seconds.is_finite() && (0.0..=u64::MAX as f64).contains(&seconds)).then_some(seconds as u64)
}

/// A boot clock at its reset date must not look like a current measurement.
fn timestamp(time: SystemTime) -> Option<u64> {
    let seconds = time.duration_since(UNIX_EPOCH).ok()?.as_secs();
    (seconds >= 1_577_836_800).then_some(seconds)
}

impl Monitor {
    fn refresh(&self) {
        let sample_started_at = timestamp(SystemTime::now());
        let sample_uptime_seconds = uptime();
        let configuration = self.configuration.collect();
        let mut observation = observation::collect();
        let reported_at = timestamp(SystemTime::now());
        observation["sample_started_at"] = sample_started_at.into();
        observation["sampled_at"] = reported_at.into();
        observation["sample_uptime_seconds"] = sample_uptime_seconds.into();
        *self.latest.lock().unwrap() = Some(json!({
            "schema":1,"reported_at":reported_at,"uptime_seconds":uptime(),
            "boot_id":self.boot_id,"stale_after_seconds":STALE_AFTER,
            "clock_status":if reported_at.is_some() {"plausible"} else {"unset"},
            "configuration":configuration,"observation":observation,
        }));
    }
}

/// This timer never requests a wake or holds the unit awake. After suspend the
/// consumer must judge a retained report by age and device availability.
pub(crate) fn start(bridge: &Arc<Bridge>, config: &crate::flags::Config) {
    let monitor = Arc::new(Monitor {
        configuration: configuration::Configuration::new(config),
        latest: Mutex::new(None),
        boot_id: small_file("/proc/sys/kernel/random/boot_id").as_deref().and_then(boot_id),
    });
    if bridge.privacy.set(monitor.clone()).is_err() {
        return;
    }
    let bridge = Arc::downgrade(bridge);
    tokio::spawn(async move {
        loop {
            let reader = monitor.clone();
            if tokio::task::spawn_blocking(move || reader.refresh()).await.is_err() {
                return;
            }
            let Some(bridge) = bridge.upgrade() else { return };
            bridge.publish_privacy();
            drop(bridge);
            tokio::time::sleep(INTERVAL).await;
        }
    });
}

impl Bridge {
    pub(crate) fn publish_privacy(&self) {
        if let Some(monitor) = self.privacy.get() {
            if let Some(report) = monitor.latest.lock().unwrap().as_ref() {
                self.publish(&format!("{}/privacy", self.mqtt.base), true, report.to_string().as_bytes());
            } else {
                // Remove an earlier boot's retained evidence until this boot
                // has a sample; silence must not preserve apparently fresh facts.
                self.publish(&format!("{}/privacy", self.mqtt.base), true, b"");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_clock_and_invalid_boot_identity_stay_unknown() {
        assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(946_684_800)), None);
        assert_eq!(timestamp(UNIX_EPOCH + Duration::from_secs(1_800_000_000)), Some(1_800_000_000));
        assert_eq!(boot_id("account-secret-or-machine-serial"), None);
        assert_eq!(
            boot_id("00000000-1111-2222-3333-444444444444\n").as_deref(),
            Some("00000000-1111-2222-3333-444444444444")
        );
    }
}
