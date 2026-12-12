//! Independent attachment, native wiring and electrical observations.
//! A saved equipment capability is not a measurement of connected equipment.

use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::cloud::json::{truthy, Fields};

const FRESH_MS: i64 = 90_000;

#[derive(Clone, Debug, Default)]
struct Evidence {
    attached: Option<bool>,
    attached_at: i64,
    revision: u64,
    wires: Option<bool>,
    wires_source: Option<&'static str>,
    wires_at: Option<i64>,
    input: Option<(f64, i64)>,
    pins: Option<String>,
    raw_wires: Option<String>,
}

fn evidence() -> &'static Mutex<Evidence> {
    static EVIDENCE: OnceLock<Mutex<Evidence>> = OnceLock::new();
    EVIDENCE.get_or_init(Mutex::default)
}

pub fn attachment(attached: Option<bool>) {
    let mut e = evidence().lock().unwrap();
    if e.attached != attached {
        *e = Evidence {
            attached,
            attached_at: chrono::Utc::now().timestamp_millis(),
            revision: e.revision.wrapping_add(1),
            ..Evidence::default()
        };
    } else {
        e.attached = attached;
    }
}

/// Only an actual native PUT field is accepted here, never a persisted server
/// bucket or initial cached subscribe. Native emits hvac_wires on wire changes.
pub fn native_update(fields: &Fields) {
    let Some(wires) = fields.get("hvac_wires").and_then(Value::as_str) else { return };
    let mut e = evidence().lock().unwrap();
    if e.attached != Some(true) {
        return;
    }
    e.wires = Some(!wires.trim().is_empty());
    e.wires_source = Some("native_device.hvac_wires");
    e.wires_at = Some(chrono::Utc::now().timestamp_millis());
    e.raw_wires = Some(wires.to_owned());
    e.revision = e.revision.wrapping_add(1);
}

/// A terminal report is stable until another report or an attachment edge.
/// Unknown attachment does not establish a current connection to that base.
pub fn physical_wires() -> Option<bool> {
    let e = evidence().lock().unwrap();
    (e.attached == Some(true)).then_some(e.wires).flatten()
}

fn fresh(at: i64, now: i64) -> bool {
    at <= now && now - at <= FRESH_MS
}

