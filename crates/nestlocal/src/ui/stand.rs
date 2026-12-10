//! Portable power feedback, composed over every screen by the UI runtime.

use std::time::Duration;

#[cfg(test)]
use super::device;
use super::paint;
use crate::tr;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct OverlayKey {
    pub battery: Option<Option<u8>>,
    pub hint: Option<&'static str>,
}

/// A quiet battery badge while the display is away from external power.
/// The layer uses the current canvas layout, including the panel's rotation.
#[cfg(test)]
pub fn overlay(fonts: &paint::Fonts, frame: &mut device::Frame, level: Option<u8>) {
    let layer = badge_layer(fonts, level);
    if layer.pixmap.data().len() != frame.len() {
        return;
    }
    for (to, from) in frame.chunks_exact_mut(4).zip(layer.pixmap.data().chunks_exact(4)) {
        let alpha = u16::from(from[3]);
        if alpha == 0 {
            continue;
        }
        // tiny-skia stores premultiplied channels; BGRX's spare byte stays
        // untouched, as it does for the rest of the panel's live layers.
        for k in 0..3 {
            to[k] = (u16::from(from[k]) + u16::from(to[k]) * (255 - alpha) / 255).min(255) as u8;
        }
    }
}

/// A transparent layer for the display to cache until the reading changes.
#[cfg(test)]
pub fn badge_layer(fonts: &paint::Fonts, level: Option<u8>) -> paint::Canvas {
    status_layer(fonts, OverlayKey { battery: Some(level), hint: None })
}

/// Battery status and the current input affordance share one cached layer
/// so neither can erase the other when its state changes.
pub(super) fn status_layer(fonts: &paint::Fonts, status: OverlayKey) -> paint::Canvas {
    let mut layer = paint::canvas(paint::BLACK);
    layer.pixmap.fill(tiny_skia::Color::TRANSPARENT);
    if let Some(level) = status.battery {
        badge(fonts, &mut layer, level);
    }
    if let Some(hint) = status.hint {
        let hint = paint::fit(fonts.medium(), 16.0, hint, 0.0, 254.0);
        let width = (paint::measure(fonts.medium(), 16.0, &hint, 0.0) + 26.0).min(280.0);
        let background = if paint::custom() { paint::SURFACE_CARD } else { [27, 29, 33] };
        paint::pill(&mut layer, 240.0 - width / 2.0, 406.0, width, 27.0, paint::colour(background));
        paint::text(&mut layer, fonts.medium(), 16.0, 240.0, 425.0, &hint, 0.0, paint::WHITE);
    }
    layer
}

fn badge(fonts: &paint::Fonts, canvas: &mut paint::Canvas, level: Option<u8>) {
    let label = percentage(level);
    let text_width = paint::measure(fonts.medium(), 17.0, &label, 0.0);
    let width = 24.0 + 8.0 + text_width + 26.0;
    let left = 240.0 - width / 2.0;
    let background = if paint::custom() { paint::SURFACE_CARD } else { [27, 29, 33] };
    paint::pill(canvas, left, 27.0, width, 30.0, paint::colour(background));
    battery(fonts, canvas, left + 13.0, 35.0, 24.0, 14.0, level, 1.0, 1.0);
    paint::text_at(canvas, fonts.medium(), 17.0, left + 45.0, 48.0, &label, 0.0, paint::WHITE, 1.0);
}

/// External power has just connected. A genuine charger-full indication
/// may say Charged; a voltage-derived percentage alone must never do so.
#[cfg(test)]
pub fn charging(fonts: &paint::Fonts, level: Option<u8>, full: bool, elapsed: Duration) -> paint::Canvas {
    charging_estimate(fonts, level, full, false, elapsed)
}

pub fn charging_estimate(
    fonts: &paint::Fonts,
    level: Option<u8>,
    full: bool,
    last_estimate: bool,
    elapsed: Duration,
) -> paint::Canvas {
    let mut canvas = paint::face(paint::BLACK);
    let seconds = elapsed.as_secs_f32();
    let pulse = if full { 1.0 } else { 0.78 + 0.22 * (seconds * 2.5).sin().mul_add(0.5, 0.5) };
    let title = if full { tr!("power.charged") } else { tr!("power.connected") };

    paint::text(&mut canvas, fonts.medium(), 30.0, 240.0, 103.0, title, 0.0, paint::WHITE);
    battery(fonts, &mut canvas, 160.0, 145.0, 150.0, 86.0, level, 1.0, pulse);
    paint::text(&mut canvas, fonts.digits(), 78.0, 240.0, 330.0, &percentage(level), -0.8, paint::WHITE);
    let note = if level.is_none() {
        tr!("power.battery_unknown")
    } else if last_estimate {
        tr!("power.last_estimate")
    } else {
        tr!("power.battery_estimate")
    };
    if title != note {
        let note = paint::fit(fonts.regular(), 20.0, note, 0.0, 310.0);
        paint::text(&mut canvas, fonts.regular(), 20.0, 240.0, 378.0, &note, 0.0, paint::GREY);
    }
    canvas
}

fn percentage(level: Option<u8>) -> String {
    level.map(|level| format!("{}%", level.min(100))).unwrap_or_else(|| "?".to_owned())
}

