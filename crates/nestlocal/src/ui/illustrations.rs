//! Full-colour device and weather artwork, decoded once and drawn with its
//! original RGB and transparency. See illustrations/README.md for licences.

use std::sync::OnceLock;

use super::paint::{self, Canvas};

/// Shared catalog art and area photographs arrive as retained MQTT pixels.
/// Their own colors and feathered transparency blend into every material.
pub fn visual(p: &mut Canvas, visual: &super::model::Visual, cx: f32, cy: f32, size: f32, opacity: f32) -> bool {
    let Some(art) = visual.shown() else { return false };
    let faded;
    let alpha = if opacity < 0.999 {
        faded = (0..(art.size * art.size) as usize)
            .map(|i| (f32::from(art.alpha.as_ref().map_or(255, |a| a[i])) * opacity.clamp(0.0, 1.0)).round() as u8)
            .collect::<Vec<_>>();
        Some(faded.as_slice())
    } else {
        art.alpha.as_deref()
    };
    paint::picture_over(p, &art.rgb, alpha, art.size, size.round().clamp(1.0, art.size as f32) as u32, cx, cy);
    true
}

struct Pixels {
    size: u32,
    rgb: Vec<u8>,
    alpha: Vec<u8>,
}

struct Asset {
    png: &'static [u8],
    pixels: OnceLock<Option<Pixels>>,
}

impl Asset {
    const fn new(png: &'static [u8]) -> Self {
        Self { png, pixels: OnceLock::new() }
    }

    fn decoded(&self, name: &str) -> Option<&Pixels> {
        self.pixels
            .get_or_init(|| {
                let directory = std::env::var_os("THAW_ARTWORK_DIR")
                    .or_else(|| std::env::var_os("FLEDGE_ARTWORK_DIR"))
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| crate::system::state::ARTWORK.path().into());
                let replacement =
                    std::fs::read(directory.join(format!("{name}.png"))).ok().filter(|bytes| bytes.len() <= 1_048_576);
                replacement.as_deref().and_then(decode).or_else(|| decode(self.png))
            })
            .as_ref()
    }
}

fn decode(bytes: &[u8]) -> Option<Pixels> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
    let header = reader.info();
    if header.width == 0 || header.width != header.height || header.width > 512 {
        return None;
    }
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buffer).ok()?;
    if info.bit_depth != png::BitDepth::Eight || info.color_type != png::ColorType::Rgba {
        return None;
    }
    let pixels = buffer[..info.buffer_size()].as_chunks::<4>().0;
    Some(Pixels {
        size: info.width,
        rgb: pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect(),
        alpha: pixels.iter().map(|p| p[3]).collect(),
    })
}

macro_rules! assets {
    ($($name:literal => $id:ident),* $(,)?) => {
        $(static $id: Asset = Asset::new(include_bytes!(concat!("illustrations/", $name, ".png")));)*
        fn asset(name: &str) -> Option<&'static Asset> {
            match name { $($name => Some(&$id),)* _ => None }
        }
    };
}

assets! {
    "tv" => TV, "speaker" => SPEAKER, "lamp" => LAMP,
    "outdoor-light" => OUTDOOR_LIGHT, "fan" => FAN, "blinds" => BLINDS,
    "thermostat" => THERMOSTAT, "security" => SECURITY,
    "camera" => CAMERA, "scene" => SCENE,
    "weather-sunny" => SUNNY, "weather-clear-night" => NIGHT,
    "weather-partly-cloudy" => PARTLY_CLOUDY, "weather-cloudy" => CLOUDY,
    "weather-rain" => RAIN, "weather-snow" => SNOW,
    "weather-thunder" => THUNDER, "weather-fog" => FOG,
    "weather-wind" => WIND, "weather-hail" => HAIL, "weather-sleet" => SLEET,
}

fn picture(p: &mut Canvas, key: &str, cx: f32, cy: f32, size: f32) -> bool {
    picture_opacity(p, key, cx, cy, size, 1.0)
}

