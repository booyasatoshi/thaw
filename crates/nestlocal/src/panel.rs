//! Optional Home Assistant controller cards layered over the current thermostat.
//!
//! The card wire protocol remains compatible with the Plumage companion. Sensor
//! selection, thermostat commands and signed bundle updates use unfr0zen's
//! existing implementations.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::cloud::json::{sprint, truthy, Fields};
use crate::thermostat::bridge::Bridge;
use crate::{fields, logf, ui};

mod chime;
pub(crate) mod presence;

#[derive(Default)]
pub struct Panel {
    pub ui: Arc<ui::Ui>,
    enabled: AtomicBool,
    awake_until: Mutex<Option<Instant>>,
    chimes: Mutex<chime::History>,
}

impl Panel {
    pub fn enable(&self) {
        self.enabled.store(true, Ordering::Release);
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn holds_awake(&self) -> bool {
        self.enabled() && self.awake_until.lock().unwrap().is_some_and(|until| Instant::now() < until)
    }

    fn keep_awake(&self, seconds: u64) {
        let until = Instant::now() + Duration::from_secs(seconds.min(300));
        let mut kept = self.awake_until.lock().unwrap();
        if kept.is_none_or(|old| old < until) {
            *kept = Some(until);
        }
    }

    /// A panel command, or None when it belongs to the thermostat or updater.
    pub fn receive(&self, name: &str, payload: &[u8]) -> Option<Result<(), String>> {
        if !self.enabled() {
            return None;
        }
        let text = || String::from_utf8_lossy(payload).trim().to_owned();
        Some(match name {
            "ui" => self.ui.configure(payload),
            "alert" => self.ui.set_alert(payload),
            "greeting" => self.ui.set_greeting(payload),
            "alarm_result" => self.ui.set_alarm_result(payload),
            "glance_try" => self.ui.try_glance(payload),
            "focus" => self.ui.focus_order(payload),
            "screen_on" => crate::thermostat::commands::on_off(&text()).map(|on| self.ui.keep_on(on)),
            "screen_wake" => {
                self.ui.wake();
                self.keep_awake(30);
                Ok(())
            }
            "configuration_applied" => self.chimes.lock().unwrap().receive(payload, Instant::now()).map(|play| {
                if play {
                    self.ui.configuration_chime();
                }
            }),
            "resume_cards" => {
                crate::health::resume_cards();
                Ok(())
            }
            name if name.starts_with("art/") => self.ui.set_art(&name[4..], payload),
            _ => return None,
        })
    }

    pub fn capabilities(&self) -> Value {
        json!({
            "cards": self.enabled(), "theme_selection": false,
            "focus": self.enabled(), "heat_control": false, "acting": false,
            "paired_sensors": true, "hot_water_demand": false,
            "artwork": self.enabled(), "area_photos": self.enabled(),
            "themes": [],
            "visual_packs": self.enabled(), "renderer_api": 1,
            "native_background_image": true,
            "glance_line_artwork": true,
            "direct_primary_controls": true,
            "photo_foreground_outline": true,
            "privacy_report": crate::system::privacy::capability(),
            "ble_beacons": crate::beacons::capability(),
            "configuration_chime": self.enabled().then(|| json!({"schema":1,"command":"configuration_applied"})),
            "device_use": self.enabled().then(|| json!({"schema":1,"field":"device_use",
                "request_field":"device_use_request_id","state_topic":"ui/device_use",
                "values":["unassigned","controller","thermostat"],"persistent":true,"controller_display":true})),
            "greeting": self.enabled().then(|| json!({"schema":1,"command":"greeting","max_text_chars":80,
                "max_ttl_ms":10000,"duration_ms":4000})),
            "visual_pack_limits": {"max_bytes":1048576,"chunk_bytes":16384,"max_installed":4,"session_seconds":300},
        })
    }
}

/// Replaying these retained commands could repeat an old notification or timer.
pub fn transient_command(name: &str) -> bool {
    matches!(
        name,
        "alert"
            | "greeting"
            | "alarm_result"
            | "focus"
            | "glance_try"
            | "screen_wake"
            | "visual_pack"
            | "configuration_applied"
    )
}

/// Native presence processing supplies timely sensor diagnostics and wakes
/// the display. The Gen 3 additionally supports a native Farsight screen.
fn farsight_fields(device: &Fields, generation: u8) -> Fields {
    let mut fields = Fields::new();
    if generation == 3 && device.get("farsight_screen").and_then(Value::as_str) == Some("none") {
        fields.insert("farsight_screen".into(), "target_temp".into());
    }
    if device.get("should_wake_on_approach").and_then(Value::as_bool) == Some(false) {
        fields.insert("should_wake_on_approach".into(), true.into());
    }
    fields
}

impl Bridge {
    /// Native presence is enabled by default on every unit. Panel settings
    /// choose what shows, including explicitly keeping the display dark.
    pub(crate) fn keep_farsight(&self) {
        let key = format!("device.{}", self.serial);
        let Some(device) = self.store.get(&key) else { return };
        let fields = farsight_fields(&device.value, crate::device::current().generation);
        if !fields.is_empty() {
            logf!("panel: keeping native presence sensors enabled");
            self.store.merge(&key, &fields, 0, 0, false);
        }
    }

