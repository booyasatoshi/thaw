//! Small, state-driven illustration effects. Only the focused, lit card is
//! animated; its cached artwork patch is restored before each 8 Hz frame.

use super::{
    model::{Card, ClimateCard, Light, Pic},
    paint::{self, Canvas, Live},
    screens::Screen,
};

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Light { level: f32, rgb: [u8; 3] },
    Media,
    Fan { speed: f32 },
    Climate { cooling: bool },
    HvacFan { background: [u8; 3], photo: Pic },
    Weather { condition: String, art: Pic },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    kind: Kind,
    cx: f32,
    cy: f32,
    scale: f32,
}

fn light(light: &Light, on: bool, value: u8) -> Option<Spec> {
    on.then(|| {
        Spec::device(Kind::Light {
            level: value.clamp(1, 100) as f32 / 100.0,
            rgb: light.rgb.unwrap_or([255, 206, 122]),
        })
    })
}

impl Spec {
    fn device(kind: Kind) -> Spec {
        Spec { kind, cx: 240.0, cy: 187.0, scale: 1.0 }
    }

    fn weather(condition: &str, dim: bool) -> Option<Spec> {
        (!dim && !condition.is_empty()).then(|| Spec {
            kind: Kind::Weather { condition: condition.to_lowercase().replace('_', "-"), art: Pic::default() },
            cx: 240.0,
            cy: 145.0,
            scale: 1.0,
        })
    }

    fn with_weather_art(mut self, visual: &super::model::Visual) -> Self {
        if let Kind::Weather { art, .. } = &mut self.kind {
            *art = Pic(visual.shown().cloned());
        }
        self
    }

    pub fn for_card(card: &Card) -> Option<Spec> {
        let scene = match card {
            Card::Lights(_) => "lights.card",
            Card::Media(_) => "media.card",
            Card::Fan(_) => "fan.card",
            Card::Climate(_) => "climate.card",
            Card::Face(_) => "glance",
            _ => return None,
        };
        if !super::visual_pack::preserves_native_scene(scene) {
            return None;
        }
        if let Card::Climate(card) = card {
            if let Some(fan) = Self::climate_fan(card) {
                return Some(fan);
            }
        }
        if !paint::custom() {
            return None;
        }
        match card {
            Card::Lights(card) => {
                let on: Vec<_> = card.lights.iter().filter(|l| l.on).collect();
                let first = *on.first()?;
                let value =
                    (on.iter().map(|l| u32::from(l.brightness.unwrap_or(100))).sum::<u32>() / on.len() as u32) as u8;
                light(first, true, value)
            }
            Card::Media(card) if card.state == "playing" => Some(Spec::device(Kind::Media)),
            Card::Fan(card) if card.on => {
                Some(Spec::device(Kind::Fan { speed: card.percentage.unwrap_or(50) as f32 / 100.0 }))
            }
            Card::Climate(card)
                if matches!(card.action.as_str(), "heating" | "preheating" | "cooling")
                    && card.mode != "off"
                    && card.visual.photo.0.is_none() =>
            {
                Some(Spec::device(Kind::Climate { cooling: card.action == "cooling" }))
            }
            Card::Face(card) if card.glance.layout == super::model::Layout::Weather => {
                Self::weather(&card.glance.weather.as_ref()?.condition, card.glance.dim)
                    .map(|spec| spec.with_weather_art(&card.glance.visual))
            }
            _ => None,
        }
    }

