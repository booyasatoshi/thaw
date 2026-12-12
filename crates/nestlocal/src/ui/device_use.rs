//! An explicit display-use choice, independent of native heating configuration.

use std::io::{self, Read, Write};
use std::path::Path;

use ring::rand::SecureRandom;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(super) const PATH: &str = "/media/data/thaw-device-use";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DeviceUse {
    #[default]
    Unassigned,
    Controller,
    Thermostat,
}

fn load(path: &Path) -> DeviceUse {
    let mut text = String::new();
    let read = std::fs::File::open(path).and_then(|file| {
        if file.metadata()?.len() > 32 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "display use too long"));
        }
        file.take(32).read_to_string(&mut text)
    });
    match read.ok().map(|_| text.trim()) {
        Some("controller") => DeviceUse::Controller,
        Some("thermostat") => DeviceUse::Thermostat,
        _ => DeviceUse::Unassigned,
    }
}

fn save(path: &Path, mode: DeviceUse) -> io::Result<()> {
    let pending = path.with_extension("pending");
    let text = serde_json::to_string(&mode).unwrap();
    let mut file = std::fs::File::create(&pending)?;
    writeln!(file, "{}", text.trim_matches('"'))?;
    file.sync_all()?;
    std::fs::rename(pending, path)?;
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

pub(super) fn suppresses_warning(mode: DeviceUse, attached: Option<bool>, legacy_cards: bool) -> bool {
    match mode {
        DeviceUse::Controller => attached == Some(false),
        DeviceUse::Thermostat => false,
        DeviceUse::Unassigned => legacy_cards,
    }
}

pub(super) struct State {
    pub mode: DeviceUse,
    pub generation: u64,
    pub request_id: Option<String>,
    boot_id: String,
    revision: u64,
    applied: Option<(DeviceUse, Option<String>, Option<bool>, &'static str)>,
    report: Option<Value>,
}

impl Default for State {
    fn default() -> Self {
        let mut bytes = [0u8; 16];
        let boot_id = if ring::rand::SystemRandom::new().fill(&mut bytes).is_ok() {
            bytes.iter().map(|byte| format!("{byte:02x}")).collect()
        } else {
            format!(
                "{:032x}",
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos()
            )
        };
        Self {
            mode: load(Path::new(PATH)),
            generation: 1,
            request_id: None,
            boot_id,
            revision: 0,
            applied: None,
            report: None,
        }
    }
}

impl State {
    pub fn configure(&mut self, mode: Option<DeviceUse>, request_id: Option<&str>) -> Result<(), String> {
        self.configure_at(Path::new(PATH), mode, request_id)
    }

    fn configure_at(&mut self, path: &Path, mode: Option<DeviceUse>, request_id: Option<&str>) -> Result<(), String> {
        let Some(mode) = mode else {
            return if request_id.is_some() { Err("device use request needs its mode".into()) } else { Ok(()) };
        };
        if request_id.is_some_and(|id| {
            id.is_empty()
                || id.len() > 64
                || !id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
        }) {
            return Err("device use needs a short request id".into());
        }
        if mode != self.mode || !path.exists() {
            save(path, mode).map_err(|_| "device use could not be saved")?;
        }
        if mode != self.mode || self.request_id.as_deref() != request_id {
            self.mode = mode;
            self.request_id = request_id.map(str::to_owned);
            self.generation = self.generation.wrapping_add(1);
        }
        Ok(())
    }

    pub fn applied(
        &mut self,
        mode: DeviceUse,
        request_id: Option<String>,
        attached: Option<bool>,
        warning: &'static str,
    ) -> Value {
        let key = (mode, request_id.clone(), attached, warning);
        if self.applied.as_ref() != Some(&key) {
            self.revision = self.revision.saturating_add(1);
            self.applied = Some(key);
        }
        let published =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let value = json!({"schema":1,"device_use":mode,"request_id":request_id,"revision":self.revision,
            "boot_id":self.boot_id,"published_at_ms":published,"backplate_attached":attached,"off_base_warning":warning});
        self.report = Some(value.clone());
        value
    }

    pub fn report(&self) -> Option<Value> {
        self.report.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_controller_suppression_requires_confirmed_detachment() {
        for attached in [None, Some(true), Some(false)] {
            assert_eq!(suppresses_warning(DeviceUse::Controller, attached, true), attached == Some(false));
            assert!(!suppresses_warning(DeviceUse::Thermostat, attached, true));
            assert!(suppresses_warning(DeviceUse::Unassigned, attached, true));
            assert!(!suppresses_warning(DeviceUse::Unassigned, attached, false));
        }
    }

    #[test]
    fn applied_reports_echo_current_intent_and_count_policy_changes_only() {
        let mut state = State::default();
        let first = state.applied(DeviceUse::Controller, Some("intent-1".into()), None, "native");
        let repeat = state.applied(DeviceUse::Controller, Some("intent-1".into()), None, "native");
        assert_eq!(first["revision"], repeat["revision"]);
        assert_eq!(first["request_id"], "intent-1");
        assert!(first["backplate_attached"].is_null());
        let next = state.applied(DeviceUse::Controller, Some("intent-2".into()), Some(false), "suppressed");
        assert_eq!(next["revision"].as_u64(), first["revision"].as_u64().map(|n| n + 1));
        assert_eq!(first["boot_id"], next["boot_id"]);
        assert_eq!(next["device_use"], "controller");
        assert!(next["published_at_ms"].as_u64().is_some());
    }

    #[test]
    fn explicit_display_use_survives_restart_and_absent_fields_do_not_reset_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("use");
        let mut state = State::default();
        state.configure_at(&path, Some(DeviceUse::Controller), Some("choose-1")).unwrap();
        assert_eq!(load(&path), DeviceUse::Controller);
        let generation = state.generation;
        state.configure_at(&path, None, None).unwrap();
        assert_eq!(state.mode, DeviceUse::Controller);
        state.configure_at(&path, Some(DeviceUse::Controller), Some("choose-2")).unwrap();
        assert!(state.generation > generation, "a new same-role intent gets an acknowledgement");
        assert!(state.configure_at(&path, Some(DeviceUse::Thermostat), Some("bad request")).is_err());
        assert_eq!(load(&path), DeviceUse::Controller);
        state.configure_at(&path, Some(DeviceUse::Unassigned), Some("reset")).unwrap();
        assert_eq!(load(&path), DeviceUse::Unassigned);
    }
}