    pub(crate) fn publish_panel(&self) {
        if !self.panel.enabled() {
            return;
        }
        self.publish(&format!("{}/ui/protocol", self.mqtt.base), true, ui::PROTOCOL.to_string().as_bytes());
        self.publish(&format!("{}/ui/theme", self.mqtt.base), true, b"");
        self.publish(
            &format!("{}/ui/visual_pack", self.mqtt.base),
            true,
            self.panel.ui.visual_pack_status().to_string().as_bytes(),
        );
        if let Some(status) = self.panel.ui.device_use_status() {
            ui::Sender::device_use_changed(self, &status);
        }
        self.publish(
            &format!("{}/ui/capabilities", self.mqtt.base),
            true,
            self.panel.capabilities().to_string().as_bytes(),
        );
    }
}

impl ui::Sender for Bridge {
    fn device_use_changed(&self, status: &Value) {
        self.publish(&format!("{}/ui/device_use", self.mqtt.base), true, status.to_string().as_bytes());
    }

    fn screen_woke(&self) {
        Bridge::screen_woke(self);
    }

    fn firmware_update(&self) -> Option<crate::update::Progress> {
        self.updates().map(|updates| updates.progress())
    }

    fn power(&self) -> crate::system::power::Reading {
        self.power.reading()
    }

    fn send(&self, command: &ui::Command) {
        logf!("panel: {}", command.logged());
        self.publish(&format!("{}/ui/command", self.mqtt.base), false, command.payload().to_string().as_bytes());
    }

    fn clicks(&self) -> bool {
        self.store
            .get(&format!("device.{}", self.serial))
            .is_none_or(|dev| sprint(dev.value.get("click_sound")) != "off")
    }

    fn nest(&self) -> Option<Fields> {
        let buckets = self.buckets();
        let (dev, shared) = (buckets.get("device")?, buckets.get("shared")?);
        // Use the live bridge state, including the selected real or virtual
        // sensor, rather than reconstructing temperature from the previous controller implementation.
        let mut state = self.state(dev, shared);
        let (brightness, automatic) = crate::nlclient::brightness::reported(dev, self.brightness.shown());
        state.insert("screen_brightness".into(), brightness.map_or(Value::Null, Value::from));
        state.insert("screen_brightness_auto".into(), automatic.into());
        state.insert(
            "wifi_ip".into(),
            crate::system::arp::address("wlan0").map(|address| address.to_string()).unwrap_or_default().into(),
        );
        for name in ["can_heat", "can_cool"] {
            state.insert(name.into(), truthy(shared.get(name)).into());
        }
        for name in ["has_hot_water_control", "has_fan", "has_heat_pump", "has_aux_heat", "has_emer_heat"] {
            state.insert(name.into(), truthy(dev.get(name)).into());
        }
        state.insert("fan_capabilities".into(), dev.get("fan_capabilities").cloned().unwrap_or(Value::Null));
        state.insert("acting".into(), true.into());
        if let Some(updates) = self.updates() {
            let update = updates.state();
            state.insert("version".into(), update["installed_version"].clone());
            let newer = update["latest_version"]
                .as_str()
                .filter(|latest| Some(*latest) != update["installed_version"].as_str());
            state.insert("update".into(), newer.map_or(Value::Null, Value::from));
        }
        Some(state)
    }

    fn nest_command(&self, name: &str, arg: &str) {
        if name == "update" {
            if let (Some(updates), Some(request)) = (self.updates(), crate::update::request(arg)) {
                updates.install(request);
            }
            return;
        }
        self.command(&format!("{}/set/{name}", self.mqtt.base), arg.as_bytes());
        if matches!(name, "screen_brightness" | "screen_brightness_auto") {
            self.nudge_nlclient();
        }
    }

    fn nudge_nlclient(&self) {
        self.store.merge(
            &format!("device.{}", self.serial),
            &fields! {"thaw_panel_keeper" => chrono::Utc::now().timestamp_millis()},
            0,
            0,
            false,
        );
    }

    fn visual_pack_changed(&self, status: &Value) {
        self.publish(&format!("{}/ui/visual_pack", self.mqtt.base), true, status.to_string().as_bytes());
    }

    fn ui_frames(&self, slowest_ms: u32, typical_ms: f32) {
        let payload = json!({"slowest": slowest_ms, "typical": (typical_ms * 10.0).round() / 10.0});
        self.publish(&format!("{}/ui/frames", self.mqtt.base), true, payload.to_string().as_bytes());
    }