    pub fn for_screen(screen: &Screen<'_>) -> Option<Spec> {
        if !super::visual_pack::preserves_native(screen) {
            return None;
        }
        if let Screen::NestCard { nest, .. } | Screen::NestSet { nest, .. } = screen {
            if nest.asked.is_none() {
                if let Some(fan) = Self::climate_fan(&nest.card) {
                    return Some(fan);
                }
            }
        }
        if !paint::custom() {
            return None;
        }
        match screen {
            Screen::LightsCard { card } => {
                let first = card.lights.iter().find(|l| l.on)?;
                light(first, true, first.brightness.unwrap_or(100))
            }
            Screen::LightDim { light: l, on, value } => light(l, *on, *value),
            Screen::LightWarmth { light: l, .. } | Screen::LightHue { light: l, .. } => {
                light(l, l.on, l.brightness.unwrap_or(100))
            }
            Screen::MediaCard { card, .. } | Screen::Volume { card, .. } if card.state == "playing" => {
                let mut spec = Spec::device(Kind::Media);
                if card.art.is_some() && matches!(screen, Screen::MediaCard { .. }) {
                    spec.cy = 190.0;
                }
                Some(spec)
            }
            Screen::FanCard { card } if card.on => {
                Some(Spec::device(Kind::Fan { speed: card.percentage.unwrap_or(50) as f32 / 100.0 }))
            }
            Screen::FanSet { on: true, value, .. } => Some(Spec::device(Kind::Fan { speed: *value as f32 / 100.0 })),
            Screen::NestCard { nest, .. } | Screen::NestSet { nest, .. }
                if nest.card.mode != "off"
                    && nest.card.visual.photo.0.is_none()
                    && matches!(nest.card.action.as_str(), "heating" | "preheating" | "cooling") =>
            {
                Some(Spec::device(Kind::Climate { cooling: nest.card.action == "cooling" }))
            }
            Screen::Glance { at } if at.glance.layout == super::model::Layout::Weather => {
                Self::weather(&at.glance.weather.as_ref()?.condition, at.glance.dim)
                    .map(|spec| spec.with_weather_art(&at.glance.visual))
            }
            _ => None,
        }
    }

    pub fn climate_fan(card: &ClimateCard) -> Option<Spec> {
        if !super::visual_pack::preserves_native_scene("climate.card") {
            return None;
        }
        (card.fan_running == Some(true) && (paint::custom() || card.visual.photo.0.is_some())).then(|| Spec {
            kind: Kind::HvacFan {
                background: if paint::custom() {
                    if card.action == "cooling" || card.mode == "cool" {
                        paint::ACCENT_COOL
                    } else {
                        paint::ACCENT_CLIMATE
                    }
                } else {
                    super::screens::climate_colours(card).0
                },
                photo: card.visual.photo.clone(),
            },
            cx: 350.0,
            cy: 288.0,
            scale: 1.0,
        })
    }

    pub fn zoomed(mut self, zoom: f32) -> Spec {
        self.cx = 240.0 + (self.cx - 240.0) * zoom;
        self.cy = 240.0 + (self.cy - 240.0) * zoom;
        self.scale = zoom;
        self
    }

    fn rect(&self) -> (i32, i32, usize, usize) {
        let (w, top, bottom) = match self.kind {
            Kind::Weather { .. } => (124.0, 112.0, 122.0),
            Kind::HvacFan { .. } => (16.0, 16.0, 16.0),
            _ => (116.0, 86.0, 82.0),
        };
        let (x, y) = (self.cx - w * self.scale, self.cy - top * self.scale);
        (
            x.floor() as i32,
            y.floor() as i32,
            (2.0 * w * self.scale).ceil() as usize,
            ((top + bottom) * self.scale).ceil() as usize,
        )
    }

    fn circle(&self, p: &mut Canvas, x: f32, y: f32, radius: f32, rgb: [u8; 3], alpha: f32) {
        paint::circle(
            p,
            self.cx + x * self.scale,
            self.cy + y * self.scale,
            radius * self.scale,
            paint::alpha(rgb, alpha),
        );
    }

    fn line(&self, p: &mut Canvas, from: (f32, f32), to: (f32, f32), width: f32, rgb: [u8; 3], alpha: f32) {
        paint::line(
            p,
            self.cx + from.0 * self.scale,
            self.cy + from.1 * self.scale,
            self.cx + to.0 * self.scale,
            self.cy + to.1 * self.scale,
            width * self.scale,
            paint::alpha(rgb, alpha),
        );
    }

