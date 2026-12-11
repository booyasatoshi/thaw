//! Bounded, local BLE advertisements. Home Assistant owns decoding and identity.
//!
//! The radio worker shares the existing native BLE owner. This module never
//! pairs, resolves private addresses, or persists nearby-device observations.

pub mod radio;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const MAX_PENDING: usize = 128;
const MAX_AGE: Duration = Duration::from_secs(5);
const MAX_COMMAND: usize = 256;
static HUB: OnceLock<Mutex<Hub>> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);
static CONTINUOUS: AtomicBool = AtomicBool::new(false);
static DISCOVERY_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
// High bits are a revision; low bytes are a bounded status/reason pair.
static RADIO_STATE: AtomicU64 = AtomicU64::new(0);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    command_token: String,
    enabled: Option<bool>,
    discovery_seconds: Option<u16>,
}

struct Observation {
    address_type: u8,
    address: [u8; 6],
    data: Vec<u8>,
    rssi: u8,
    at: Duration,
    samples: u32,
}

struct Hub {
    path: PathBuf,
    supported: bool,
    prepared: bool,
    config: Config,
    discovery_until: Duration,
    status: &'static str,
    reason: Option<&'static str>,
    boot_id: String,
    command_token: String,
    connection: u32,
    radio_revision: u64,
    sequence: u64,
    pending: BTreeMap<([u8; 6], u8, Vec<u8>), Observation>,
    dropped: u64,
}

fn now() -> Duration {
    crate::sensor::boot_time()
}

fn published_at_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

impl Hub {
    fn new(path: PathBuf, supported: bool, prepared: bool) -> Self {
        use std::io::Read;
        let config = std::fs::File::open(&path)
            .ok()
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_COMMAND as u64 + 1).read_to_end(&mut bytes).ok()?;
                (bytes.len() <= MAX_COMMAND).then_some(bytes)
            })
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // CLOCK_BOOTTIME and PID distinguish daemon restarts without wall-clock
        // accuracy or leaking the kernel's host identifier.
        let boot_id = format!("{:x}-{:x}", std::process::id(), now().as_nanos());
        Self {
            path,
            supported,
            prepared,
            config,
            discovery_until: Duration::ZERO,
            status: "disabled",
            reason: None,
            boot_id,
            command_token: format!("{:016x}{:016x}", now().as_nanos() as u64, u64::from(std::process::id()) << 32),
            connection: 0,
            radio_revision: 0,
            sequence: 0,
            pending: BTreeMap::new(),
            dropped: 0,
        }
    }

    fn requested(&self, at: Duration) -> bool {
        self.config.enabled || self.discovery_until > at
    }

    fn enabled(&self, at: Duration) -> bool {
        self.supported && self.prepared && self.requested(at)
    }

    fn command(&mut self, bytes: &[u8], at: Duration) -> Result<(), &'static str> {
        if bytes.len() > MAX_COMMAND {
            return Err("beacon command is too large");
        }
        let command: Command = serde_json::from_slice(bytes).map_err(|_| "invalid beacon command")?;
        if command.command_token != self.command_token {
            return Err("beacon command belongs to an old connection");
        }
        if command.enabled.is_none() && command.discovery_seconds.is_none() {
            return Err("expected enabled or discovery_seconds");
        }
        if command.discovery_seconds.is_some_and(|seconds| seconds > 120) {
            return Err("discovery_seconds must be between 0 and 120");
        }
        if let Some(enabled) = command.enabled {
            if enabled != self.config.enabled {
                let config = Config { enabled };
                let bytes = serde_json::to_vec(&config).map_err(|_| "cannot encode beacon configuration")?;
                crate::system::durable::replace(&self.path, &bytes, 0o600)
                    .map_err(|_| "cannot save beacon configuration")?;
                self.config = config;
            }
        }
        if let Some(seconds) = command.discovery_seconds {
            self.discovery_until = at + Duration::from_secs(u64::from(seconds));
        }
        if !self.enabled(at) {
            self.pending.clear();
        }
        Ok(())
    }

    fn observe(&mut self, address_type: u8, address: [u8; 6], data: &[u8], rssi: u8, at: Duration) {
        if !self.enabled(at) || self.status != "scanning" || address_type > 1 || data.is_empty() || data.len() > 31 {
            return;
        }
        let key = (address, address_type, data.to_vec());
        if !self.pending.contains_key(&key) && self.pending.len() >= MAX_PENDING {
            // Evict the oldest observation, not the lexicographically first MAC.
            if let Some(oldest) =
                self.pending.iter().min_by_key(|(_, observation)| observation.at).map(|(k, _)| k.clone())
            {
                self.pending.remove(&oldest);
                self.dropped = self.dropped.saturating_add(1);
            }
        }
        let observation = self.pending.entry(key).or_insert_with(|| Observation {
            address_type,
            address,
            data: data.to_vec(),
            rssi,
            at,
            samples: 0,
        });
        observation.rssi = rssi;
        observation.at = at;
        observation.samples = observation.samples.saturating_add(1);
    }

    fn snapshot(&self, at: Duration) -> Value {
        let (status, reason) = if !self.supported {
            ("unavailable", Some("unsupported_hardware"))
        } else if !self.prepared {
            ("unavailable", Some("boot_opt_in_required"))
        } else if !self.requested(at) {
            ("disabled", None)
        } else {
            (self.status, self.reason)
        };
        json!({
            "schema": 1, "boot_id": self.boot_id, "supported": self.supported,
            "published_at_ms": published_at_ms(), "command_token": self.command_token,
            "prepared": self.prepared, "enabled": self.config.enabled,
            "status": status, "reason": reason,
            "discovery_remaining_s": self.discovery_until.saturating_sub(at).as_secs(),
            "rssi_source": "da14580_sdk5_estimate", "report_interval_ms": 1000,
            "dropped_observations": self.dropped
        })
    }

    fn batch(&mut self, at: Duration) -> Option<Value> {
        let pending = std::mem::take(&mut self.pending);
        if !self.enabled(at) || self.status != "scanning" {
            return None;
        }
        let observations: Vec<_> =
            pending
                .into_values()
                .filter_map(|observation| {
                    let age = at.saturating_sub(observation.at);
                    (age <= MAX_AGE).then(|| json!({
                "address": observation.address.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"),
                "address_type": if observation.address_type == 0 { "public" } else { "random" },
                "data_hex": observation.data.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                "rssi_raw": observation.rssi,
                // Dialog SDK5's documented raw RSSI conversion; explicitly an
                // estimate, not a calibrated range measurement.
                "rssi_dbm": (f64::from(observation.rssi) * 0.474 - 112.4).round() as i16,
                "age_ms": age.as_millis() as u64, "samples": observation.samples
            }))
                })
                .collect();
        if observations.is_empty() {
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        Some(json!({"schema": 1, "boot_id": self.boot_id, "sequence": self.sequence,
            "published_at_ms": published_at_ms(), "observations": observations}))
    }

    fn sync_radio(&mut self) {
        let radio = RADIO_STATE.load(Ordering::Acquire);
        if radio == self.radio_revision {
            return;
        }
        self.radio_revision = radio;
        self.pending.clear();
        self.status = match (radio >> 8) & 0xff {
            0 => "disabled",
            1 => "starting",
            2 => "scanning",
            3 => "paused",
            _ => "unavailable",
        };
        self.reason = match radio & 0xff {
            1 => Some("physical_sensors"),
            2 => Some("matter_commissioning"),
            3 => Some("boot_opt_in_required"),
            4 => Some("unsupported_hardware"),
            5 => Some("ownership_failed"),
            6 => Some("unsupported_firmware"),
            7 => Some("radio_error"),
            _ => None,
        };
    }
}