    fn focus(&self, state: &str) {
        self.publish(&format!("{}/focus", self.mqtt.base), true, state.as_bytes());
    }

    fn focus_event(&self, event: &str) {
        self.publish(&format!("{}/focus/event", self.mqtt.base), false, json!({"event": event}).to_string().as_bytes());
    }

    fn keep_awake(&self, seconds: u64) {
        self.panel.keep_awake(seconds);
    }
}

impl crate::health::Report for Bridge {
    fn memory(&self, reading: &crate::health::Reading, faults: u64, level: crate::health::Level, paused: bool) {
        let value = json!({"own_kb": reading.own_kb, "free_kb": reading.free_kb,
            "faults": faults, "level": level.name(), "cards_paused": paused});
        self.publish(&format!("{}/memory", self.mqtt.base), true, value.to_string().as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thermostat::bridge::tests::test_bridge;

    #[test]
    fn local_settings_use_reported_equipment_without_enabling_missing_wires() {
        let bridge = test_bridge();
        bridge.store.merge(
            "device.S",
            &fields! {
                "has_fan" => true, "fan_capabilities" => "stage1", "has_heat_pump" => true,
                "has_aux_heat" => true, "has_emer_heat" => false, "heatpump_savings" => "off",
                "heat_pump_aux_threshold" => 10.0, "heat_pump_aux_threshold_enabled" => false
            },
            0,
            0,
            true,
        );
        bridge.store.merge("shared.S", &fields! {"can_heat" => true, "target_temperature_type" => "heat"}, 0, 0, true);
        let state = crate::ui::Sender::nest(bridge.as_ref()).unwrap();
        assert_eq!(state["has_heat_pump"], true);
        assert_eq!(state["has_aux_heat"], true);
        assert_eq!(state["has_emer_heat"], false);
        assert_eq!(state["fan_capabilities"], "stage1");
        assert_eq!(state["heat_pump_aux_threshold"], 10.0);
        assert_eq!(state["heat_pump_aux_threshold_enabled"], false);
        assert!(bridge.apply("panel", "emer_heat_enable", "ON").is_err());
    }

    #[test]
    fn farsight_policy_only_repairs_disabled_gen_3_fields() {
        let disabled = fields! {"farsight_screen" => "none", "should_wake_on_approach" => false};
        assert_eq!(
            farsight_fields(&disabled, 3),
            fields! {"farsight_screen" => "target_temp", "should_wake_on_approach" => true}
        );
        for generation in [1, 2, 4] {
            assert_eq!(farsight_fields(&disabled, generation), fields! {"should_wake_on_approach" => true});
        }
        for device in [Fields::new(), fields! {"farsight_screen" => "digital_clock", "should_wake_on_approach" => true}]
        {
            assert!(farsight_fields(&device, 3).is_empty(), "enabled or absent native preferences stay untouched");
        }
    }

    #[test]
    fn cards_are_opt_in_and_do_not_claim_sensor_or_update_commands() {
        let panel = Panel::default();
        assert!(panel.receive("ui", br#"{"cards":[]}"#).is_none());
        panel.enable();
        assert!(panel.receive("ui", br#"{"cards":[]}"#).unwrap().is_ok());
        for command in ["update", "paired_sensor", "external_temperature", "theme_install", "theme"] {
            assert!(panel.receive(command, b"anything").is_none(), "{command}");
        }
    }

    #[test]
    fn invalid_cards_and_images_do_not_panic_or_change_thermostat_state() {
        let bridge = test_bridge();
        bridge.panel.enable();
        for (name, payload) in [
            ("ui", b"{".as_slice()),
            ("art/camera.front", b"not an image".as_slice()),
            ("screen_on", b"not a boolean".as_slice()),
        ] {
            assert!(bridge.panel.receive(name, payload).unwrap().is_err(), "{name}");
        }
        assert!(bridge.store.all().is_empty());
    }

    #[test]
    fn card_commands_leave_paired_sensor_settings_untouched() {
        let bridge = test_bridge();
        let key = "rcs_settings.S";
        let paired = fields! {"associated_rcs_sensors" => json!(["kryptonite.REAL"]),
        "active_rcs_sensors" => json!(["kryptonite.REAL"])};
        bridge.store.merge(key, &paired, 0, 0, false);
        bridge.panel.enable();
        bridge.command("nestlocal/S/set/ui", br#"{"cards":[]}"#);
        bridge.command("nestlocal/S/set/ui_theme", b"Aurora");
        assert_eq!(bridge.store.get(key).unwrap().value, paired);
    }

    #[test]
    fn transient_commands_exclude_saved_configuration_and_artwork() {
        for name in ["alert", "greeting", "alarm_result", "focus", "glance_try", "screen_wake"] {
            assert!(transient_command(name));
        }
        for name in ["ui", "ui_theme", "art/media_player.tv", "update", "paired_sensor"] {
            assert!(!transient_command(name));
        }
    }
}
