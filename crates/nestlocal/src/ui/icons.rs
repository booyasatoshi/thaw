//! Icons by Home Assistant's names for them (utils/icons.py builds the set).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

static DEFLATED: &[u8] = include_bytes!("icons.deflate");

/// An icon: its SVG path and the side of its square viewBox, 24 (MDI's
/// 0 0 24 24) or 960 (Material Symbols' 0 -960 960 960).
#[derive(Clone, Debug, PartialEq)]
pub struct Icon {
    pub path: Cow<'static, str>,
    pub box_size: f32,
}

fn all() -> &'static HashMap<&'static str, Icon> {
    static ICONS: OnceLock<HashMap<&'static str, Icon>> = OnceLock::new();
    ICONS.get_or_init(|| {
        let text = miniz_oxide::inflate::decompress_to_vec(DEFLATED).unwrap_or_default();
        let text: &'static str = Box::leak(String::from_utf8(text).unwrap_or_default().into_boxed_str());
        text.lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let (name, size, path) = (parts.next()?, parts.next()?, parts.next()?);
                Some((name, Icon { path: Cow::Borrowed(path), box_size: size.parse().ok()? }))
            })
            .collect()
    })
}

/// Home Assistant's icon `name` if it is one this carries, else the
/// default for the entity's domain (light, switch, ...).
pub fn lookup(name: &str, entity: &str) -> Option<Icon> {
    lookup_named(name, entity, "")
}

/// An entity's explicit icon wins. With no supported icon, its name can
/// distinguish a porch lamp, a garage door or a speaker from a generic
/// domain glyph. Callers with a friendly name can supply it as `label`.
pub fn lookup_named(name: &str, entity: &str, label: &str) -> Option<Icon> {
    if let Some(icon) = super::visual_pack::active().and_then(|pack| pack.glyph(name)) {
        return Some(icon);
    }
    let icons = all();
    if let Some(icon) = icons.get(name) {
        return Some(icon.clone());
    }
    // A filled Material Symbol this lacks: its outline.
    if let Some((prefix, rest)) = name.split_once(':') {
        if prefix.starts_with("m3") && prefix.ends_with('f') {
            if let Some(icon) = icons.get(format!("{}:{rest}", &prefix[..prefix.len() - 1]).as_str()) {
                return Some(icon.clone());
            }
        }
    }
    let domain = entity.split('.').next().unwrap_or_default();
    let hint = format!("{entity} {label} {name}").to_lowercase();
    let has = |words: &[&str]| hint.split(|c: char| !c.is_alphanumeric()).any(|part| words.contains(&part));
    let named = match domain {
        "light" | "lights" => {
            if has(&["outdoor", "outdoors", "outside", "porch", "garden", "patio", "deck", "landscape"]) {
                Some("mdi:outdoor-lamp")
            } else if has(&["fan"]) {
                Some("mdi:ceiling-fan-light")
            } else if has(&["desk", "reading", "table"]) {
                Some("mdi:desk-lamp")
            } else if has(&["floor", "standing"]) {
                Some("mdi:floor-lamp-outline")
            } else if has(&["strip", "led"]) {
                Some("mdi:led-strip-variant")
            } else if has(&["string", "fairy", "christmas"]) {
                Some("mdi:string-lights")
            } else if has(&["ceiling", "downlight", "spot", "spots"]) {
                Some("mdi:ceiling-light-outline")
            } else if has(&["lamp", "lamps", "bedside"]) {
                Some("mdi:lamp-outline")
            } else {
                None
            }
        }
        "cover" => {
            if has(&["garage"]) {
                Some("mdi:garage-variant")
            } else if has(&["gate"]) {
                Some("mdi:gate")
            } else if has(&["curtain", "curtains", "drape", "drapes"]) {
                Some("mdi:curtains")
            } else if has(&["door"]) {
                Some("mdi:door-sliding")
            } else if has(&["blind", "blinds"]) {
                Some("mdi:blinds-horizontal")
            } else {
                Some("mdi:window-shutter")
            }
        }
        "fan" if has(&["ceiling"]) => Some("mdi:ceiling-fan"),
        "media_player" if has(&["tv", "television"]) => Some("mdi:television"),
        "media_player" if has(&["soundbar"]) => Some("mdi:soundbar"),
        "switch" | "input_boolean" | "button" | "sensor" | "binary_sensor" => {
            if has(&["doorbell"]) {
                Some("mdi:doorbell")
            } else if has(&["garage"]) {
                Some("mdi:garage-variant")
            } else if has(&["gate"]) {
                Some("mdi:gate")
            } else if has(&["door", "entry"]) {
                Some("mdi:door-closed")
            } else if has(&["window", "windows"]) {
                Some("mdi:window-closed")
            } else if has(&["fan"]) {
                Some("mdi:fan")
            } else if has(&["speaker", "music", "audio"]) {
                Some("mdi:speaker")
            } else if has(&["tv", "television"]) {
                Some("mdi:television")
            } else if has(&["kettle"]) {
                Some("mdi:kettle")
            } else if has(&["coffee"]) {
                Some("mdi:coffee-maker")
            } else if has(&["temperature", "thermometer"]) {
                Some("mdi:thermometer")
            } else if has(&["humidity"]) {
                Some("mdi:water-percent")
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(icon) = named.and_then(|key| icons.get(key)) {
        return Some(icon.clone());
    }
    let fallback = match domain {
        "light" => "mdi:lightbulb",
        "switch" | "input_boolean" => "mdi:toggle-switch-variant",
        "fan" => "mdi:fan",
        "climate" => "mdi:thermostat",
        "media_player" => "mdi:speaker",
        "cover" => "mdi:window-shutter",
        "lock" => "mdi:lock-outline",
        "alarm_control_panel" => "mdi:shield-home-outline",
        "camera" => "mdi:cctv",
        "scene" => "mdi:palette",
        "script" | "button" | "input_button" => "mdi:play-circle-outline",
        "vacuum" => "mdi:robot-vacuum",
        "humidifier" => "mdi:air-humidifier",
        "lights" => "mdi:lightbulb-group",
        "settings" => "mdi:cog",
        "back" => "mdi:arrow-left",
        // A notification whose icon this doesn't carry: its bell, not nothing.
        "alert" => "mdi:bell-ring",
        _ => return None,
    };
    icons.get(fallback).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_s_unknown_icon_is_its_bell() {
        assert_eq!(lookup("mdi:microsoft-teams", "alert"), lookup("mdi:bell-ring", ""));
        assert!(lookup("mdi:microsoft-teams", "").is_none());
        assert_eq!(lookup("mdi:doorbell", "alert"), lookup("mdi:doorbell", ""), "one it carries: itself");
    }

    #[test]
    fn finds_home_assistants_names_and_falls_back_by_domain() {
        let group = lookup("mdi:lightbulb-group", "light.bedroom").unwrap();
        assert_eq!(group.box_size, 24.0);
        let lamp = lookup("m3s:table-lamp", "light.reading_lamp").unwrap();
        assert_eq!(lamp.box_size, 960.0);
        assert!(lookup("m3sf:table-lamp", "light.x").is_some());
        assert_eq!(lookup("mdi:no-such-icon", "light.x"), lookup("mdi:lightbulb", ""));
        assert!(lookup("", "switch.kettle").is_some());
        assert!(lookup("", "settings").is_some() && lookup("", "back").is_some());
        assert_eq!(lookup("", "sensor.x"), None);
    }
}
