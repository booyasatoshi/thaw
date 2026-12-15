//! Export the actual control-card renderer without thermostat hardware.

use std::borrow::Cow;
use std::path::Path;

use serde_json::json;

use super::model::{Card, Glance, Layout, Nest, Weather};
use super::paint::{self, Fonts};
use super::screens::{self, Screen};

/// The device parser as an offline authoring check, before any device startup.
pub fn validate_visual_pack(path: &Path) -> Result<serde_json::Value, String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let pack = super::visual_pack::Pack::parse(&bytes)?;
    let mut summary = pack.summary();
    summary["sha256"] =
        serde_json::json!(Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>());
    summary["bytes"] = serde_json::json!(bytes.len());
    Ok(summary)
}

/// Produces representative cards, using the same fonts, icons and drawing
/// path as the device. These are example entities, never live HA controls.
pub fn render_preview(directory: &Path) -> Result<(), String> {
    crate::locale::start("en", "");
    let fonts = Fonts::embedded()?;
    if let Some(path) = std::env::var_os("THAW_VISUAL_PACK") {
        let bytes =
            std::fs::read(&path).map_err(|e| format!("visual pack {}: {e}", std::path::Path::new(&path).display()))?;
        let pack = std::sync::Arc::new(super::visual_pack::Pack::parse(&bytes)?);
        let directory = directory.join(&pack.id);
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        super::visual_pack::set_active(Some(pack));
        if std::env::var_os("THAW_VISUAL_VALIDATE_ONLY").is_none() {
            examples(&directory, &fonts)?;
        }
        return Ok(());
    }
    let directory = directory.join("fallback");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    examples(&directory, &fonts)?;
    Ok(())
}

fn examples(directory: &Path, fonts: &Fonts) -> Result<(), String> {
    let samples = [
        (
            "01-light",
            json!({"kind":"lights", "name":"Porch lanterns", "icon":"mdi:outdoor-lamp", "lights":[{"id":"light.porch", "name":"Porch lanterns", "icon":"mdi:outdoor-lamp", "on":true, "dimmable":true, "brightness":46}]}),
        ),
        (
            "02-climate",
            json!({"kind":"climate", "id":"climate.living_room", "name":"Living room", "icon":"mdi:thermostat", "unit":"°F", "mode":"heat", "action":"heating", "current":70, "target":72, "min":50, "max":90, "step":1, "modes":["off","heat","cool"]}),
        ),
        (
            "03-media",
            json!({"kind":"media", "id":"media_player.living_room", "name":"Living room speaker", "icon":"mdi:speaker", "state":"playing", "title":"A quieter kind of morning", "artist":"Sunday Sessions", "volume":38}),
        ),
        (
            "04-fan",
            json!({"kind":"fan", "id":"fan.bedroom", "name":"Bedroom ceiling fan", "icon":"mdi:ceiling-fan", "on":true, "speedable":true, "percentage":65}),
        ),
        (
            "05-cover",
            json!({"kind":"cover", "id":"cover.shades", "name":"Living room shades", "icon":"mdi:blinds-horizontal", "state":"open", "position":65, "positionable":true}),
        ),
        ("06-scene", json!({"kind":"action", "id":"scene.movie_time", "name":"Movie time", "icon":"mdi:movie-open"})),
        (
            "07-options",
            json!({"kind":"options", "id":"select.house_mode", "name":"House mode", "icon":"mdi:home-automation", "options":["Home","Away","Evening"], "current":"Evening"}),
        ),
        (
            "08-security",
            json!({"kind":"alarm", "id":"alarm_control_panel.home", "name":"Home security", "icon":"mdi:shield-home", "state":"armed_home"}),
        ),
        ("09-camera", json!({"kind":"camera", "id":"camera.front_door", "name":"Front door", "icon":"mdi:cctv"})),
        (
            "12-tv",
            json!({"kind":"media", "id":"media_player.living_room_tv", "name":"Living room TV", "icon":"mdi:television", "state":"playing", "title":"Movie night", "artist":"Apple TV", "volume":42}),
        ),
    ];
    for (name, value) in samples {
        let card: Card = serde_json::from_value(value).map_err(|e| format!("{name}: {e}"))?;
        let screen = match &card {
            Card::Lights(card) => Screen::LightsCard { card },
            Card::Climate(card) => Screen::NestCard { nest: Cow::Owned(Nest::of_card(card)), now: 0.0 },
            Card::Media(card) => Screen::MediaCard { card, volume: card.volume, progress: Some(0.35) },
            Card::Fan(card) => Screen::FanCard { card },
            Card::Cover(card) => Screen::CoverCard { card },
            Card::Action(card) => Screen::ActionCard { card, done: false, opened: true },
            Card::Options(card) => Screen::OptionsCard { card },
            Card::Alarm(card) => Screen::AlarmCard { card },
            Card::Camera(card) => Screen::CameraCard { card },
            _ => continue,
        };
        save(directory, name, screens::draw(fonts, &screen, None))?;
        if let Card::Lights(card) = &card {
            save(
                directory,
                "10-light-control",
                screens::draw(fonts, &Screen::LightDim { light: &card.lights[0], on: true, value: 46 }, None),
            )?;
        }
    }
    save(directory, "11-settings", screens::draw(fonts, &Screen::SettingsCard, None))?;
    for (name, condition) in
        [("13-weather-sun", "sunny"), ("14-weather-rain", "rainy"), ("15-weather-clouds", "partlycloudy")]
    {
        let glance = Glance {
            layout: Layout::Weather,
            weather: Some(Weather { condition: condition.into(), temperature: Some(72.0), unit: "°F".into() }),
            lines: Some(vec![]),
            ..Glance::default()
        };
        save(
            directory,
            name,
            screens::draw(
                fonts,
                &Screen::Glance { at: screens::GlanceIn { glance: &glance, cards: &[], nest: None, now: 0 } },
                None,
            ),
        )?;
    }
    artwork_examples(directory, fonts)?;
    thermostat_examples(directory, fonts)?;
    Ok(())
}