fn picture_opacity(p: &mut Canvas, key: &str, cx: f32, cy: f32, size: f32, opacity: f32) -> bool {
    let Some(pixels) = asset(key).and_then(|asset| asset.decoded(key)) else { return false };
    if !size.is_finite() || size <= 0.0 {
        return false;
    }
    let faded;
    let alpha = if opacity < 0.999 {
        faded = pixels.alpha.iter().map(|a| (*a as f32 * opacity.clamp(0.0, 1.0)).round() as u8).collect::<Vec<_>>();
        &faded
    } else {
        &pixels.alpha
    };
    paint::picture_over(
        p,
        &pixels.rgb,
        Some(alpha),
        pixels.size,
        size.round().clamp(1.0, pixels.size as f32) as u32,
        cx,
        cy,
    );
    true
}

/// The same asset dimmed when its real device is off or paused.
#[allow(clippy::too_many_arguments)]
pub fn draw_state(
    p: &mut Canvas,
    name: &str,
    entity: &str,
    label: &str,
    cx: f32,
    cy: f32,
    size: f32,
    opacity: f32,
) -> bool {
    let hint = format!("{name} {entity} {label}").to_lowercase();
    let has = |words: &[&str]| hint.split(|c: char| !c.is_alphanumeric()).any(|word| words.contains(&word));
    let domain = entity.split('.').next().unwrap_or_default();
    let key = if has(&["tv", "television", "chromecast"]) {
        "tv"
    } else if has(&["camera", "cctv", "doorbell"]) || domain == "camera" {
        "camera"
    } else if has(&["blind", "blinds", "shutter", "shutters", "curtain", "curtains"]) || domain == "cover" {
        "blinds"
    } else if has(&["thermostat", "radiator", "heating", "climate", "hvac"]) || domain == "climate" {
        "thermostat"
    } else if has(&["shield", "security", "alarm", "lock"]) || matches!(domain, "alarm_control_panel" | "lock") {
        "security"
    } else if has(&["speaker", "soundbar", "music", "audio", "sonos"]) || domain == "media_player" {
        "speaker"
    } else if has(&["fan", "ventilator"]) || domain == "fan" {
        "fan"
    } else if matches!(domain, "light" | "lights") || has(&["lamp", "lightbulb", "lighting"]) {
        if has(&["outdoor", "outdoors", "outside", "exterior", "porch", "garden", "patio", "deck", "lantern"]) {
            "outdoor-light"
        } else {
            "lamp"
        }
    } else if matches!(domain, "scene" | "script") || has(&["scene", "automation", "movie", "party"]) {
        "scene"
    } else {
        return false;
    };
    picture_opacity(p, key, cx, cy, size, opacity)
}

/// Home Assistant weather conditions, including the stock Nest aliases.
pub fn weather(p: &mut Canvas, condition: &str, cx: f32, cy: f32, size: f32) -> bool {
    let condition = condition.trim().to_lowercase().replace('_', "-");
    let key = match condition.as_str() {
        "sunny" | "clear" | "clear-day" | "day" => "weather-sunny",
        "clear-night" | "night" => "weather-clear-night",
        "partlycloudy" | "partly-cloudy" | "partly-cloudy-day" | "partly-cloudy-night" => "weather-partly-cloudy",
        "cloudy" | "overcast" | "mostly-cloudy" => "weather-cloudy",
        "rainy" | "pouring" | "rain" | "showers" | "light-rain" => "weather-rain",
        "snowy" | "snow" | "flurries" => "weather-snow",
        "snowy-rainy" | "sleet" | "wintry-mix" => "weather-sleet",
        "lightning" | "lightning-rainy" | "thunder" | "thunderstorm" | "thunderstorms" => "weather-thunder",
        "fog" | "foggy" | "mist" | "haze" => "weather-fog",
        "windy" | "windy-variant" | "wind" => "weather-wind",
        "hail" => "weather-hail",
        _ => return false,
    };
    picture(p, key, cx, cy, size)
}
