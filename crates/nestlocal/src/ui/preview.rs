//! Export the actual control-card renderer without thermostat hardware.

use std::borrow::Cow;
use std::path::Path;

use serde_json::json;

use super::model::{Card, Glance, Layout, Nest, Weather};
use super::paint::{self, Fonts, Theme};
use super::screens::{self, Screen};

/// Produces representative cards, using the same fonts, icons and drawing
/// path as the device. These are example entities, never live HA controls.
pub fn render_preview(directory: &Path) -> Result<(), String> {
    crate::locale::start("en", "");
    let fonts = Fonts::embedded()?;
    for (name, theme) in [("nest", Theme::Nest), ("porcelain", Theme::Fledge), ("aurora", Theme::Aurora)] {
        let directory = directory.join(name);
        std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
        paint::set_theme(theme);
        examples(&directory, &fonts)?;
    }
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
    save(
        directory,
        "16-theme-picker",
        screens::draw(fonts, &Screen::ThemePick { fledge: true, aurora: paint::aurora() }, None),
    )?;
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
