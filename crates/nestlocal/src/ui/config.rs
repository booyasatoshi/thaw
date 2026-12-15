//! The last validated controller configuration is local recovery state. It
//! contains display policy and reported card values, never queued commands.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::model::Cards;

pub(super) const PATH: &str = "/media/data/thaw-controller-config.json";
const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_FILE: usize = MAX_PAYLOAD + 256;
const SNAPSHOT_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Payload(Vec<u8>);

impl Payload {
    pub(super) fn parse(bytes: &[u8], colours: &mut HashMap<String, [u8; 3]>) -> Result<(Self, Cards), String> {
        if bytes.len() > MAX_PAYLOAD {
            return Err("controller configuration exceeds storage limit".into());
        }
        let mut value: Value = if bytes.iter().all(u8::is_ascii_whitespace) {
            serde_json::json!({})
        } else {
            serde_json::from_slice(bytes).map_err(|error| error.to_string())?
        };
        // A malformed lock must never become a known, unlocked policy.
        if let Some(lock) = value.get("settings_lock").filter(|lock| !lock.is_null()) {
            let valid = lock.get("salt").and_then(Value::as_str).is_some()
                && lock.get("length").and_then(Value::as_u64).is_some_and(|length| (1..=12).contains(&length))
                && lock
                    .get("hash")
                    .and_then(Value::as_str)
                    .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
            if !valid {
                return Err("invalid controller Settings lock".into());
            }
        }
        let mut cards = Cards::parse(bytes)?;
        cards.keep_colours(colours);
        // Keep the same remembered off-light colours across a restart as
        // ordinary configure updates do, without serializing decoded art.
        if let Some(rows) = value.get_mut("cards").and_then(Value::as_array_mut) {
            for row in rows {
                if row.get("kind").and_then(Value::as_str) != Some("lights") {
                    continue;
                }
                if let Some(lights) = row.get_mut("lights").and_then(Value::as_array_mut) {
                    for light in lights {
                        if let Some(rgb) = light.get("id").and_then(Value::as_str).and_then(|id| colours.get(id)) {
                            light["rgb"] = serde_json::json!(rgb);
                        }
                    }
                }
            }
        }
        let bytes = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_PAYLOAD {
            return Err("controller configuration exceeds storage limit".into());
        }
        Ok((Self(bytes), cards))
    }

    fn encoded(&self) -> Vec<u8> {
        let hash = digest(&self.0);
        let mut bytes = format!("{{\"version\":1,\"sha256\":\"{hash}\",\"payload\":").into_bytes();
        bytes.extend_from_slice(&self.0);
        bytes.push(b'}');
        bytes
    }

    /// Policy and card identity changes need durable recovery immediately;
    /// frequent reported values may share the next periodic snapshot.
    fn policy(&self) -> Value {
        let value: Value = serde_json::from_slice(&self.0).expect("validated controller payload");
        let mut policy = serde_json::Map::new();
        for key in [
            "settings_lock",
            "show_settings",
            "show_thermostat",
            "thermostat",
            "thermostat_limits",
            "thermostat_name",
            "presence",
            "wake",
            "card_idle",
            "dim_off",
            "alert_sound",
        ] {
            policy.insert(key.into(), value[key].clone());
        }
        let identities = value["cards"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|card| {
                let lights = |key: &str| {
                    card[key].as_array().into_iter().flatten().map(|light| light["id"].clone()).collect::<Vec<_>>()
                };
                serde_json::json!({"kind":card["kind"],"id":card["id"],"name":card["name"],
                "lights":lights("lights"),"members":lights("members")})
            })
            .collect::<Vec<_>>();
        policy.insert("cards".into(), Value::Array(identities));
        Value::Object(policy)
    }
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    sha256: String,
    payload: Value,
}

fn load(path: &Path) -> Result<Option<(Payload, Cards)>, String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || metadata.len() > MAX_FILE as u64 {
        return Err("invalid controller configuration file".into());
    }
    use std::os::unix::fs::PermissionsExt;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err("controller configuration file is not private".into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() > MAX_FILE {
        return Err("controller configuration exceeds storage limit".into());
    }
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    let payload = serde_json::to_vec(&saved.payload).map_err(|error| error.to_string())?;
    if saved.version != 1 || digest(&payload) != saved.sha256 {
        return Err("controller configuration integrity check failed".into());
    }
    Payload::parse(&payload, &mut HashMap::new()).map(Some)
}