#[allow(clippy::too_many_arguments)] // a scalable glyph: bounds, value and animation
fn battery(
    fonts: &paint::Fonts,
    canvas: &mut paint::Canvas,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    level: Option<u8>,
    reveal: f32,
    pulse: f32,
) {
    let edge = (height * 0.055).max(1.4);
    let radius = height * 0.16;
    let background = if paint::custom() { paint::SURFACE_CARD } else { [27, 29, 33] };
    paint::rounded(canvas, x, y, width, height, radius, paint::colour(paint::GREY));
    paint::rounded(
        canvas,
        x + edge,
        y + edge,
        width - 2.0 * edge,
        height - 2.0 * edge,
        radius * 0.72,
        paint::colour(background),
    );
    paint::rounded(
        canvas,
        x + width + edge * 0.5,
        y + height * 0.3,
        height * 0.11,
        height * 0.4,
        edge,
        paint::colour(paint::GREY),
    );
    let Some(level) = level else {
        paint::text(canvas, fonts.medium(), height * 0.74, x + width / 2.0, y + height * 0.77, "?", 0.0, paint::WHITE);
        return;
    };
    let inset = edge * 2.0;
    let fill = (width - inset * 2.0) * f32::from(level.min(100)) / 100.0 * reveal;
    if fill > 0.0 {
        let accent = if level <= 15 { paint::HEAT } else { paint::SELECT };
        paint::rounded(
            canvas,
            x + inset,
            y + inset,
            fill,
            height - inset * 2.0,
            radius * 0.5,
            paint::alpha(accent, pulse),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_changes_only_its_small_top_region() {
        let fonts = paint::Fonts::built_in();
        for side in [320, 480] {
            paint::preview_at(side);
            let original = device::frame(paint::canvas([100, 110, 120]));
            let mut frame = original.clone();
            overlay(&fonts, &mut frame, Some(63));
            assert_ne!(frame, original);
            for (index, (before, after)) in original.chunks_exact(4).zip(frame.chunks_exact(4)).enumerate() {
                let (x, y) = (index as u32 % side, index as u32 / side);
                if x < side * 3 / 8 || x > side * 5 / 8 || y < side * 25 / 480 || y > side * 59 / 480 {
                    assert_eq!(before, after, "badge escaped its region at {x},{y} on {side}");
                }
                assert_eq!(before[3], after[3], "BGRX spare byte changed");
            }
        }
        paint::preview_at(480);
    }

    #[test]
    fn unknown_and_out_of_range_levels_do_not_invent_a_reading() {
        assert_eq!(percentage(None), "?");
        assert_eq!(percentage(Some(255)), "100%");
        assert_eq!(percentage(Some(0)), "0%");
        let fonts = paint::Fonts::built_in();
        let a = charging(&fonts, Some(97), true, Duration::from_secs(2));
        let b = charging(&fonts, Some(100), true, Duration::from_secs(2));
        assert_ne!(a.pixmap.data(), b.pixmap.data(), "full status must not replace the measured level");
        let mut malformed = vec![17; 20];
        overlay(&fonts, &mut malformed, None);
        assert_eq!(malformed, vec![17; 20]);
    }

    /// Native QA images, deliberately kept out of distributable assets.
    #[test]
    #[ignore]
    fn render_portable_power() {
        use super::super::{machine::Setting, model, screens};

        let fonts = paint::Fonts::built_in();
        let camera = model::CameraCard {
            visual: Default::default(),
            id: "camera.preview".into(),
            name: "Camera preview".into(),
            icon: String::new(),
            show_name: true,
            art: Some(std::sync::Arc::new(model::Art::decode(include_bytes!("testdata/still.jpg")).unwrap())),
        };
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.work/portable-power-preview");
        std::fs::create_dir_all(&directory).unwrap();
        for (name, theme) in
            [("nest", paint::Theme::Nest), ("porcelain", paint::Theme::Porcelain), ("aurora", paint::Theme::Aurora)]
        {
            paint::set_theme(theme);
            for side in [320, 480] {
                paint::preview_at(side);
                for (state, level, full, elapsed) in [
                    ("connected", Some(63), false, 1.0),
                    ("reveal", Some(63), false, 0.2),
                    ("charged", Some(97), true, 1.0),
                    ("at-100", Some(100), false, 1.0),
                    ("unknown", None, false, 1.0),
                ] {
                    let canvas = charging(&fonts, level, full, Duration::from_secs_f32(elapsed));
                    save(&directory.join(format!("{name}-{side}-{state}.png")), &canvas);
                }
                let mut frame = device::frame(paint::face(paint::BLACK));
                overlay(&fonts, &mut frame, Some(63));
                save(&directory.join(format!("{name}-{side}-badge.png")), &paint::Canvas::from_frame(frame));
                for (screen_name, screen) in [
                    ("pin", screens::Screen::SettingsPad { length: 4, at: 3, entered: 2, note: None, locked: None }),
                    (
                        "settings",
                        screens::Screen::Settings {
                            rows: vec![Setting::Done, Setting::Theme, Setting::Brightness, Setting::TimeFormat],
                            nest: None,
                            nest_dial: false,
                            time_format: 12,
                            selected: 3,
                        },
                    ),
                    ("camera", screens::Screen::CameraView { card: &camera }),
                ] {
                    let mut frame = device::frame(screens::draw(&fonts, &screen, None));
                    overlay(&fonts, &mut frame, Some(63));
                    save(
                        &directory.join(format!("{name}-{side}-badge-{screen_name}.png")),
                        &paint::Canvas::from_frame(frame),
                    );
                }
            }
        }
        paint::preview_at(480);
        paint::set_theme(paint::Theme::Porcelain);
    }

    fn save(path: &std::path::Path, canvas: &paint::Canvas) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), canvas.side(), canvas.side());
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(canvas.pixmap.data()).unwrap();
    }
}