/// Called before the native PTY is prepared, even when the boot option is off.
pub fn initialize(path: PathBuf, prepared: bool) {
    let supported = crate::device::current().da14580().is_some();
    let hub = Hub::new(path, supported, prepared);
    READY.store(supported && prepared, Ordering::Release);
    CONTINUOUS.store(hub.config.enabled, Ordering::Release);
    let _ = HUB.set(Mutex::new(hub));
}

pub fn enabled() -> bool {
    READY.load(Ordering::Acquire)
        && (CONTINUOUS.load(Ordering::Acquire) || DISCOVERY_UNTIL_MS.load(Ordering::Acquire) > now().as_millis() as u64)
}

pub fn radio_state(status: &str, reason: Option<&str>) {
    let status = match status {
        "disabled" => 0,
        "starting" => 1,
        "scanning" => 2,
        "paused" => 3,
        _ => 4,
    };
    let reason = match reason {
        Some("physical_sensors") => 1,
        Some("matter_commissioning") => 2,
        Some("boot_opt_in_required") => 3,
        Some("unsupported_hardware") => 4,
        Some("ownership_failed") => 5,
        Some("unsupported_firmware") => 6,
        Some("radio_error") => 7,
        _ => 0,
    };
    let code = status << 8 | reason;
    let _ = RADIO_STATE.fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
        (old & 0xffff != code).then(|| (old & !0xffff).wrapping_add(1 << 16) | code)
    });
}

pub fn observe(address_type: u8, address: [u8; 6], data: &[u8], rssi_raw: u8) {
    if let Some(hub) = HUB.get() {
        // Flash fsync must never stall radio cancellation or Matter handoff.
        if let Ok(mut hub) = hub.try_lock() {
            hub.sync_radio();
            hub.observe(address_type, address, data, rssi_raw, now());
        }
    }
}

pub fn command(bytes: &[u8]) -> Result<(), &'static str> {
    let mut hub = HUB.get().ok_or("beacon receiver unavailable")?.lock().unwrap();
    hub.command(bytes, now())?;
    CONTINUOUS.store(hub.config.enabled, Ordering::Release);
    DISCOVERY_UNTIL_MS.store(hub.discovery_until.as_millis() as u64, Ordering::Release);
    Ok(())
}