/// Disabled until the real UI starts, so host previews and model users do
/// not read or write a thermostat's persistent state.
#[derive(Default)]
pub(super) struct Store {
    path: Option<PathBuf>,
    latest: Option<Payload>,
    durable: Option<Payload>,
    durable_policy: Option<Value>,
    saved_at: Option<Instant>,
}

impl Store {
    /// A live configuration received before startup always wins over disk.
    pub(super) fn activate(&mut self, path: &Path) -> Result<Option<Cards>, String> {
        if self.path.is_some() {
            return Ok(None);
        }
        self.path = Some(path.into());
        if let Some(payload) = self.latest.clone() {
            self.update(payload)?;
            return Ok(None);
        }
        let loaded = load(path)?;
        Ok(loaded.map(|(payload, cards)| {
            self.latest = Some(payload.clone());
            self.durable_policy = Some(payload.policy());
            self.saved_at = Some(Instant::now());
            self.durable = Some(payload);
            cards
        }))
    }

    /// Identical payloads never rewrite flash. State-only changes write at
    /// most once per minute; policy changes save immediately. Failed writes
    /// remain retryable on redelivery without the snapshot throttle.
    pub(super) fn update(&mut self, payload: Payload) -> Result<bool, String> {
        self.latest = Some(payload.clone());
        if self.durable.as_ref() == Some(&payload) {
            return Ok(false);
        }
        let Some(path) = &self.path else { return Ok(false) };
        let policy = payload.policy();
        if self.durable_policy.as_ref() == Some(&policy)
            && self.saved_at.is_some_and(|saved| saved.elapsed() < SNAPSHOT_INTERVAL)
        {
            return Ok(false);
        }
        let pending = PathBuf::from(format!("{}.partial", path.display()));
        // Do not reuse a leftover file with wider permissions or a symlink.
        let saved = (|| {
            match std::fs::remove_file(&pending) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            crate::system::durable::replace(path, &payload.encoded(), 0o600)
        })();
        if let Err(error) = saved {
            self.durable = None;
            self.durable_policy = None;
            self.saved_at = None;
            // An older cache could have a less restrictive PIN/visibility
            // policy. Invalidate it if the authoritative update cannot save.
            let _ = std::fs::remove_file(&pending);
            let invalidated = match std::fs::remove_file(path) {
                Ok(()) => path
                    .parent()
                    .and_then(|parent| std::fs::File::open(parent).ok())
                    .is_some_and(|dir| dir.sync_all().is_ok()),
                Err(remove) => remove.kind() == std::io::ErrorKind::NotFound,
            };
            return Err(format!("{error}; old configuration invalidated: {invalidated}"));
        }
        self.durable = Some(payload);
        self.durable_policy = Some(policy);
        self.saved_at = Some(Instant::now());
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::machine::{Effect, Input, Machine, Mode, Slot};
    use crate::ui::Ui;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    fn locked() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "cards":[{"kind":"media","id":"media_player.a","name":"First"},
                     {"kind":"media","id":"media_player.b","name":"Second"}],
            "show_thermostat":false,"show_settings":true,"wake":1,
            "settings_lock":{"salt":"salt","hash":digest(b"salt1234"),"length":4}
        }))
        .unwrap()
    }

    #[test]
    fn offline_restart_restores_cards_and_protected_settings_without_replaying_commands() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controller.json");
        let live = Ui::default();
        live.restore_configuration(&path);
        live.configure(&locked()).unwrap();
        live.set_alert(br#"{"id":"temporary","title":"Do not replay"}"#).unwrap();

        let cold = Ui::default();
        cold.restore_configuration(&path);
        assert!(cold.configured.load(std::sync::atomic::Ordering::Acquire));
        let (_, cards) = cold.snapshot();
        assert!(!cards.show_thermostat());
        assert!(cards.settings_lock().unwrap().accepts("1234"));
        assert!(!cards.settings_lock().unwrap().accepts("4321"));
        assert!(cold.alert.lock().unwrap().1.is_none(), "notifications are not recovery configuration");
        let now = Instant::now();
        let mut machine = Machine::new(now);
        let mut effects = Vec::new();
        machine.set_cards(cards, &mut effects);
        machine.set_active(true, now, &mut effects);
        assert_eq!(machine.deck(), [Slot::Card(0), Slot::Card(1), Slot::Settings]);
        machine.mode = Mode::Chooser(2);
        machine.input(Input::Press, now, true, &mut effects);
        assert!(matches!(machine.mode, Mode::SettingsPad { .. }), "offline Settings still asks for the saved PIN");
        assert!(!effects.iter().any(|effect| matches!(effect, Effect::Send(_))));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "atomic write leaves no pending file");
    }

    #[test]
    fn retained_updates_replace_saved_visibility_and_empty_retained_payload_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controller.json");
        let live = Ui::default();
        live.restore_configuration(&path);
        live.configure(br#"{"show_settings":false,"show_thermostat":false,"cards":[]}"#).unwrap();
        let cold = Ui::default();
        cold.restore_configuration(&path);
        let mut machine = Machine::new(Instant::now());
        machine.set_cards(cold.snapshot().1, &mut Vec::new());
        assert!(machine.deck().is_empty(), "hidden Settings and thermostat stay hidden offline");
        live.configure(&locked()).unwrap();
        let updated = Ui::default();
        updated.restore_configuration(&path);
        assert!(updated.snapshot().1.settings_lock().is_some());
        live.configure(b"").unwrap();
        let cleared = Ui::default();
        cleared.restore_configuration(&path);
        assert_eq!(cleared.snapshot().1, Cards::default());
        assert!(cleared.configured.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn corrupt_incomplete_oversized_and_invalid_security_caches_leave_policy_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controller.json");
        let payload = Payload::parse(&locked(), &mut HashMap::new()).unwrap().0;
        let intact = payload.encoded();
        let mut wrong_hash: Value = serde_json::from_slice(&intact).unwrap();
        wrong_hash["sha256"] = Value::String("0".repeat(64));
        let mut wrong_version: Value = serde_json::from_slice(&intact).unwrap();
        wrong_version["version"] = serde_json::json!(2);
        let malformed_lock = Payload(br#"{"settings_lock":{"salt":"s","hash":"bad","length":0}}"#.to_vec());
        for bytes in [
            b"{}".to_vec(),
            intact[..intact.len() - 1].to_vec(),
            serde_json::to_vec(&wrong_hash).unwrap(),
            serde_json::to_vec(&wrong_version).unwrap(),
            malformed_lock.encoded(),
            vec![b' '; MAX_FILE + 1],
        ] {
            crate::system::durable::replace(&path, &bytes, 0o600).unwrap();
            let cold = Ui::default();
            cold.restore_configuration(&path);
            assert!(!cold.configured.load(std::sync::atomic::Ordering::Acquire));
            let machine = Machine::new(Instant::now());
            assert!(!machine.deck().contains(&Slot::Settings));
        }
        crate::system::durable::replace(&path, &intact, 0o600).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load(&path).is_err(), "a cache containing Settings policy must be private");
        let live = Ui::default();
        assert!(live.configure(&vec![b' '; MAX_PAYLOAD + 1]).is_err());
        assert!(live.configure(br#"{"settings_lock":{"salt":"s","hash":"bad","length":0}}"#).is_err());
        assert!(!live.configured.load(std::sync::atomic::Ordering::Acquire));
    }

    #[test]
    fn identical_retained_payloads_do_not_rewrite_flash_and_early_live_policy_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controller.json");
        let mut store = Store::default();
        store.activate(&path).unwrap();
        let first = Payload::parse(br#"{"cards":[],"show_settings":false}"#, &mut HashMap::new()).unwrap().0;
        let repeated = Payload::parse(br#"{ "show_settings": false, "cards": [] }"#, &mut HashMap::new()).unwrap().0;
        assert!(store.update(first).unwrap());
        assert!(!store.update(repeated).unwrap());
        let early = Ui::default();
        early.configure(&locked()).unwrap();
        early.restore_configuration(&path);
        assert!(early.snapshot().1.settings_lock().is_some(), "disk cannot replace live MQTT policy");
        let cold = Ui::default();
        cold.restore_configuration(&path);
        assert_eq!(cold.snapshot().1, early.snapshot().1);
    }

    #[test]
    fn remembered_off_light_colour_survives_an_offline_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("controller.json");
        let live = Ui::default();
        live.restore_configuration(&path);
        live.configure(br#"{"cards":[{"kind":"lights","lights":[{"id":"light.a","on":true,"rgb":[10,20,30]}]}]}"#)
            .unwrap();
        live.configuration.lock().unwrap().saved_at = Some(Instant::now() - SNAPSHOT_INTERVAL);
        live.configure(br#"{"cards":[{"kind":"lights","lights":[{"id":"light.a","on":false}]}]}"#).unwrap();
        let cold = Ui::default();
        cold.restore_configuration(&path);
        assert_eq!(cold.snapshot().1, live.snapshot().1);
        assert_eq!(cold.colours.lock().unwrap().get("light.a"), Some(&[10, 20, 30]));
    }
}