    fn draw(&self, p: &mut Canvas, seconds: f32, floating: bool) {
        let wave = 0.5 + 0.5 * (seconds * 1.8).sin();
        match &self.kind {
            Kind::HvacFan { .. } => {
                if let Some(fan) = super::icons::lookup("mdi:fan", "") {
                    paint::icon_rotated(
                        p,
                        fan,
                        self.cx,
                        self.cy,
                        24.0 * self.scale,
                        seconds * std::f32::consts::TAU / 1.8,
                        paint::colour(paint::ACCENT_FAN),
                    );
                }
            }
            Kind::Light { level, rgb } => {
                let strength = (0.035 + wave * 0.055) * (0.25 + level * 0.75);
                for (r, a) in [(64.0, 0.30), (52.0, 0.45), (40.0, 0.65), (27.0, 0.85), (15.0, 1.0)] {
                    self.circle(p, 0.0, -23.0, r, *rgb, strength * a);
                }
                self.circle(p, 44.0, 48.0, 3.0, *rgb, 0.35 + wave * 0.45);
            }
            Kind::Media => {
                self.circle(p, 60.0, 47.0, 15.0, paint::SURFACE_CARD, 0.90);
                for i in 0..3 {
                    let height = 5.0 + (seconds * 4.0 + i as f32 * 1.6).sin().abs() * 12.0;
                    self.line(
                        p,
                        (54.0 + i as f32 * 6.0, 53.0),
                        (54.0 + i as f32 * 6.0, 53.0 - height),
                        3.0,
                        paint::ACCENT_MEDIA,
                        0.95,
                    );
                }
                self.circle(p, 43.0, 48.0, 3.0, paint::ACCENT_LIGHT, 0.30 + wave * 0.60);
            }
            Kind::Fan { speed } => {
                for row in 0..3 {
                    let flow = (seconds * (25.0 + speed * 35.0) + row as f32 * 25.0).rem_euclid(126.0) - 63.0;
                    for segment in 0..5 {
                        let x = flow + segment as f32 * 5.0 - 12.0;
                        let y = 42.0 + row as f32 * 9.0 + (x * 0.055 + seconds).sin() * 3.0;
                        self.line(
                            p,
                            (x, y),
                            (x + 5.0, y + (x * 0.055 + 0.3).cos()),
                            2.2,
                            paint::ACCENT_FAN,
                            0.16 + 0.35 * (1.0 - (flow / 70.0).abs()),
                        );
                    }
                }
            }
            Kind::Climate { cooling } => {
                let rgb = if *cooling { paint::ACCENT_COOL } else { paint::ACCENT_CLIMATE };
                for i in 0..4 {
                    let progress = (seconds * 0.30 + i as f32 * 0.25).fract();
                    let y = if *cooling { -35.0 + progress * 80.0 } else { 45.0 - progress * 80.0 };
                    let x = if i % 2 == 0 { -62.0 } else { 62.0 };
                    self.circle(
                        p,
                        x + (progress * 5.0).sin() * 3.0,
                        y,
                        2.3,
                        rgb,
                        (progress * std::f32::consts::PI).sin() * 0.65,
                    );
                }
            }
            Kind::Weather { condition, art } => {
                let rain = condition.contains("rain")
                    || matches!(condition.as_str(), "pouring" | "showers" | "sleet" | "wintry-mix");
                let snow = condition.contains("snow") || matches!(condition.as_str(), "flurries" | "hail");
                let cloud = rain
                    || snow
                    || condition.contains("cloud")
                    || matches!(condition.as_str(), "fog" | "foggy" | "mist");
                if floating {
                    let drift = if cloud { (seconds * 0.65).sin() * 3.0 } else { 0.0 };
                    if let Some(art) = &art.0 {
                        paint::picture_over(
                            p,
                            &art.rgb,
                            art.alpha.as_deref(),
                            art.size,
                            192u32.min(art.size),
                            self.cx + drift,
                            self.cy + if cloud { (seconds * 0.9).sin() * 2.0 } else { 0.0 },
                        );
                    }
                }
                if rain || snow {
                    for i in 0..9 {
                        let phase = (seconds * if snow { 0.25 } else { 0.8 } + i as f32 * 0.137).fract();
                        let x = -56.0
                            + (i * 31 % 113) as f32
                            + if snow { (seconds + i as f32).sin() * 4.0 } else { -phase * 8.0 };
                        let y = 30.0 + phase * 73.0;
                        let a = (phase * std::f32::consts::PI).sin() * 0.72;
                        if snow {
                            self.circle(p, x, y, 2.1, paint::INK, a);
                        } else {
                            self.line(p, (x, y), (x - 3.0, y + 9.0), 2.0, paint::ACCENT_COOL, a);
                        }
                    }
                } else if condition.contains("wind") || condition.contains("fog") || cloud {
                    for i in 0..3 {
                        let offset = (seconds * 16.0 + i as f32 * 37.0).rem_euclid(120.0) - 60.0;
                        self.line(
                            p,
                            (offset - 13.0, 48.0 + i as f32 * 10.0),
                            (offset + 13.0, 48.0 + i as f32 * 10.0),
                            2.0,
                            paint::INK,
                            0.15 + wave * 0.12,
                        );
                    }
                } else {
                    for (i, (x, y)) in [(-67.0, -38.0), (65.0, -51.0), (75.0, 24.0)].into_iter().enumerate() {
                        let a = 0.20 + 0.55 * (seconds * 1.6 + i as f32 * 2.0).sin().abs();
                        self.line(p, (x - 3.0, y), (x + 3.0, y), 1.7, paint::INK, a);
                        self.line(p, (x, y - 3.0), (x, y + 3.0), 1.7, paint::INK, a);
                    }
                }
                if condition.contains("lightning") || condition.contains("thunder") {
                    let flash = (seconds.rem_euclid(4.2) / 0.16).clamp(0.0, 1.0);
                    self.circle(p, 6.0, 10.0, 45.0, paint::INK, (1.0 - flash) * 0.15);
                }
            }
        }
    }
}