/// A broker reconnect invalidates commands queued for the preceding session.
pub fn connected() {
    if let Some(hub) = HUB.get() {
        let mut hub = hub.lock().unwrap();
        hub.connection = hub.connection.wrapping_add(1);
        hub.command_token = format!(
            "{:016x}{:016x}",
            now().as_nanos() as u64,
            u64::from(std::process::id()) << 32 | u64::from(hub.connection)
        );
        hub.pending.clear();
    }
}

pub fn snapshot() -> Value {
    HUB.get().map_or_else(
        || json!({"schema": 1, "supported": false, "prepared": false, "enabled": false, "status": "unavailable", "reason": "unsupported_hardware"}),
        |hub| {
            let mut hub = hub.lock().unwrap();
            hub.sync_radio();
            hub.snapshot(now())
        },
    )
}

pub fn take_batch() -> Option<Value> {
    let mut hub = HUB.get()?.lock().unwrap();
    hub.sync_radio();
    hub.batch(now())
}

pub fn capability() -> Value {
    json!({"schema": 1, "advertisement_only": true, "stable_identity": "home_assistant", "rssi_source": "da14580_sdk5_estimate"})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(hub: &mut Hub, fields: Value, at: Duration) -> Result<(), &'static str> {
        let mut request = fields;
        request["command_token"] = hub.command_token.clone().into();
        hub.command(&serde_json::to_vec(&request).unwrap(), at)
    }

    fn enabled_hub(dir: &std::path::Path) -> Hub {
        let mut hub = Hub::new(dir.join("beacons.json"), true, true);
        send(&mut hub, json!({"enabled":true}), Duration::ZERO).unwrap();
        hub.status = "scanning";
        hub
    }

    #[test]
    fn discovery_expires_without_persisting_sightings_or_continuous_opt_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = Hub::new(dir.path().join("beacons.json"), true, true);
        send(&mut hub, json!({"discovery_seconds":30}), Duration::ZERO).unwrap();
        assert!(hub.enabled(Duration::from_secs(29)));
        assert!(!hub.enabled(Duration::from_secs(30)));
        assert!(!hub.path.exists());
    }

    #[test]
    fn disabled_or_paused_observations_cannot_replay_as_presence() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = enabled_hub(dir.path());
        hub.observe(0, [1; 6], &[2, 1, 6], 150, Duration::ZERO);
        send(&mut hub, json!({"enabled":false}), Duration::from_secs(1)).unwrap();
        assert!(hub.batch(Duration::from_secs(1)).is_none());
        assert!(!Hub::new(hub.path, true, true).config.enabled);
    }

    #[test]
    fn batch_is_bounded_and_ages_from_observation_not_publish_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = enabled_hub(dir.path());
        for index in 0..200u8 {
            hub.observe(0, [index; 6], &[2, 1, 6], 150, Duration::from_secs(1));
        }
        assert_eq!(hub.pending.len(), MAX_PENDING);
        let batch = hub.batch(Duration::from_secs(3)).unwrap();
        assert_eq!(batch["observations"].as_array().unwrap().len(), MAX_PENDING);
        assert_eq!(batch["observations"][0]["age_ms"], 2000);
        assert_eq!(batch["observations"][0]["rssi_dbm"], -41);
        assert!(hub.batch(Duration::from_secs(3)).is_none());
        hub.observe(0, [1; 6], &[2, 1, 6], 150, Duration::ZERO);
        assert!(hub.batch(Duration::from_secs(6)).is_none());
    }

    #[test]
    fn commands_are_atomic_and_require_explicit_bounded_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = Hub::new(dir.path().join("beacons.json"), true, false);
        assert!(send(&mut hub, json!({"enabled":true,"discovery_seconds":121}), Duration::ZERO).is_err());
        assert!(!hub.config.enabled);
        assert!(send(&mut hub, json!({"enabled":true,"unknown":true}), Duration::ZERO).is_err());
        assert!(!hub.path.exists());
        send(&mut hub, json!({"enabled":true}), Duration::ZERO).unwrap();
        assert!(!hub.enabled(Duration::ZERO));
        assert_eq!(hub.snapshot(Duration::ZERO)["reason"], "boot_opt_in_required");
    }

    #[test]
    fn a_previous_connection_cannot_replay_a_discovery_request() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = Hub::new(dir.path().join("beacons.json"), true, true);
        let old = json!({"command_token":hub.command_token,"discovery_seconds":120});
        hub.command_token = "11111111111111111111111111111111".into();
        assert!(hub.command(&serde_json::to_vec(&old).unwrap(), Duration::ZERO).is_err());
        assert!(!hub.enabled(Duration::ZERO));
        assert!(hub.command(br#"{"enabled":true}"#, Duration::ZERO).is_err());
    }
}