fn timestamp(line: &str) -> Option<i64> {
    let end = line.find(" nlclient[")?;
    // Native diagnostic timestamps use UTC, as in the presence observer.
    // Do not reinterpret an old line as a fresh sample.
    let stamp = line.get(..26.min(end))?;
    chrono::NaiveDateTime::parse_from_str(stamp.trim(), "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .map(|at| at.and_utc().timestamp_millis())
}

/// The source prints voltage units explicitly; no integer ADC scaling is
/// guessed. Bounded native diagnostic lines can restore recent observations.
pub fn line(line: &str) {
    let now = chrono::Utc::now().timestamp_millis();
    let Some(at) = timestamp(line).filter(|at| fresh(*at, now)) else { return };
    if let Some((_, report)) = line.split_once("backplate controller: state ") {
        let Some((_, voltage)) = report.split_once(", vi ") else { return };
        let Some((voltage, _)) = voltage.split_once('V') else { return };
        let Some(input) = voltage.parse::<f64>().ok().filter(|v| v.is_finite() && (0.0..=100.0).contains(v)) else {
            return;
        };
        let Some((_, pins)) = report.split_once("; pins ") else { return };
        let Some((pins, wires)) = pins.split_once(", wires ") else { return };
        let Some(wires_value) = u32::from_str_radix(wires.trim(), 16).ok() else { return };
        if u32::from_str_radix(pins.trim(), 16).is_err() {
            return;
        }
        let mut e = evidence().lock().unwrap();
        if at < e.attached_at {
            return;
        }
        e.input = Some((input, at));
        e.revision = e.revision.wrapping_add(1);
        if e.attached != Some(true) {
            return;
        }
        e.wires = Some(wires_value != 0);
        e.wires_source = Some("native_diagnostic.wires");
        e.wires_at = Some(at);
        e.pins = Some(pins.trim().to_owned());
        e.raw_wires = Some(wires.trim().to_owned());
    } else if let Some((_, wires)) = line.split_once("backplate connections manager: wires changed is:") {
        let wires: Option<Vec<_>> = wires
            .trim()
            .trim_matches(['(', ')'])
            .split_whitespace()
            .map(|wire| u8::from_str_radix(wire, 16).ok())
            .collect();
        let Some(wires) = wires.filter(|wires| wires.len() == 13 && wires.iter().all(|wire| *wire <= 1)) else {
            return;
        };
        let mut e = evidence().lock().unwrap();
        if e.attached != Some(true) || at < e.attached_at {
            return;
        }
        e.wires = Some(wires.iter().any(|wire| *wire == 1));
        e.wires_source = Some("native_diagnostic.wires_changed");
        e.wires_at = Some(at);
        e.raw_wires = Some(wires.iter().map(|wire| format!("{wire:02x}")).collect::<Vec<_>>().join(" "));
        e.revision = e.revision.wrapping_add(1);
    }
}

/// Changes, including expiry, must publish even when USB supply is stable.
pub fn revision() -> u64 {
    let now = chrono::Utc::now().timestamp_millis();
    let mut e = evidence().lock().unwrap();
    if e.input.is_some_and(|(_, at)| !fresh(at, now)) {
        e.input = None;
        e.revision = e.revision.wrapping_add(1);
    }
    e.revision
}

pub fn input_voltage() -> Option<f64> {
    let now = chrono::Utc::now().timestamp_millis();
    evidence().lock().unwrap().input.filter(|(_, at)| fresh(*at, now)).map(|(value, _)| value)
}

/// No wire terminals or a measured zero input can establish no backplate
/// supply. A nonzero input alone does not establish a usable HVAC supply.
pub fn backplate_supply(attached: Option<bool>) -> Option<bool> {
    if attached == Some(false) || physical_wires() == Some(false) || input_voltage() == Some(0.0) {
        Some(false)
    } else {
        None
    }
}

pub fn fields(dev: &Fields, sh: &Fields, power: super::power::Reading) -> Fields {
    let e = evidence().lock().unwrap().clone();
    let wires = (power.backplate == Some(true)).then_some(e.wires).flatten();
    let input = input_voltage();
    let mut kinds = Vec::new();
    if truthy(dev.get("has_heat_pump")) {
        kinds.push("Heat pump".to_owned());
    } else if truthy(sh.get("can_heat")) {
        let source = dev.get("heater_source").and_then(Value::as_str).filter(|s| !s.is_empty() && *s != "unknown");
        kinds.push(source.map_or_else(|| "Heating".to_owned(), |source| format!("{source} heating")));
    }
    if truthy(sh.get("can_cool")) {
        kinds.push("Cooling".to_owned());
    }
    if truthy(dev.get("has_hot_water_control")) {
        kinds.push("Hot water".to_owned());
    }
    let equipment = (!kinds.is_empty()).then(|| kinds.join(" + "));
    let fact = |source: &str, reason: &str| json!({"source":source,"reason":reason});
    let mut out = Fields::new();
    out.insert("backplate_attached".into(), power.backplate.into());
    out.insert("usb_power".into(), power.usb.into());
    out.insert("backplate_input_voltage".into(), input.into());
    out.insert("hvac_wiring_detected".into(), wires.into());
    out.insert("equipment_type".into(), equipment.clone().into());
    out.insert("hardware_evidence".into(), json!({
        "schema":1,
        "backplate_attached": fact(crate::device::current().power.backplate,
            if power.backplate.is_some() {"Logical attachment signal; does not establish wiring or power"} else {"Attachment signal unavailable"}),
        "usb_power":fact(crate::device::current().power.usb,
            if power.usb.is_some() {"Kernel VBUS supply report; does not identify a cable or charging rate"} else {"USB supply report unavailable"}),
        "external_power":fact("kernel USB supply and independent native electrical evidence",
            "Attachment is never treated as power; unknown when backplate supply cannot be established"),
        "backplate_input_voltage":fact("native diagnostic vi (V)",
            if input.is_some() {"Measured input voltage; does not certify equipment operation"} else {"No native voltage sample within 90 seconds"}),
        "hvac_wiring_detected":fact(e.wires_source.unwrap_or("native wiring reports"),
            if wires.is_some() {"Current-session native terminal report; does not certify equipment operation"} else {"No current attached-base terminal report"}),
        "equipment_type":fact("native device/shared equipment capabilities",
            if equipment.is_some() {"Reported configuration; does not prove connected or powered equipment"} else {"Native equipment type not reported"}),
        "battery_level":fact(if power.battery_voltage_mv.is_some() {"kernel Battery voltage_now (microvolts)"} else {"native device battery_level (V)"},
            "Battery terminal voltage can include charging boost; it is not measured capacity"),
        "battery":fact("kernel capacity when available, otherwise settled voltage estimate",
            if power.battery.last_estimate {"Retained last battery estimate"} else {"Voltage estimates are approximate; Full requires hardware Full status"}),
        "backplate_temperature":fact("native device backplate_temperature (C)",
            "Built-in sensor report; native field name does not establish physical base attachment"),
        "wires_observed_at_ms":e.wires_at,"raw_pins":e.pins,"raw_wires":e.raw_wires,
        "native_hvac_wires":dev.get("hvac_wires"),"native_hvac_pins":dev.get("hvac_pins"),
        "wiring_error":dev.get("wiring_error"),"error_code":dev.get("error_code")
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_native_voltage_and_current_attachment_wiring_without_guessing_units() {
        attachment(Some(true));
        let stamp = chrono::Utc::now().format("%Y-%m-%d %H:%M:%S%.6f");
        line(&format!("{stamp} S nlclient[1:bckpla] (2) backplate controller: state 0, flags 06, vi 0V, vo 0.02V; px0 03, vb 3.844V; sw 00/00, p2 00; voc 0V; pins 00, wires 00"));
        assert_eq!(input_voltage(), Some(0.0));
        assert_eq!(physical_wires(), Some(false));
        assert_eq!(backplate_supply(Some(true)), Some(false));
        line(&format!("{stamp} S nlclient[1:bckpla] (2) backplate controller: state 1, flags 00, vi 26.375V, vo 0V; pins 01, wires 01"));
        assert_eq!(input_voltage(), Some(26.375), "native V is not millivolts");
        assert_eq!(physical_wires(), Some(true));
        assert_eq!(backplate_supply(Some(true)), None, "voltage alone does not certify a usable supply");
        line(&format!("{stamp} S nlclient[1:bckpla] (2) backplate controller: state 1, flags 00, vi NaNV, vo 0V; pins 00, wires 00"));
        assert_eq!(input_voltage(), Some(26.375), "malformed values do not replace a valid sample");
        attachment(Some(false));
        assert_eq!(physical_wires(), None);
        assert_eq!(input_voltage(), None);
        native_update(&crate::fields! {"hvac_wires"=>""});
        attachment(Some(true));
        assert_eq!(physical_wires(), None, "off-base and previous attachment reports cannot qualify a new base");
        native_update(&crate::fields! {"hvac_wires"=>"Rh,W1"});
        assert_eq!(physical_wires(), Some(true));
        native_update(&crate::fields! {"hvac_wires"=>""});
        assert_eq!(physical_wires(), Some(false));
        attachment(None);
    }

    #[test]
    fn old_future_and_malformed_diagnostics_cannot_become_current_evidence() {
        assert!(fresh(100, 100));
        assert!(!fresh(0, FRESH_MS + 1));
        assert!(!fresh(101, 100));
        assert_eq!(timestamp("not a diagnostic timestamp"), None);
        assert_eq!(
            timestamp("2026-12-12 01:02:03.123456 S nlclient[1:a] message"),
            Some(
                chrono::NaiveDate::from_ymd_opt(2026, 12, 12)
                    .unwrap()
                    .and_hms_micro_opt(1, 2, 3, 123456)
                    .unwrap()
                    .and_utc()
                    .timestamp_millis()
            )
        );
    }
}