pub struct Frame {
    pub canvas: Canvas,
    live: Live,
    spec: Spec,
    floating: bool,
}

impl Frame {
    pub fn new(mut canvas: Canvas, spec: Spec) -> Frame {
        // A full-size weather face has no text in its art rectangle. Its
        // original object can float over a clean gradient without ghosts.
        let floating =
            matches!(&spec.kind, Kind::Weather { art, .. } if art.0.is_some()) && (spec.scale - 1.0).abs() < 0.001;
        if floating {
            let gradient = paint::face(paint::BLACK);
            let mut restore = Live::new(&gradient);
            restore.clear(&mut canvas, spec.rect(), 0..=0);
        }
        if let Kind::HvacFan { background, photo } = &spec.kind {
            let mut base = paint::face(*background);
            if let Some(art) = &photo.0 {
                paint::picture_over(&mut base, &art.rgb, art.alpha.as_deref(), art.size, 480, 240.0, 240.0);
            }
            if (spec.scale - 1.0).abs() >= 0.001 {
                let frame = base.pixmap.data().to_vec();
                super::zoom::compose(base.pixmap.data_mut(), 0.0, spec.scale, 1.0, |at| {
                    (at == 0).then_some(frame.as_slice())
                });
            }
            let mut restore = Live::new(&base);
            restore.clear(&mut canvas, spec.rect(), 0..=0);
        }
        let live = Live::new(&canvas);
        Frame { canvas, live, spec, floating }
    }

    pub fn render(&mut self, seconds: f32) -> Option<(usize, usize)> {
        self.live.columns = None;
        self.live.clear(&mut self.canvas, self.spec.rect(), 0..=0);
        self.spec.draw(&mut self.canvas, seconds, self.floating);
        paint::settle(&mut self.live);
        self.live.columns.map(|(first, last)| (first as usize, last as usize))
    }
}