/// The own thermostat's display choices use the same renderer as its live card.
fn thermostat_examples(directory: &Path, fonts: &Fonts) -> Result<(), String> {
    use super::model::TemperatureDisplay;
    for (name, scale, preference, dense) in [
        ("23-current-celsius", "C", TemperatureDisplay::Current, false),
        ("24-current-fahrenheit", "F", TemperatureDisplay::Current, false),
        ("25-target-fahrenheit", "F", TemperatureDisplay::Target, false),
        ("26-temperature-dense-footer", "C", TemperatureDisplay::Current, true),
    ] {
        let state = json!({"mode":"heat","action":"heating","can_heat":true,"has_fan":true,
            "fan_running":false,"target":21.0,"current_temperature":19.5,"temperature_scale":scale,
            "time_to_target":"2026-12-15T22:20:00Z","has_hot_water_control":dense,"hot_water_boost":30});
        let mut nest = Nest::from_state(state.as_object().unwrap());
        nest.card.name = "Living room Nest".into();
        nest.temperature_display = Some(preference);
        if dense {
            nest.next_change = Some("23:00".into());
            nest.card.rooms = serde_json::from_value(json!([
                {"name":"Kitchen","current":18.5,"colour":"#F49AC8"},
                {"name":"Bedroom","current":20.0,"colour":"#D9B43C"},
                {"name":"Study","current":21.0,"colour":"#56B4E9"}
            ]))
            .map_err(|e| e.to_string())?;
        }
        save(
            directory,
            name,
            screens::draw(fonts, &Screen::NestCard { nest: Cow::Owned(nest), now: 1_797_372_000.0 }, None),
        )?;
    }
    Ok(())
}

/// Exercises exactly the retained-MQTT asset path with optional local catalog
/// PNGs. The environment is used only by this explicit host preview command.
fn artwork_examples(directory: &Path, fonts: &Fonts) -> Result<(), String> {
    let catalog = std::env::var_os("THAW_ARTWORK_DIR").map(std::path::PathBuf::from);
    for (name, slug, label, value, unit) in [
        ("17-washer", "washer", "Laundry washer", "Washing", ""),
        ("18-solar", "solar-panel", "Solar production", "3.8", "kW"),
        ("19-door-open", "door-open", "Front door", "Open", ""),
        ("20-door-closed", "door-closed", "Front door", "Closed", ""),
        ("21-temperature", "temperature-sensor", "Bedroom sensor", "72", "°F"),
    ] {
        let ui = super::Ui::default();
        let payload = json!({"cards":[{"kind":"face","id":"sensor.preview","name":label,"artwork":slug,
            "glance":{"layout":"number","artwork":slug,"big":{"label":label,"value":value,"unit":unit}}}]})
        .to_string();
        ui.configure(payload.as_bytes())?;
        if let Some(file) = catalog.as_ref().map(|dir| dir.join(format!("{slug}.png"))).filter(|file| file.is_file()) {
            ui.set_art(&format!("@artwork/{slug}"), &std::fs::read(file).map_err(|e| e.to_string())?)?;
        }
        let (_, cards) = ui.snapshot();
        let Card::Face(face) = &cards.cards[0] else { unreachable!() };
        save(
            directory,
            name,
            screens::draw(
                fonts,
                &Screen::Glance {
                    at: screens::GlanceIn { glance: &face.glance, cards: &cards.cards, nest: None, now: 0 },
                },
                None,
            ),
        )?;
    }
    if let Some(file) = std::env::var_os("THAW_PREVIEW_ROOM_PHOTO") {
        let ui = super::Ui::default();
        ui.configure(br#"{"thermostat_picture":"@thermostat","cards":[]}"#)?;
        ui.set_art("@thermostat", &std::fs::read(file).map_err(|e| e.to_string())?)?;
        let (_, cards) = ui.snapshot();
        let mut machine = super::Machine::new(std::time::Instant::now());
        machine.set_cards(cards, &mut Vec::new());
        machine.set_nest(Nest::from_state(
            json!({"mode":"heat","action":"heating","current_temperature":21.1,"target":22.2,"temperature_scale":"F"})
                .as_object()
                .unwrap(),
        ));
        let mut nest = machine.nest.unwrap();
        nest.card.name = "Living room".into();
        save(
            directory,
            "22-room-photo",
            screens::draw(fonts, &Screen::NestCard { nest: Cow::Owned(nest), now: 0.0 }, None),
        )?;
    }
    Ok(())
}

fn save(directory: &Path, name: &str, canvas: paint::Canvas) -> Result<(), String> {
    let file = std::fs::File::create(directory.join(format!("{name}.png"))).map_err(|e| e.to_string())?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), canvas.side(), canvas.side());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(canvas.pixmap.data()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn temperature_display_previews_encode_actual_renderer_output() {
        use super::super::{paint, visual_pack};
        let temporary = tempfile::tempdir().unwrap();
        let directory = std::env::var_os("THAW_TEMPERATURE_PREVIEW_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| temporary.path().to_owned());
        std::fs::create_dir_all(&directory).unwrap();
        let fonts = paint::Fonts::built_in();
        paint::preview_at(480);
        let render = || super::thermostat_examples(&directory, &fonts).unwrap();
        if let Some(file) = std::env::var_os("THAW_VISUAL_PACK") {
            let pack = visual_pack::Pack::parse(&std::fs::read(file).unwrap()).unwrap();
            visual_pack::with_test_pack(pack, render);
        } else {
            render();
        }
        for file in std::fs::read_dir(&directory).unwrap() {
            let file = std::fs::File::open(file.unwrap().path()).unwrap();
            let reader = png::Decoder::new(std::io::BufReader::new(file)).read_info().unwrap();
            assert_eq!((reader.info().width, reader.info().height), (480, 480));
        }
    }
}
