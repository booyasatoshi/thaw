//! Drawing in the Nest's own look or Porcelain: warm paper, quiet colour,
//! clear type and Home Assistant's vector icons.

use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};

use super::icons::Icon;

/// The round display's side, in pixels: the units screens are laid out in.
/// A canvas for a smaller panel (the gen 2's, 320) holds fewer pixels, each
/// SIZE / side units (Canvas::scale), and draws the same layout scaled.
pub const SIZE: u32 = 480;
const CENTRE: f32 = SIZE as f32 / 2.0;
/// The ring's outer edge, and how long its ticks are: as nlclient's dial.
/// Measured from nlclient's own dial: ticks from 179 to 232 out, the
/// target's mark from 160.
pub const RING: f32 = 233.0;
pub const TICK: f32 = 54.0;
pub const MARK: f32 = 73.0;
/// The ring's ticks span 292°, open at the bottom, 2° apart: as measured
/// from nlclient's dial.
pub const TICKS: usize = 147;
const SPAN: f32 = 292.0;

/// The unit's fonts.
pub const FONT_DIR: &str = "/nestlabs/share/fonts";

/// The screens' fonts: the Nest's own (Akkurat, from the unit), and the
/// custom presets', built in (DM Sans for words, Outfit for numbers; both
/// under the SIL Open Font License, in fonts/).
pub struct Fonts {
    nest_regular: FontArc,
    nest_medium: FontArc,
    shared_regular: FontArc,
    shared_medium: FontArc,
    shared_digits: FontArc,
    shared_clock: FontArc,
}

impl Fonts {
    /// Thaw's own fonts standing in for the Nest's, which aren't in the
    /// repository: for tests that draw (ui::shots::draw_times).
    #[cfg(test)]
    pub fn built_in() -> Fonts {
        Self::embedded().expect("valid built-in fonts")
    }

    /// Redistributable fonts for native previews on a computer without the
    /// thermostat's proprietary Akkurat files.
    pub fn embedded() -> Result<Fonts, String> {
        let font = |data: &'static [u8]| FontArc::try_from_slice(data).map_err(|e| format!("a built-in font: {e}"));
        Ok(Fonts {
            nest_regular: font(include_bytes!("fonts/DMSans-Regular.ttf"))?,
            nest_medium: font(include_bytes!("fonts/DMSans-Medium.ttf"))?,
            shared_regular: font(include_bytes!("fonts/DMSans-Regular.ttf"))?,
            shared_medium: font(include_bytes!("fonts/DMSans-Medium.ttf"))?,
            shared_digits: font(include_bytes!("fonts/Outfit-Light.ttf"))?,
            shared_clock: font(include_bytes!("fonts/Outfit-Light.ttf"))?,
        })
    }

    pub fn load(dir: &str) -> Result<Fonts, String> {
        let load = |name: &str| -> Result<FontArc, String> {
            let path = format!("{dir}/{name}");
            let data = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
            FontArc::try_from_vec(data).map_err(|e| format!("{path}: {e}"))
        };
        let built_in = |data: &'static [u8]| FontArc::try_from_slice(data).map_err(|e| format!("a built-in font: {e}"));
        Ok(Fonts {
            nest_regular: load("AkkuratNest-Regular.ttf")?,
            // The gen 2 has the Nest's bold in its place.
            nest_medium: load("AkkuratNest-Medium.ttf").or_else(|_| load("AkkuratNest-Bold.ttf"))?,
            shared_regular: built_in(include_bytes!("fonts/DMSans-Regular.ttf"))?,
            shared_medium: built_in(include_bytes!("fonts/DMSans-Medium.ttf"))?,
            shared_digits: built_in(include_bytes!("fonts/Outfit-Light.ttf"))?,
            shared_clock: built_in(include_bytes!("fonts/Outfit-Light.ttf"))?,
        })
    }

    /// Words, regular and medium, in the theme's font.
    pub fn regular(&self) -> &FontArc {
        if custom() {
            &self.shared_regular
        } else {
            &self.nest_regular
        }
    }

    pub fn medium(&self) -> &FontArc {
        if custom() {
            &self.shared_medium
        } else {
            &self.nest_medium
        }
    }

    /// The glance's clock: read across a room, so Outfit's light (not its
    /// extra light) on Thaw.
    pub fn clock(&self) -> &FontArc {
        if custom() {
            &self.shared_clock
        } else {
            &self.nest_regular
        }
    }

    /// A dial's large number: the Nest's regular, or Outfit's light.
    pub fn digits(&self) -> &FontArc {
        if custom() {
            &self.shared_digits
        } else {
            &self.nest_regular
        }
    }
}

/// The complete display preset; stored by ID so presets cannot alias each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Theme {
    Nest = 1,
    Porcelain = 2,
    Aurora = 3,
    Cobalt = 4,
    Juniper = 5,
    Ember = 6,
}

impl Theme {
    pub const ALL: [Self; 6] = [Self::Nest, Self::Porcelain, Self::Aurora, Self::Cobalt, Self::Juniper, Self::Ember];

    pub fn name(self) -> &'static str {
        match self {
            Self::Nest => "Nest",
            Self::Porcelain => "Porcelain",
            Self::Aurora => "Aurora",
            Self::Cobalt => "Cobalt",
            Self::Juniper => "Juniper",
            Self::Ember => "Ember",
        }
    }

    pub fn at(index: usize) -> Self {
        Self::ALL[index.min(Self::ALL.len() - 1)]
    }

    pub fn index(self) -> usize {
        self as usize - 1
    }
}

static THEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(Theme::Nest as u8);

pub fn set_theme(theme: Theme) {
    THEME.store(theme as u8, std::sync::atomic::Ordering::Relaxed);
}

pub fn theme() -> Theme {
    Theme::at(THEME.load(std::sync::atomic::Ordering::Relaxed).saturating_sub(1) as usize)
}

/// All five custom presets share this geometry and font family.
pub fn custom() -> bool {
    super::visual_pack::active().map(|pack| pack.custom()).unwrap_or_else(|| theme() != Theme::Nest)
}

/// Dark custom presets share outlined chips and light foreground accents.
pub fn dark() -> bool {
    super::visual_pack::active()
        .map(|pack| pack.dark())
        .unwrap_or_else(|| matches!(theme(), Theme::Aurora | Theme::Cobalt | Theme::Ember))
}

/// Porcelain's shared palette. Explicit surfaces are distinct from WHITE,
/// which the older screens use for their foreground ink.
pub const INK: [u8; 3] = [30, 44, 65];
pub const MUTED: [u8; 3] = [105, 119, 135];
pub const SURFACE: [u8; 3] = [246, 244, 238];
pub const SURFACE_CARD: [u8; 3] = [255, 255, 252];
pub const SURFACE_MIST: [u8; 3] = [232, 240, 241];
pub const BORDER: [u8; 3] = [215, 224, 224];
pub const ACCENT_LIGHT: [u8; 3] = [20, 137, 142];
pub const ACCENT_MEDIA: [u8; 3] = [92, 91, 166];
pub const ACCENT_CLIMATE: [u8; 3] = [187, 91, 112];
pub const ACCENT_COOL: [u8; 3] = [66, 121, 186];
pub const ACCENT_SECURITY: [u8; 3] = [115, 103, 160];
pub const ACCENT_COVER: [u8; 3] = [69, 123, 164];
pub const ACCENT_FAN: [u8; 3] = [43, 139, 143];
pub const ACCENT_SCENE: [u8; 3] = [149, 104, 165];

/// The base colour behind cards and their transitions.
pub fn face_colour() -> [u8; 3] {
    if let Some(color) = super::visual_pack::active().and_then(|pack| pack.color("background")) {
        return color;
    }
    if custom() {
        ui_colour(SURFACE)
    } else {
        BLACK
    }
}

/// A ring's unlit track in Thaw's look.
fn track() -> [u8; 3] {
    BORDER
}

/// A list's highlight, in the theme's colour.
pub fn select() -> [u8; 3] {
    if custom() {
        ui_colour(SURFACE_MIST)
    } else {
        SELECT
    }
}

/// A screen's face: the Nest's original colour, or warm paper with a faint
/// mist tint. Gradients are cached, so turning the ring only redraws values.
pub fn face(background: [u8; 3]) -> Canvas {
    if !custom() {
        return canvas(background);
    }
    type Key = ([u8; 3], bool, u32, Theme, u64, bool);
    static FACES: std::sync::Mutex<Vec<(Key, Canvas)>> = std::sync::Mutex::new(Vec::new());
    let key = (
        background,
        PANEL.load(std::sync::atomic::Ordering::Relaxed),
        if PANEL.load(std::sync::atomic::Ordering::Relaxed) { side() } else { preview_side() },
        theme(),
        super::visual_pack::revision(),
        super::visual_pack::active().is_some(),
    );
    let mut faces = FACES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, face)) = faces.iter().find(|(k, _)| *k == key) {
        return face.clone();
    }
    let p = if let Some(pack) = super::visual_pack::active() {
        let mut p = canvas(pack.color("background").unwrap_or(ui_colour(SURFACE)));
        glow(&mut p, pack.color("surface_mist").unwrap_or(ui_colour(SURFACE_MIST)), 105.0, 95.0, 450.0, 0.85);
        let tint = if background == BLACK {
            pack.color("surface_card").unwrap_or(ui_colour(SURFACE_CARD))
        } else {
            ui_colour(background)
        };
        glow(&mut p, tint, 360.0, 350.0, 360.0, if background == BLACK { 0.52 } else { 0.075 });
        p
    } else if matches!(theme(), Theme::Cobalt | Theme::Juniper | Theme::Ember) {
        material_face(background)
    } else if theme() == Theme::Aurora {
        aurora_face(background)
    } else {
        let mut p = canvas(SURFACE);
        glow(&mut p, SURFACE_MIST, 105.0, 95.0, 450.0, 0.85);
        let tint = match background {
            BLACK => SURFACE_CARD,
            HEAT => ACCENT_CLIMATE,
            COOL => ACCENT_COOL,
            other => ui_colour(other),
        };
        glow(&mut p, tint, 360.0, 350.0, 360.0, if background == BLACK { 0.52 } else { 0.075 });
        p
    };
    if faces.len() >= 8 {
        faces.remove(0);
    }
    faces.push((key, p.clone()));
    p
}

/// The reviewed diagonal color travel and light pools, evaluated only on cache misses.
fn material_face(background: [u8; 3]) -> Canvas {
    type Stop = (f32, [u8; 3]);
    type Light = ([u8; 3], f32, f32, f32, f32);
    let (stops, lights, state): (&[Stop], &[Light], f32) = match theme() {
        Theme::Cobalt => (
            &[
                (0.0, [24, 94, 196]),
                (0.26, [22, 70, 169]),
                (0.56, [19, 48, 133]),
                (0.80, [29, 30, 107]),
                (1.0, [16, 24, 77]),
            ],
            &[([79, 184, 255], 50.0, 80.0, 300.0, 0.20), ([49, 159, 255], 430.0, 380.0, 300.0, 0.45)],
            0.045,
        ),
        Theme::Juniper => (
            &[
                (0.0, [255, 247, 214]),
                (0.24, [239, 242, 215]),
                (0.50, [219, 234, 208]),
                (0.78, [180, 208, 174]),
                (1.0, [132, 181, 148]),
            ],
            &[([255, 213, 129], 70.0, 80.0, 300.0, 0.21), ([58, 135, 104], 450.0, 390.0, 240.0, 0.20)],
            0.025,
        ),
        Theme::Ember => (
            &[
                (0.0, [88, 26, 87]),
                (0.28, [72, 22, 65]),
                (0.52, [51, 23, 48]),
                (0.74, [97, 39, 49]),
                (1.0, [120, 54, 35]),
            ],
            &[([203, 63, 132], 80.0, 90.0, 330.0, 0.30), ([255, 150, 65], 440.0, 400.0, 280.0, 0.30)],
            0.045,
        ),
        _ => unreachable!("only material presets call material_face"),
    };
    let mut p = canvas(ui_colour(SURFACE));
    let scale = p.scale();
    for y in 0..p.side {
        for x in 0..p.side {
            let progress = ((x as f32 + y as f32 + 1.0) / scale / (2.0 * SIZE as f32)).clamp(0.0, 1.0);
            let pair = stops.windows(2).find(|pair| progress <= pair[1].0).unwrap_or(&stops[stops.len() - 2..]);
            let t = ((progress - pair[0].0) / (pair[1].0 - pair[0].0)).clamp(0.0, 1.0);
            let rgb = [0, 1, 2]
                .map(|k| (pair[0].1[k] as f32 + (pair[1].1[k] as f32 - pair[0].1[k] as f32) * t).round() as u8);
            let rgb = p.rgb(rgb);
            let at = p.at(x, y);
            p.pixmap.data_mut()[at..at + 3].copy_from_slice(&rgb);
        }
    }
    for &(color, x, y, radius, strength) in lights {
        glow(&mut p, color, x, y, radius, strength);
    }
    if background != BLACK {
        glow(&mut p, ui_colour(background), 240.0, 310.0, 270.0, state);
    }
    p
}

/// A domain-coloured sky, with broad offset light pools. Its very fine,
/// deterministic dither breaks up eight-bit gradient bands without movement.
fn aurora_face(background: [u8; 3]) -> Canvas {
    let source = match background {
        BLACK | SURFACE | SURFACE_MIST => ACCENT_LIGHT,
        HEAT => ACCENT_CLIMATE,
        COOL => ACCENT_COOL,
        other => other,
    };
    let companion = match source {
        ACCENT_LIGHT | ACCENT_FAN | ACCENT_SECURITY => ACCENT_MEDIA,
        ACCENT_MEDIA | ACCENT_SCENE => ACCENT_COOL,
        ACCENT_CLIMATE => ACCENT_SCENE,
        ACCENT_COOL | ACCENT_COVER => ACCENT_FAN,
        _ => ACCENT_MEDIA,
    };
    let (accent, companion) = (ui_colour(source), ui_colour(companion));
    let mix = |from: [u8; 3], to: [u8; 3], amount: f32| -> [f32; 3] {
        [0, 1, 2].map(|k| from[k] as f32 + (to[k] as f32 - from[k] as f32) * amount)
    };
    let (top, mid, bottom) =
        (mix([12, 22, 47], accent, 0.30), mix([17, 25, 55], accent, 0.14), mix([23, 18, 48], companion, 0.30));
    let mut p = canvas(ui_colour(SURFACE));
    let (side, scale) = (p.side, p.scale());
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    for y in 0..side {
        let fy = (y as f32 + 0.5) / scale;
        let progress = fy / SIZE as f32;
        let (from, to, t) = if progress < 0.5 {
            (top, mid, smooth(progress * 2.0))
        } else {
            (mid, bottom, smooth((progress - 0.5) * 2.0))
        };
        for x in 0..side {
            let fx = (x as f32 + 0.5) / scale;
            let pool = |cx: f32, cy: f32, radius: f32, strength: f32| {
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() / radius;
                strength * (1.0 - d).max(0.0).powi(2)
            };
            let (a, b) = (pool(75.0, 115.0, 410.0, 0.28), pool(390.0, 395.0, 390.0, 0.24));
            let seed = x.wrapping_mul(73_856_093) ^ y.wrapping_mul(19_349_663);
            let dither = (seed & 255) as f32 / 255.0 - 0.5;
            let rgb = [0, 1, 2].map(|k| {
                let base = from[k] + (to[k] - from[k]) * t;
                let first = base + (accent[k] as f32 - base) * a;
                (first + (companion[k] as f32 - first) * b + dither).round().clamp(0.0, 255.0) as u8
            });
            let rgb = p.rgb(rgb);
            let at = p.at(x, y);
            p.pixmap.data_mut()[at..at + 3].copy_from_slice(&rgb);
        }
    }
    p
}

/// A soft radial glow of `c` round (cx, cy), `radius` out, `strength` (0..1)
/// at its middle.
pub fn glow(p: &mut Canvas, c: [u8; 3], cx: f32, cy: f32, radius: f32, strength: f32) {
    let c = p.rgb(c);
    let (s, side) = (p.scale(), p.side);
    let (cx, cy, radius) = (cx * s, cy * s, radius * s);
    let panel = p.panel;
    let data = p.pixmap.data_mut();
    for y in 0..side {
        let dy = y as f32 + 0.5 - cy;
        for x in 0..side {
            let dx = x as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt() / radius;
            if d >= 1.0 {
                continue;
            }
            let a = strength * (1.0 - d) * (1.0 - d);
            let at = 4 * if panel { x * side + (side - 1 - y) } else { y * side + x } as usize;
            for k in 0..3 {
                let old = data[at + k] as f32;
                data[at + k] = (old + (c[k] as f32 - old) * a).round() as u8;
            }
        }
    }
}

pub fn colour([r, g, b]: [u8; 3]) -> Color {
    Color::from_rgba8(r, g, b, 255)
}

pub fn alpha([r, g, b]: [u8; 3], a: f32) -> Color {
    Color::from_rgba8(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

pub const WHITE: [u8; 3] = [255, 255, 255];
pub const GREY: [u8; 3] = [168, 173, 181];
pub const DIM: [u8; 3] = [92, 96, 104];
pub const BLACK: [u8; 3] = [0, 0, 0];
pub const HEAT: [u8; 3] = [241, 90, 0];
pub const COOL: [u8; 3] = [26, 111, 216];
pub const MEDIA: [u8; 3] = [63, 209, 195];
pub const SELECT: [u8; 3] = [26, 115, 232];

thread_local! { static LITERAL_COLORS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// External scene colours are literal RGB; native layers use semantic mapping.
pub fn literal_colors<T>(literal: bool, draw: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            LITERAL_COLORS.with(|state| state.set(self.0));
        }
    }
    let old = LITERAL_COLORS.with(|state| state.replace(literal));
    let _restore = Restore(old);
    draw()
}

/// The old screens' semantic colours on paper. Arbitrary colours, including
/// a light's RGB, keep their value; pictures never pass through this map.
pub fn ui_colour(c: [u8; 3]) -> [u8; 3] {
    if LITERAL_COLORS.with(|literal| literal.get()) {
        return c;
    }
    if let Some(pack) = super::visual_pack::active() {
        let token = match c {
            WHITE | INK | [230, 233, 238] => "text",
            GREY | MUTED | DIM | [163, 173, 184] => "muted",
            SURFACE => "background",
            SURFACE_CARD => "surface_card",
            SURFACE_MIST => "surface_mist",
            BORDER => "border",
            HEAT | ACCENT_CLIMATE => "climate",
            COOL | ACCENT_COOL => "cool",
            MEDIA | ACCENT_MEDIA => "media",
            SELECT | ACCENT_LIGHT => "accent",
            ACCENT_SECURITY => "security",
            ACCENT_COVER => "cover",
            ACCENT_FAN => "fan",
            ACCENT_SCENE => "scene",
            [255, 59, 59] | [178, 65, 81] => "error",
            _ => "",
        };
        if let Some(color) = pack.color(token) {
            return color;
        }
    }
    if !custom() {
        return c;
    }
    let c = match c {
        WHITE => INK,
        GREY | [163, 173, 184] => MUTED,
        DIM => MUTED,
        HEAT => ACCENT_CLIMATE,
        COOL => ACCENT_COOL,
        MEDIA => ACCENT_MEDIA,
        SELECT => ACCENT_LIGHT,
        [230, 233, 238] => INK,
        other => other,
    };
    let palette: [[u8; 3]; 15] = match theme() {
        Theme::Cobalt => [
            [249, 248, 239],
            [221, 234, 250],
            [24, 64, 140],
            [31, 73, 146],
            [27, 74, 151],
            [84, 125, 188],
            [162, 237, 216],
            [226, 202, 255],
            [255, 207, 151],
            [176, 225, 255],
            [180, 237, 198],
            [191, 222, 255],
            [169, 236, 239],
            [255, 203, 229],
            [255, 187, 196],
        ],
        Theme::Juniper => [
            [29, 54, 46],
            [35, 64, 47],
            [233, 239, 224],
            [247, 248, 236],
            [211, 225, 205],
            [176, 196, 175],
            [28, 83, 64],
            [84, 66, 107],
            [116, 57, 34],
            [35, 76, 113],
            [31, 83, 58],
            [40, 79, 88],
            [25, 82, 78],
            [103, 60, 85],
            [131, 41, 51],
        ],
        Theme::Ember => [
            [255, 239, 224],
            [244, 218, 195],
            [38, 22, 33],
            [67, 39, 47],
            [61, 31, 39],
            [112, 71, 76],
            [151, 218, 183],
            [224, 177, 225],
            [255, 177, 114],
            [153, 202, 241],
            [159, 220, 183],
            [180, 198, 230],
            [147, 213, 211],
            [245, 176, 179],
            [255, 135, 153],
        ],
        Theme::Aurora => [
            [242, 246, 255],
            [155, 177, 209],
            [13, 18, 42],
            [28, 40, 72],
            [20, 31, 62],
            [66, 87, 127],
            [44, 231, 205],
            [173, 139, 255],
            [255, 168, 120],
            [90, 169, 255],
            [118, 237, 183],
            [103, 173, 255],
            [75, 219, 247],
            [245, 136, 207],
            [255, 103, 137],
        ],
        _ => return c,
    };
    let index = match c {
        INK => 0,
        MUTED => 1,
        SURFACE => 2,
        SURFACE_CARD => 3,
        SURFACE_MIST => 4,
        BORDER => 5,
        ACCENT_LIGHT => 6,
        ACCENT_MEDIA => 7,
        ACCENT_CLIMATE => 8,
        ACCENT_COOL => 9,
        ACCENT_SECURITY => 10,
        ACCENT_COVER => 11,
        ACCENT_FAN => 12,
        ACCENT_SCENE => 13,
        [255, 59, 59] | [178, 65, 81] => 14,
        _ => return c,
    };
    palette[index]
}

static PANEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PANEL_SIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(SIZE);

/// Draws for the unit's panel from now on: in the framebuffer's own layout,
/// so a frame goes to the display as it is, with no turning.
pub fn for_panel() {
    PANEL.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The panel's side in pixels from now on, as panel canvases and frames have
/// it: SIZE, or 320 on the gen 2.
pub fn set_side(side: u32) {
    PANEL_SIDE.store(side, std::sync::atomic::Ordering::Relaxed);
}

/// A frame's side in pixels (device::Frame).
pub fn side() -> u32 {
    PANEL_SIDE.load(std::sync::atomic::Ordering::Relaxed)
}

/// What a screen is drawn on. Its coordinates are always the display's,
/// upright; on the panel it holds the framebuffer's layout, the picture
/// turned a quarter anticlockwise in BGRX, as the panel shows the
/// framebuffer turned a quarter clockwise. Otherwise (previews) it holds
/// the picture upright in RGBA.
#[derive(Clone)]
pub struct Canvas {
    pub pixmap: Pixmap,
    panel: bool,
    /// Its side in pixels: SIZE, or a smaller panel's.
    side: u32,
}

impl Canvas {
    /// A colour as this canvas stores it.
    fn rgb(&self, [r, g, b]: [u8; 3]) -> [u8; 3] {
        if self.panel {
            [b, g, r]
        } else {
            [r, g, b]
        }
    }

    fn colour(&self, c: Color) -> Color {
        let u = c.to_color_u8();
        let rgb = [u.red(), u.green(), u.blue()];
        let mapped = ui_colour(rgb);
        let c = if rgb == mapped { c } else { Color::from_rgba8(mapped[0], mapped[1], mapped[2], u.alpha()) };
        if self.panel {
            Color::from_rgba(c.blue(), c.green(), c.red(), c.alpha()).unwrap_or(c)
        } else {
            c
        }
    }

    /// Pixels a unit: 1, or less on a smaller panel.
    pub fn scale(&self) -> f32 {
        self.side as f32 / SIZE as f32
    }

    /// Its side in pixels.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// Where upright paths, in units, land.
    fn transform(&self) -> Transform {
        let (s, side) = (self.scale(), self.side as f32);
        if self.panel {
            Transform::from_row(0.0, s, -s, 0.0, side, 0.0)
        } else {
            Transform::from_scale(s, s)
        }
    }

    /// The byte of upright pixel (x, y), which must be on the canvas.
    fn at(&self, x: u32, y: u32) -> usize {
        let side = self.side;
        4 * if self.panel { x * side + (side - 1 - y) } else { y * side + x } as usize
    }

    /// The pixels the upright rectangle (x, y, w, h), in units, covers.
    fn pixels(&self, x: i32, y: i32, w: usize, h: usize) -> (i32, i32, usize, usize) {
        let s = self.scale();
        if s == 1.0 {
            return (x, y, w, h);
        }
        let (x0, y0) = ((x as f32 * s).floor() as i32, (y as f32 * s).floor() as i32);
        let (x1, y1) = (((x + w as i32) as f32 * s).ceil() as i32, ((y + h as i32) as f32 * s).ceil() as i32);
        (x0, y0, (x1 - x0).max(0) as usize, (y1 - y0).max(0) as usize)
    }

    /// Puts back the upright rectangle (x, y, w, h), in units, from `still`.
    fn restore(&mut self, still: &Canvas, x: i32, y: i32, w: usize, h: usize) {
        let (x, y, w, h) = self.pixels(x, y, w, h);
        self.restore_pixels(still, x, y, w, h);
    }

    /// Puts back the upright rectangle (x, y, w, h), in pixels, from `still`.
    fn restore_pixels(&mut self, still: &Canvas, x: i32, y: i32, w: usize, h: usize) {
        let side = self.side;
        let (x0, y0) = (x.max(0) as u32, y.max(0) as u32);
        let (x1, y1) = ((x + w as i32).clamp(0, side as i32) as u32, (y + h as i32).clamp(0, side as i32) as u32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let from = still.pixmap.data();
        let to = self.pixmap.data_mut();
        if self.panel {
            // An upright column is a framebuffer row.
            for column in x0..x1 {
                let (a, b) = (4 * (column * side + (side - y1)) as usize, 4 * (column * side + (side - y0)) as usize);
                to[a..b].copy_from_slice(&from[a..b]);
            }
        } else {
            for row in y0..y1 {
                let (a, b) = (4 * (row * side + x0) as usize, 4 * (row * side + x1) as usize);
                to[a..b].copy_from_slice(&from[a..b]);
            }
        }
    }

    fn fill_path(&mut self, path: &tiny_skia::Path, c: Color) {
        let (c, transform) = (self.colour(c), self.transform());
        self.pixmap.fill_path(path, &paint(c), FillRule::Winding, transform, None);
    }
}

impl Canvas {
    /// A frame as a canvas in the upright layout (previews and tests).
    #[cfg(test)]
    pub fn from_frame(frame: Vec<u8>) -> Canvas {
        let side = ((frame.len() / 4) as f64).sqrt().round() as u32;
        Canvas {
            pixmap: Pixmap::from_vec(frame, tiny_skia::IntSize::from_wh(side, side).expect("a side"))
                .expect("a square frame"),
            panel: false,
            side,
        }
    }
}

impl Canvas {
    /// The picture upright, as RGB (a preview drawn small elsewhere).
    pub fn rgb_upright(&self) -> Vec<u8> {
        let data = self.pixmap.data();
        let mut out = Vec::with_capacity((self.side * self.side * 3) as usize);
        for y in 0..self.side {
            for x in 0..self.side {
                let at = self.at(x, y);
                let px = [data[at], data[at + 1], data[at + 2]];
                out.extend(if self.panel { [px[2], px[1], px[0]] } else { px });
            }
        }
        out
    }
}

pub fn canvas(background: [u8; 3]) -> Canvas {
    canvas_for(background, PANEL.load(std::sync::atomic::Ordering::Relaxed))
}

fn canvas_for(background: [u8; 3], panel: bool) -> Canvas {
    canvas_sized(background, panel, if panel { side() } else { preview_side() })
}

/// A preview's side: SIZE, or in tests what preview_at set on this thread.
fn preview_side() -> u32 {
    #[cfg(test)]
    return PREVIEW_SIDE.with(|side| side.get());
    #[cfg(not(test))]
    SIZE
}

#[cfg(test)]
thread_local! {
    static PREVIEW_SIDE: std::cell::Cell<u32> = const { std::cell::Cell::new(SIZE) };
}

/// Previews drawn `side` pixels across on this thread from now on: how a
/// smaller panel (the gen 2's) shows the screens, in tests.
#[cfg(test)]
pub fn preview_at(side: u32) {
    PREVIEW_SIDE.with(|cell| cell.set(side));
}

fn canvas_sized(background: [u8; 3], panel: bool, side: u32) -> Canvas {
    let mut canvas = Canvas { pixmap: Pixmap::new(side, side).expect("a panel's side"), panel, side };
    let background = canvas.rgb(background);
    canvas.pixmap.fill(colour(background));
    canvas
}

fn paint(c: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(c);
    paint.anti_alias = true;
    paint
}

/// The angle of tick `i` of `n`, in degrees clockwise from straight up.
pub fn tick_angle(i: usize, n: usize) -> f32 {
    -SPAN / 2.0 + SPAN * i as f32 / (n.max(2) - 1) as f32
}

/// Where on the ring a place `t` ticks round is, in degrees; past either
/// end too (below 0, or past the last tick), into the gap at the foot.
pub fn ring_angle(t: f32) -> f32 {
    -SPAN / 2.0 + SPAN * t / (TICKS - 1) as f32
}

/// A tick's shape: the ring's own, long (the dial's target, reaching in),
/// or wide (the temperature now, as the Nest marks it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Short,
    Long,
    Wide,
}

impl RingPixel {
    fn cover(&self, shape: Shape) -> u8 {
        match shape {
            Shape::Short => self.short,
            Shape::Long => self.long,
            Shape::Wide => self.wide,
        }
    }
}

/// The whole ring, each tick coloured by `of(i)`; `mark` ticks drawn long
/// and white, as the dial's target.
pub fn ring(canvas: &mut Canvas, of: impl Fn(usize) -> Color, marks: &[usize]) {
    ring_shaped(canvas, |i| if marks.contains(&i) { (colour(WHITE), Shape::Long) } else { (of(i), Shape::Short) });
}

/// The whole ring, each tick's colour and shape from `of(i)`.
///
/// Drawn from the ring's coverage, worked out once (ring_pixels): every
/// pixel near a tick, which tick, and how much of it each shape covers. A
/// frame then only blends those, where stroking 150 lines took most of a
/// frame on the unit.
pub fn ring_shaped(canvas: &mut Canvas, of: impl Fn(usize) -> (Color, Shape)) {
    if custom() {
        return arc(canvas, None, of);
    }
    let mut colours = [[0u16; 4]; TICKS];
    let mut shapes = [Shape::Short; TICKS];
    for (i, c) in colours.iter_mut().enumerate() {
        let (tint, shape) = of(i);
        let u = canvas.colour(tint).to_color_u8();
        *c = [u.red() as u16, u.green() as u16, u.blue() as u16, u.alpha() as u16];
        shapes[i] = shape;
    }
    let panel = canvas.panel;
    let pixels = ring_pixels(canvas.side);
    let data = canvas.pixmap.data_mut();
    for p in pixels {
        let tick = p.tick as usize;
        let cover = p.cover(shapes[tick]) as u16;
        let [r, g, b, a] = colours[tick];
        let a = cover * a / 255;
        if a == 0 {
            continue;
        }
        let at = 4 * if panel { p.panel } else { p.upright } as usize;
        let blend = |d: u8, s: u16| ((s * a + d as u16 * (255 - a)) / 255) as u8;
        data[at] = blend(data[at], r);
        data[at + 1] = blend(data[at + 1], g);
        data[at + 2] = blend(data[at + 2], b);
    }
}

/// Something drawn over the ring: its box (x, y, width, height, upright)
/// and the ticks under it.
type Drawn = ((i32, i32, usize, usize), std::ops::RangeInclusive<usize>);

/// One of Thaw's circles over its arc: where, how big, its colour (RGBA).
type Extra = (f32, f32, f32, [u8; 4]);

/// A value screen kept between frames, so a frame redraws only what
/// changed: ticks whose colour changed, and the number when it changed,
/// over the screen's still part.
pub struct Live {
    still: Canvas,
    drawn: [[u16; 4]; TICKS],
    shapes: [Shape; TICKS],
    fresh: bool,
    number: String,
    /// The old number's glyphs, (x, y, width, height), upright, in pixels.
    glyphs: Vec<(i32, i32, usize, usize)>,
    /// The upright columns (the panel's rows) this frame changed, in pixels.
    pub columns: Option<(u32, u32)>,
    /// What Thaw's arc drew over itself last frame (its knob, dots and
    /// rounded ends): each one's box, and the ticks under it.
    extras: Vec<(Extra, Drawn)>,
}

impl Live {
    pub fn new(still: &Canvas) -> Live {
        Live {
            still: still.clone(),
            drawn: [[0; 4]; TICKS],
            shapes: [Shape::Short; TICKS],
            fresh: true,
            number: String::new(),
            glyphs: Vec::new(),
            columns: None,
            extras: Vec::new(),
        }
    }

    fn changed(&mut self, from: u32, to: u32) {
        let (a, b) = self.columns.unwrap_or((from, to));
        self.columns = Some((a.min(from), b.max(to)));
    }

    /// Puts the upright rectangle (x, y, w, h) of `canvas` back as the still
    /// part has it, and has `ticks` drawn again over it: for what's drawn
    /// over the ring each frame (the temperature now's number), as it fades.
    pub fn clear(
        &mut self,
        canvas: &mut Canvas,
        (x, y, w, h): (i32, i32, usize, usize),
        ticks: std::ops::RangeInclusive<usize>,
    ) {
        canvas.restore(&self.still, x, y, w, h);
        let (x, _, w, _) = canvas.pixels(x, y, w, h);
        self.changed(x.max(0) as u32, (x + w as i32).clamp(0, canvas.side as i32) as u32);
        for tick in ticks {
            if let Some(drawn) = self.drawn.get_mut(tick) {
                *drawn = [u16::MAX; 4];
            }
        }
    }
}

/// The ring as ring() draws it, on a Live screen: only ticks that changed.
pub fn ring_live(canvas: &mut Canvas, live: &mut Live, of: impl Fn(usize) -> Color, marks: &[usize]) {
    ring_shaped_live(canvas, live, |i| {
        if marks.contains(&i) {
            (colour(WHITE), Shape::Long)
        } else {
            (of(i), Shape::Short)
        }
    });
}

/// The ring as ring_shaped() draws it, on a Live screen: only ticks that changed.
pub fn ring_shaped_live(canvas: &mut Canvas, live: &mut Live, of: impl Fn(usize) -> (Color, Shape)) {
    if custom() {
        return arc(canvas, Some(live), of);
    }
    let (panel, side) = (canvas.panel, canvas.side);
    for tick in 0..TICKS {
        let (tint, shape) = of(tick);
        let u = canvas.colour(tint).to_color_u8();
        let colour = [u.red() as u16, u.green() as u16, u.blue() as u16, u.alpha() as u16];
        if !live.fresh && live.drawn[tick] == colour && live.shapes[tick] == shape {
            continue;
        }
        (live.drawn[tick], live.shapes[tick]) = (colour, shape);
        let [r, g, b, a] = colour;
        let still = live.still.pixmap.data();
        let data = canvas.pixmap.data_mut();
        let (mut low, mut high) = (u32::MAX, 0);
        for p in tick_pixels(side, tick) {
            let at = 4 * if panel { p.panel } else { p.upright } as usize;
            let cover = p.cover(shape) as u16 * a / 255;
            let blend = |d: u8, s: u16| ((s * cover + d as u16 * (255 - cover)) / 255) as u8;
            data[at] = blend(still[at], r);
            data[at + 1] = blend(still[at + 1], g);
            data[at + 2] = blend(still[at + 2], b);
            let column = p.upright % side;
            (low, high) = (low.min(column), high.max(column));
        }
        if low <= high {
            live.changed(low, high);
        }
    }
}

/// Draws `text` as text_at does on a Live screen, the same text again
/// drawing nothing: the old text's glyphs go back to the still part first.
#[allow(clippy::too_many_arguments)]
pub fn number_live(canvas: &mut Canvas, live: &mut Live, parts: &[(&FontArc, f32, f32, f32, &str, f32)], c: [u8; 3]) {
    let key =
        parts.iter().map(|(_, size, x, y, text, _)| format!("{size}/{x}/{y}/{text}")).collect::<Vec<_>>().join("|");
    if !live.fresh && key == live.number {
        return;
    }
    let side = canvas.side as i32;
    for (x, y, w, h) in std::mem::take(&mut live.glyphs) {
        canvas.restore_pixels(&live.still, x, y, w, h);
        live.changed(x.max(0) as u32, (x + w as i32).clamp(0, side) as u32);
    }
    for &(font, size, x, y, text, spacing) in parts {
        let mut glyphs = Vec::new();
        text_with(canvas, font, size, x, y, text, spacing, c, 1.0, &mut glyphs);
        for &(gx, _, gw, _) in &glyphs {
            live.changed(gx.max(0) as u32, (gx + gw as i32).clamp(0, side) as u32);
        }
        live.glyphs.extend(glyphs);
    }
    live.number = key;
}

/// Marks a Live screen drawn: from now on only what changes is.
pub fn settle(live: &mut Live) {
    live.fresh = false;
}

struct RingPixel {
    /// The pixel in each layout (Canvas).
    upright: u32,
    panel: u32,
    tick: u8,
    /// How much of it a tick covers, of 255: a short tick, a long one (the
    /// target's mark), and a wide one (the temperature now).
    short: u8,
    long: u8,
    wide: u8,
}

fn ring_pixels(side: u32) -> &'static [RingPixel] {
    &ring_geometry(side).0
}

/// Each tick's pixels in ring_pixels.
fn tick_pixels(side: u32, tick: usize) -> &'static [RingPixel] {
    let (pixels, starts) = ring_geometry(side);
    &pixels[starts[tick]..starts[tick + 1]]
}

/// A ring's pixels and where each tick's start, as worked out for a side.
type Geometry = (Vec<RingPixel>, Vec<usize>);

/// `make(side)`, worked out once per side (a process draws for one panel,
/// and tests at SIZE).
fn per_side(
    cache: &'static std::sync::Mutex<Vec<(u32, &'static Geometry)>>,
    side: u32,
    make: fn(u32) -> Geometry,
) -> &'static Geometry {
    let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, geometry)) = cache.iter().find(|(s, _)| *s == side) {
        return geometry;
    }
    let geometry: &'static Geometry = Box::leak(Box::new(make(side)));
    cache.push((side, geometry));
    geometry
}

/// Pixels sorted by tick, and each tick's first.
fn by_tick(mut pixels: Vec<RingPixel>) -> Geometry {
    pixels.sort_by_key(|p| p.tick);
    let mut starts = vec![0; TICKS + 1];
    for p in &pixels {
        starts[p.tick as usize + 1] += 1;
    }
    for i in 0..TICKS {
        starts[i + 1] += starts[i];
    }
    (pixels, starts)
}

/// Porcelain's quiet value arc: a slim line, without a luminous halo.
const ARC: f32 = 212.0;
const BAND: f32 = 4.0;
const HALO: f32 = 6.0;
/// Thaw's knob (where the ring is set) and dot (the temperature now).
const KNOB: f32 = 10.0;
const DOT: f32 = 4.5;

/// Thaw's arc, as ring_geometry is the ticks': each pixel of the band
/// and its glow, by the tick (the slice of the arc) it's in; `short` the
/// band's cover, `long` the glow's.
fn arc_geometry(side: u32) -> &'static Geometry {
    static CACHE: std::sync::Mutex<Vec<(u32, &'static Geometry)>> = std::sync::Mutex::new(Vec::new());
    per_side(&CACHE, side, |side| {
        let mut pixels = Vec::new();
        let step = SPAN / (TICKS - 1) as f32;
        let s = side as f32 / SIZE as f32;
        let (centre, arc, band, halo) = (side as f32 / 2.0, ARC * s, BAND * s, HALO * s);
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
                let off = ((dx * dx + dy * dy).sqrt() - arc).abs();
                if off > halo {
                    continue;
                }
                let angle = dx.atan2(-dy).to_degrees();
                let at = (angle + SPAN / 2.0) / step;
                if !(-0.5..=(TICKS - 1) as f32 + 0.5).contains(&at) {
                    continue; // the ends' round caps are drawn as extras
                }
                let tick = at.round().clamp(0.0, (TICKS - 1) as f32) as u8;
                let cover = ((band + 0.5 - off).clamp(0.0, 1.0) * 255.0).round() as u8;
                let glow = ((1.0 - off / halo).powi(2) * 255.0).round() as u8;
                pixels.push(RingPixel {
                    upright: y * side + x,
                    panel: x * side + (side - 1 - y),
                    tick,
                    short: cover,
                    long: glow,
                    wide: 0,
                });
            }
        }
        by_tick(pixels)
    })
}

/// A point on Thaw's arc at tick `at` (fractional), `radius` out.
fn on_arc(at: f32, radius: f32) -> (f32, f32) {
    let angle = (-SPAN / 2.0 + SPAN * at / (TICKS - 1) as f32).to_radians();
    (CENTRE + radius * angle.sin(), CENTRE - radius * angle.cos())
}

/// Whether a tick's colour is the ring's unlit one: the Nest's dim ticks,
/// or nothing.
fn unlit(c: Color) -> bool {
    let u = c.to_color_u8();
    u.alpha() < 8 || [u.red(), u.green(), u.blue()] == DIM
}

/// Thaw's ring: one arc on a faint track, each tick's slice in its
/// colour (lit slices glowing), rounded at its ends and where it's lit; a
/// long tick (the set value) a white knob, a wide one (the temperature now)
/// a dot. On a Live screen only the slices that changed, and what was
/// drawn over them, are drawn again.
fn arc(canvas: &mut Canvas, mut live: Option<&mut Live>, of: impl Fn(usize) -> (Color, Shape)) {
    let ticks: Vec<(Color, Shape)> = (0..TICKS).map(&of).collect();
    // Each slice's colour: a mark takes its neighbour's, so the arc runs on
    // under its knob or dot.
    let band = |i: usize| -> (Color, bool) {
        let pick = |j: usize| ticks.get(j).filter(|(_, shape)| *shape == Shape::Short).map(|(c, _)| *c);
        let c = match ticks[i] {
            (c, Shape::Short) => c,
            _ => pick(i.wrapping_sub(1)).or_else(|| pick(i + 1)).unwrap_or(colour(track())),
        };
        if unlit(c) {
            (colour(track()), false)
        } else {
            (c, true)
        }
    };
    let slices: Vec<(Color, bool)> = (0..TICKS).map(band).collect();
    // What goes over the arc: its rounded ends, where it's lit, the knob and dot.
    let mut extras: Vec<(f32, f32, f32, Color)> = Vec::new();
    let ends = [(0usize, -0.5f32), (TICKS - 1, TICKS as f32 - 0.5)];
    for (tick, at) in ends {
        let (x, y) = on_arc(at, ARC);
        extras.push((x, y, BAND, slices[tick].0));
    }
    for i in 0..TICKS - 1 {
        if slices[i].1 != slices[i + 1].1 {
            let (lit, at) = if slices[i].1 { (i, i as f32 + 0.5) } else { (i + 1, i as f32 + 0.5) };
            let (x, y) = on_arc(at, ARC);
            extras.push((x, y, BAND, slices[lit].0));
        }
    }
    for (i, (c, shape)) in ticks.iter().enumerate() {
        let (x, y) = on_arc(i as f32, ARC);
        match shape {
            Shape::Long => {
                let edge = if slices[i].1 { slices[i].0 } else { colour(BORDER) };
                extras.push((x, y, KNOB + 1.5, edge));
                extras.push((x, y, KNOB, colour(SURFACE_CARD)));
                if slices[i].1 {
                    extras.push((x, y, 4.5, slices[i].0));
                }
            }
            Shape::Wide => extras.push((x, y, DOT, *c)),
            Shape::Short => {}
        }
    }
    let boxed = |&(x, y, r, _): &(f32, f32, f32, Color)| {
        let pad = r + 2.0;
        let rect = (
            (x - pad).floor() as i32,
            (y - pad).floor() as i32,
            (2.0 * pad).ceil() as usize + 1,
            (2.0 * pad).ceil() as usize + 1,
        );
        let angle = (x - CENTRE).atan2(CENTRE - y).to_degrees();
        let at = (angle + SPAN / 2.0) / (SPAN / (TICKS - 1) as f32);
        let reach = (pad / ARC).to_degrees() / (SPAN / (TICKS - 1) as f32) + 1.0;
        let (low, high) =
            ((at - reach).floor().max(0.0) as usize, ((at + reach).ceil().max(0.0) as usize).min(TICKS - 1));
        (rect, low..=high)
    };
    let key = |&(x, y, r, c): &(f32, f32, f32, Color)| -> Extra {
        let u = c.to_color_u8();
        (x, y, r, [u.red(), u.green(), u.blue(), u.alpha()])
    };
    let new: Vec<(Extra, Drawn)> = extras.iter().map(|e| (key(e), boxed(e))).collect();
    // Which circles draw again: only those that moved or changed, or whose
    // slices or neighbours did; the rest (the arc's ends, a knob at rest)
    // stay as they are, so a frame shows only what moved.
    let mut redraw = vec![live.as_deref().is_none_or(|l| l.fresh); new.len()];
    if let Some(live) = live.as_deref_mut() {
        let mut changed: Vec<bool> = slices
            .iter()
            .enumerate()
            .map(|(tick, &(tint, lit))| {
                let u = canvas.colour(tint).to_color_u8();
                let colour = [u.red() as u16, u.green() as u16, u.blue() as u16, u.alpha() as u16];
                let shape = if lit { Shape::Wide } else { Shape::Short };
                live.fresh || live.drawn[tick] != colour || live.shapes[tick] != shape
            })
            .collect();
        let previous = std::mem::take(&mut live.extras);
        let overlaps = |a: &(i32, i32, usize, usize), b: &(i32, i32, usize, usize)| {
            a.0 < b.0 + b.2 as i32 && b.0 < a.0 + a.2 as i32 && a.1 < b.1 + b.3 as i32 && b.1 < a.1 + a.3 as i32
        };
        let mut cleared = vec![false; previous.len()];
        for (j, (extra, _)) in new.iter().enumerate() {
            redraw[j] = !previous.iter().any(|(old, _)| old == extra);
        }
        loop {
            let mut more = false;
            for (i, (old, (rect, under))) in previous.iter().enumerate() {
                if cleared[i] {
                    continue;
                }
                let gone = !new.iter().any(|(extra, _)| extra == old);
                let under_changed = under.clone().any(|t| changed[t]);
                let near = new.iter().zip(&redraw).any(|((_, (r, _)), &again)| again && overlaps(r, rect))
                    || previous.iter().zip(&cleared).any(|((_, (r, _)), &c)| c && overlaps(r, rect));
                if gone || under_changed || near {
                    cleared[i] = true;
                    more = true;
                    for t in under.clone() {
                        changed[t] = true;
                    }
                    for (j, (extra, _)) in new.iter().enumerate() {
                        if extra == old {
                            redraw[j] = true;
                        }
                    }
                }
            }
            if !more {
                break;
            }
        }
        for (i, (_, (rect, under))) in previous.into_iter().enumerate() {
            if cleared[i] {
                live.clear(canvas, rect, under);
            }
        }
    }
    let (panel, side) = (canvas.panel, canvas.side);
    let (pixels, starts) = arc_geometry(side);
    for (tick, &(tint, lit)) in slices.iter().enumerate() {
        let u = canvas.colour(tint).to_color_u8();
        let colour = [u.red() as u16, u.green() as u16, u.blue() as u16, u.alpha() as u16];
        let shape = if lit { Shape::Wide } else { Shape::Short };
        if let Some(live) = live.as_deref_mut() {
            if !live.fresh && live.drawn[tick] == colour && live.shapes[tick] == shape {
                continue;
            }
            (live.drawn[tick], live.shapes[tick]) = (colour, shape);
        }
        let [r, g, b, a] = colour;
        let (mut low, mut high) = (u32::MAX, 0);
        for p in &pixels[starts[tick]..starts[tick + 1]] {
            let at = 4 * if panel { p.panel } else { p.upright } as usize;
            let band = p.short as u32 * a as u32 / 255;
            let cover = band as u16;
            let from = match live.as_deref() {
                Some(live) => {
                    [live.still.pixmap.data()[at], live.still.pixmap.data()[at + 1], live.still.pixmap.data()[at + 2]]
                }
                None => {
                    let data = canvas.pixmap.data();
                    [data[at], data[at + 1], data[at + 2]]
                }
            };
            let data = canvas.pixmap.data_mut();
            let blend = |d: u8, s: u16| ((s * cover + d as u16 * (255 - cover)) / 255) as u8;
            data[at] = blend(from[0], r);
            data[at + 1] = blend(from[1], g);
            data[at + 2] = blend(from[2], b);
            let column = p.upright % side;
            (low, high) = (low.min(column), high.max(column));
        }
        if let (Some(live), true) = (live.as_deref_mut(), low <= high) {
            live.changed(low, high);
        }
    }
    for ((extra, (key, drawn)), again) in extras.iter().zip(new).zip(redraw) {
        let (x, y, r, c) = *extra;
        if again {
            circle(canvas, x, y, r, c);
        }
        if let Some(live) = live.as_deref_mut() {
            let (rect, _) = &drawn;
            if again {
                let (x, _, w, _) = canvas.pixels(rect.0, rect.1, rect.2, rect.3);
                live.changed(x.max(0) as u32, (x + w as i32).clamp(0, side as i32) as u32);
            }
            live.extras.push((key, drawn));
        }
    }
}

/// Works out both rings' shapes ahead of their first frame, which would
/// otherwise wait for them (half a second on the unit).
pub fn warm() {
    let _ = (ring_geometry(side()), arc_geometry(side()));
}

fn ring_geometry(side: u32) -> &'static Geometry {
    static CACHE: std::sync::Mutex<Vec<(u32, &'static Geometry)>> = std::sync::Mutex::new(Vec::new());
    per_side(&CACHE, side, |side| by_tick(ring_pixels_unsorted(side)))
}

fn ring_pixels_unsorted(side: u32) -> Vec<RingPixel> {
    {
        let mut pixels = Vec::new();
        let s = side as f32 / SIZE as f32;
        let (centre, ring) = (side as f32 / 2.0, RING * s);
        let (inner, outer) = (ring - MARK * s - 1.0, ring + 1.0);
        // Each tick a wedge, as the Nest's: `half` its half width at its
        // inner end and at the rim.
        let cover = |distance: f32, radius: f32, (inner, rim): (f32, f32), length: f32| {
            let (inner, rim, length) = (inner * s, rim * s, length * s);
            let along_tick = ((radius - (ring - length)) / length).clamp(0.0, 1.0);
            let half = inner + (rim - inner) * along_tick;
            let across = (half + 0.5 - distance).clamp(0.0, 1.0);
            let along = (radius - (ring - length) + 0.5).clamp(0.0, 1.0) * (ring + 0.5 - radius).clamp(0.0, 1.0);
            (across * along * 255.0).round() as u8
        };
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
                let radius = (dx * dx + dy * dy).sqrt();
                if radius < inner || radius > outer {
                    continue;
                }
                let angle = dx.atan2(-dy).to_degrees();
                let tick = ((angle + SPAN / 2.0) / SPAN * (TICKS - 1) as f32).round();
                if !(0.0..TICKS as f32).contains(&tick) {
                    continue;
                }
                let distance = radius * (angle - tick_angle(tick as usize, TICKS)).to_radians().sin().abs();
                // The ring's ticks slim, as the Nest's; its marks wedges,
                // broadest at the rim.
                let (short, long) =
                    (cover(distance, radius, (1.2, 1.2), TICK), cover(distance, radius, (2.3, 4.3), MARK));
                let wide = cover(distance, radius, (2.8, 3.3), TICK);
                if short > 0 || long > 0 || wide > 0 {
                    pixels.push(RingPixel {
                        upright: y * side + x,
                        panel: x * side + (side - 1 - y),
                        tick: tick as u8,
                        short,
                        long,
                        wide,
                    });
                }
            }
        }
        pixels
    }
}

/// The tick that shows `fraction` (0..1) of the ring.
pub fn tick_at(fraction: f32) -> usize {
    ((fraction.clamp(0.0, 1.0) * (TICKS - 1) as f32).round()) as usize
}

/// A square RGB picture `size` wide, centred on (cx, cy), its corners
/// rounded to `radius`.
pub fn picture(canvas: &mut Canvas, rgb: &[u8], size: u32, cx: f32, cy: f32, radius: f32) {
    picture_scaled(canvas, rgb, size, size, cx, cy, radius);
}

/// picture() in pixels: the picture drawn as it is, `size` pixels wide.
fn picture_px(canvas: &mut Canvas, rgb: &[u8], size: u32, cx: f32, cy: f32, radius: f32) {
    let (x0, y0) = ((cx - size as f32 / 2.0).round() as i32, (cy - size as f32 / 2.0).round() as i32);
    let edge = size as f32 - radius;
    let side = canvas.side as i32;
    for y in 0..size {
        let (py, fy) = (y0 + y as i32, y as f32 + 0.5);
        if !(0..side).contains(&py) {
            continue;
        }
        for x in 0..size {
            let (px, fx) = (x0 + x as i32, x as f32 + 0.5);
            if !(0..side).contains(&px) {
                continue;
            }
            // How much of the pixel is inside the rounded corners.
            let (ex, ey) = ((radius - fx).max(fx - edge).max(0.0), (radius - fy).max(fy - edge).max(0.0));
            let cover =
                if ex > 0.0 && ey > 0.0 { (radius - (ex * ex + ey * ey).sqrt() + 0.5).clamp(0.0, 1.0) } else { 1.0 };
            if cover <= 0.0 {
                continue;
            }
            let from = 3 * (y * size + x) as usize;
            let colour = canvas.rgb([rgb[from], rgb[from + 1], rgb[from + 2]]);
            let at = canvas.at(px as u32, py as u32);
            let data = canvas.pixmap.data_mut();
            if cover >= 1.0 {
                // Inside: the picture's own pixel, nothing to blend.
                data[at..at + 3].copy_from_slice(&colour);
                continue;
            }
            for (channel, value) in colour.into_iter().enumerate() {
                let old = data[at + channel] as f32;
                data[at + channel] = (old + (value as f32 - old) * cover).round() as u8;
            }
        }
    }
}

/// A square picture `size` wide drawn `side` wide (no larger), centred on
/// (cx, cy), over what's there: each pixel the average of those it covers,
/// as solid as `alpha` says (all of it without). `side`, `cx` and `cy`
/// are in units.
pub fn picture_over(canvas: &mut Canvas, rgb: &[u8], alpha: Option<&[u8]>, size: u32, side: u32, cx: f32, cy: f32) {
    let s = canvas.scale();
    let (side, cx, cy, bound) =
        (((side as f32 * s).round() as u32).min(size).max(1), cx * s, cy * s, canvas.side as i32);
    let (x0, y0) = ((cx - side as f32 / 2.0).round() as i32, (cy - side as f32 / 2.0).round() as i32);
    for y in 0..side {
        let py = y0 + y as i32;
        if !(0..bound).contains(&py) {
            continue;
        }
        let (sy0, sy1) = (y * size / side, ((y + 1) * size / side).max(y * size / side + 1));
        for x in 0..side {
            let px = x0 + x as i32;
            if !(0..bound).contains(&px) {
                continue;
            }
            let (sx0, sx1) = (x * size / side, ((x + 1) * size / side).max(x * size / side + 1));
            // Colour weighted by how solid each pixel is, so a see-through
            // edge doesn't darken it.
            let (mut sum, mut solid) = ([0u32; 3], 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let at = (sy * size + sx) as usize;
                    let a = alpha.map_or(255, |alpha| alpha[at] as u32);
                    solid += a;
                    for k in 0..3 {
                        sum[k] += rgb[3 * at + k] as u32 * a;
                    }
                }
            }
            if solid == 0 {
                continue;
            }
            let cover = solid as f32 / (255 * (sy1 - sy0) * (sx1 - sx0)) as f32;
            let colour = canvas.rgb(sum.map(|v| (v / solid) as u8));
            let at = canvas.at(px as u32, py as u32);
            let data = canvas.pixmap.data_mut();
            for (channel, value) in colour.into_iter().enumerate() {
                let old = data[at + channel] as f32;
                data[at + channel] = (old + (value as f32 - old) * cover).round() as u8;
            }
        }
    }
}

/// Pack image primitive: bilinear resize in either direction, retaining alpha.
#[allow(clippy::too_many_arguments)]
pub fn picture_resized(
    canvas: &mut Canvas,
    rgb: &[u8],
    alpha: Option<&[u8]>,
    size: u32,
    side: f32,
    cx: f32,
    cy: f32,
    opacity: f32,
) {
    let scale = canvas.scale();
    let side = (side * scale).round().clamp(1.0, 480.0) as u32;
    let x0 = (cx * scale - side as f32 / 2.0).round() as i32;
    let y0 = (cy * scale - side as f32 / 2.0).round() as i32;
    let ratio = size as f32 / side as f32;
    for y in 0..side {
        let py = y0 + y as i32;
        if py < 0 || py >= canvas.side as i32 {
            continue;
        }
        let fy = ((y as f32 + 0.5) * ratio - 0.5).clamp(0.0, (size - 1) as f32);
        let (sy, wy) = (fy as u32, fy.fract());
        for x in 0..side {
            let px = x0 + x as i32;
            if px < 0 || px >= canvas.side as i32 {
                continue;
            }
            let fx = ((x as f32 + 0.5) * ratio - 0.5).clamp(0.0, (size - 1) as f32);
            let (sx, wx) = (fx as u32, fx.fract());
            let mut sum = [0.0; 3];
            let mut solid = 0.0;
            for (row, rw) in [(sy, 1.0 - wy), ((sy + 1).min(size - 1), wy)] {
                for (col, cw) in [(sx, 1.0 - wx), ((sx + 1).min(size - 1), wx)] {
                    let at = (row * size + col) as usize;
                    let a = alpha.map_or(255, |alpha| alpha[at]) as f32 / 255.0 * rw * cw;
                    solid += a;
                    for k in 0..3 {
                        sum[k] += rgb[at * 3 + k] as f32 * a;
                    }
                }
            }
            if solid <= 0.0 {
                continue;
            }
            let rgb = canvas.rgb(sum.map(|v| (v / solid).round() as u8));
            let a = solid * opacity;
            let at = canvas.at(px as u32, py as u32);
            let data = canvas.pixmap.data_mut();
            for k in 0..3 {
                data[at + k] = (data[at + k] as f32 * (1.0 - a) + rgb[k] as f32 * a).round() as u8;
            }
        }
    }
}

/// A square RGB picture `size` wide drawn `side` wide (smaller), each pixel
/// the average of those it covers, centred on (cx, cy), corners rounded.
pub fn picture_scaled(canvas: &mut Canvas, rgb: &[u8], size: u32, side: u32, cx: f32, cy: f32, radius: f32) {
    let s = canvas.scale();
    let (pixels, cx, cy, radius) = (((side.min(size) as f32) * s).round() as u32, cx * s, cy * s, radius * s);
    if pixels >= size {
        return picture_px(canvas, rgb, size, cx, cy, radius);
    }
    picture_px(canvas, &downsample(rgb, size, pixels), pixels, cx, cy, radius);
}

/// A square RGB picture `size` wide as `side` wide, each pixel the average
/// of those it covers.
fn downsample(rgb: &[u8], size: u32, side: u32) -> Vec<u8> {
    let mut small = Vec::with_capacity((side * side * 3) as usize);
    for y in 0..side {
        let (y0, y1) = (y * size / side, ((y + 1) * size / side).max(y * size / side + 1));
        for x in 0..side {
            let (x0, x1) = (x * size / side, ((x + 1) * size / side).max(x * size / side + 1));
            let mut sum = [0u32; 3];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let at = 3 * (sy * size + sx) as usize;
                    for k in 0..3 {
                        sum[k] += rgb[at + k] as u32;
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            small.extend(sum.map(|v| (v / n) as u8));
        }
    }
    small
}

/// A filled circle, its edge softened over a pixel: drawn pixel by pixel
/// over its box, a hundred times cheaper than a path on the unit (where
/// the knob and its glow are drawn every frame the ring turns).
pub fn circle(canvas: &mut Canvas, cx: f32, cy: f32, r: f32, c: Color) {
    let u = c.to_color_u8();
    let [cr, cg, cb] = canvas.rgb(ui_colour([u.red(), u.green(), u.blue()]));
    let a = u.alpha() as f32 / 255.0;
    if a <= 0.0 || r <= 0.0 {
        return;
    }
    let (s, side) = (canvas.scale(), canvas.side as i32);
    let (cx, cy, r) = (cx * s, cy * s, r * s);
    let (x0, x1) = (((cx - r - 1.0).floor() as i32).max(0), ((cx + r + 1.0).ceil() as i32).min(side));
    let (y0, y1) = (((cy - r - 1.0).floor() as i32).max(0), ((cy + r + 1.0).ceil() as i32).min(side));
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - cy;
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - cx;
            let cover = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * a;
            if cover <= 0.0 {
                continue;
            }
            let at = canvas.at(x as u32, y as u32);
            let data = canvas.pixmap.data_mut();
            for (k, v) in [cr, cg, cb].into_iter().enumerate() {
                let old = data[at + k] as f32;
                data[at + k] = (old + (v as f32 - old) * cover).round() as u8;
            }
        }
    }
}

/// A filled triangle, outlined `edge` wide in `outline`.
pub fn triangle(canvas: &mut Canvas, points: [(f32, f32); 3], c: Color, outline: Color, edge: f32) {
    let mut path = PathBuilder::new();
    path.move_to(points[0].0, points[0].1);
    path.line_to(points[1].0, points[1].1);
    path.line_to(points[2].0, points[2].1);
    path.close();
    let Some(path) = path.finish() else { return };
    let (fill, stroke_colour, transform) = (canvas.colour(c), canvas.colour(outline), canvas.transform());
    let stroke = tiny_skia::Stroke { width: edge, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
    canvas.pixmap.stroke_path(&path, &paint(stroke_colour), &stroke, transform, None);
    canvas.pixmap.fill_path(&path, &paint(fill), FillRule::Winding, transform, None);
}

/// A straight line from (x1, y1) to (x2, y2), `width` wide, its ends round.
#[allow(clippy::too_many_arguments)]
pub fn line(canvas: &mut Canvas, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
    let mut path = PathBuilder::new();
    path.move_to(x1, y1);
    path.line_to(x2, y2);
    let Some(path) = path.finish() else { return };
    let stroke = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    let (c, transform) = (canvas.colour(c), canvas.transform());
    canvas.pixmap.stroke_path(&path, &paint(c), &stroke, transform, None);
}

/// How the night's glance draws each channel (red, green, blue) against
/// its level: warmer, as blue goes most.
const WARM: [f32; 3] = [1.0, 0.774, 0.516];
/// The night's level where Home Assistant gives none.
pub const DIM_LEVEL: f32 = 0.62;

/// Each channel's share at `level` (0.1 to 1: how bright red stays).
fn warm_dim_scale(level: f32) -> [f32; 3] {
    WARM.map(|w| w * level.clamp(0.1, 1.0))
}

/// Colour `c` dimmed and warmed as warm_dim draws it.
pub fn warmed(c: [u8; 3], level: f32) -> [u8; 3] {
    let scale = warm_dim_scale(level);
    [0, 1, 2].map(|k| (c[k] as f32 * scale[k]).round() as u8)
}

/// The whole canvas dimmer and warmer: the glance at night.
pub fn warm_dim(canvas: &mut Canvas, level: f32) {
    let warm = warm_dim_scale(level);
    let scale = canvas.rgb([0, 1, 2]).map(|k| warm[k as usize]);
    for pixel in canvas.pixmap.data_mut().as_chunks_mut::<4>().0 {
        for k in 0..3 {
            pixel[k] = (pixel[k] as f32 * scale[k]) as u8;
        }
    }
}

/// A rectangle with its corners rounded to `r`.
pub fn rounded(canvas: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, c: Color) {
    let r = r.min(w / 2.0).min(h / 2.0);
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.line_to(x + w, y + h - r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + h - r);
    path.line_to(x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    if let Some(path) = path.finish() {
        canvas.fill_path(&path, c);
    }
}

/// A rounded bar, as the Nest's lists select with.
pub fn pill(canvas: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c: Color) {
    let r = h / 2.0;
    let mut path = PathBuilder::new();
    path.move_to(x + r, y);
    path.line_to(x + w - r, y);
    path.quad_to(x + w, y, x + w, y + r);
    path.quad_to(x + w, y + h, x + w - r, y + h);
    path.line_to(x + r, y + h);
    path.quad_to(x, y + h, x, y + r);
    path.quad_to(x, y, x + r, y);
    path.close();
    // Quadratics through the corners' control points round them a little
    // squarer than arcs; at a list row's size the Nest's look the same.
    if let Some(path) = path.finish() {
        canvas.fill_path(&path, c);
    }
}

/// The list's highlight where it glides: within the pill at (x, y, w, h),
/// `chosen` (the rows as the highlight shows them) over `out` (as they show
/// without it), the pill's rounded edge softened over a pixel.
pub fn pill_window(out: &mut Canvas, chosen: &Canvas, x: f32, y: f32, w: f32, h: f32) {
    let (s, side) = (out.scale(), out.side as i32);
    let (x, y, w, h) = (x * s, y * s, w * s, h * s);
    let r = h / 2.0;
    let (y0, y1) = ((y.floor() as i32).max(0), ((y + h).ceil() as i32).min(side));
    let (x0, x1) = ((x.floor() as i32).max(0), ((x + w).ceil() as i32).min(side));
    let from = chosen.pixmap.data();
    for py in y0..y1 {
        let fy = py as f32 + 0.5;
        let along_y = (fy - y + 0.5).clamp(0.0, 1.0) * (y + h - fy + 0.5).clamp(0.0, 1.0);
        for px in x0..x1 {
            let fx = px as f32 + 0.5;
            // Distance outside the pill: its ends are half circles.
            let cx = fx.clamp(x + r, x + w - r);
            let cover = (r + 0.5 - ((fx - cx).powi(2) + (fy - (y + r)).powi(2)).sqrt()).clamp(0.0, 1.0) * along_y;
            if cover <= 0.0 {
                continue;
            }
            let at = out.at(px as u32, py as u32);
            let data = out.pixmap.data_mut();
            for k in 0..3 {
                let (old, new) = (data[at + k] as f32, from[at + k] as f32);
                data[at + k] = (old + (new - old) * cover).round() as u8;
            }
        }
    }
}

/// Between `top` and `bottom` (as it stands), `new` moved down by
/// `offset` (up, if negative), and where that leaves a gap, `old` moved by
/// a row less: a list's rows sliding a row as it scrolls, into `out`.
/// `offset` runs from a row (`old` showing) to nothing (`new` in place).
pub fn slide_band(out: &mut Canvas, old: &Canvas, new: &Canvas, top: f32, bottom: f32, offset: f32) {
    let pitch =
        if offset >= 0.0 { offset - crate::ui::screens::ROW_PITCH } else { offset + crate::ui::screens::ROW_PITCH };
    let (s, side) = (out.scale(), out.side);
    let (top, bottom, offset, pitch) = (top * s, bottom * s, offset * s, pitch * s);
    let (top, bottom) = (top.max(0.0) as i32, (bottom as i32).min(side as i32));
    let (shift, back) = (offset.round() as i32, pitch.round() as i32);
    let (from_new, from_old) = (new.pixmap.data(), old.pixmap.data());
    for x in 0..side {
        for y in top..bottom {
            // Where this pixel comes from: the new rows if that's on the
            // band, else the old ones, which have moved on as far.
            let (source, sy) =
                if (top..bottom).contains(&(y - shift)) { (from_new, y - shift) } else { (from_old, y - back) };
            if !(top..bottom).contains(&sy) {
                continue;
            }
            let (at, from) = (out.at(x, y as u32), out.at(x, sy as u32));
            out.pixmap.data_mut()[at..at + 4].copy_from_slice(&source[from..from + 4]);
        }
    }
}

/// `layer` (drawn alone on black) over `canvas` between `top` and `bottom`,
/// moved `dx` to the right, at `opacity`: a device's option leaving the
/// middle of its ring or arriving there. What's black on the layer leaves
/// the canvas as it is. `columns` is where the layer has anything
/// (columns_drawn), in pixels: only those are gone over, on the unit's one
/// slow core. `top`, `bottom` and `dx` are in units.
pub fn slide_over(
    canvas: &mut Canvas,
    layer: &Canvas,
    columns: (u32, u32),
    top: u32,
    bottom: u32,
    dx: f32,
    opacity: f32,
) {
    let weight = (opacity.clamp(0.0, 1.0) * 255.0) as u16;
    if weight == 0 {
        return;
    }
    let (s, side) = (canvas.scale(), canvas.side.min(layer.side));
    let (top, bottom) = ((top as f32 * s).floor() as u32, ((bottom as f32 * s).ceil() as u32).min(side));
    let shift = (dx * s).round() as i32;
    let from = layer.pixmap.data();
    for sx in columns.0..columns.1.min(side) {
        let x = sx as i32 + shift;
        if x < 0 || x >= side as i32 {
            continue;
        }
        let x = x as u32;
        for y in top..bottom {
            let source = layer.at(sx, y);
            let pixel = &from[source..source + 3];
            let most = *pixel.iter().max().unwrap_or(&0) as u16;
            if most == 0 {
                continue;
            }
            // As much of the canvas goes as the layer's brightest channel covers.
            let cover = most * weight / 255;
            let at = canvas.at(x, y);
            let data = canvas.pixmap.data_mut();
            for k in 0..3 {
                data[at + k] = ((pixel[k] as u16 * weight + data[at + k] as u16 * (255 - cover)) / 255) as u8;
            }
        }
    }
}

/// The columns of `layer` (drawn on black) with anything on them between
/// `top` and `bottom`, in units: from the first to one past the last, in
/// pixels.
pub fn columns_drawn(layer: &Canvas, top: u32, bottom: u32) -> (u32, u32) {
    let (s, side) = (layer.scale(), layer.side);
    let (top, bottom) = ((top as f32 * s).floor() as u32, ((bottom as f32 * s).ceil() as u32).min(side));
    let data = layer.pixmap.data();
    let drawn = |x: &u32| {
        (top..bottom).any(|y| {
            let at = layer.at(*x, y);
            data[at..at + 3] != [0, 0, 0]
        })
    };
    match ((0..side).find(drawn), (0..side).rev().find(drawn)) {
        (Some(first), Some(last)) => (first, last + 1),
        _ => (0, 0),
    }
}

/// Text `size` units high as drawn: on a smaller panel (the gen 2's,
/// physically smaller too) small text larger, up to a quarter, so it stays
/// readable; large numbers as they are.
fn larger(size: f32) -> f32 {
    let side = if PANEL.load(std::sync::atomic::Ordering::Relaxed) { side() } else { preview_side() };
    if side >= SIZE {
        return size;
    }
    size * (1.0 + 0.25 * ((64.0 - size) / 36.0).clamp(0.0, 1.0))
}

/// `text`'s width at `size`, `spacing` added between letters.
pub fn measure(font: &FontArc, size: f32, text: &str, spacing: f32) -> f32 {
    let scaled = font.as_scaled(PxScale::from(larger(size)));
    let mut width = 0.0;
    let mut previous = None;
    for c in text.chars() {
        let id = scaled.glyph_id(c);
        if let Some(p) = previous {
            width += scaled.kern(p, id) + spacing;
        }
        width += scaled.h_advance(id);
        previous = Some(id);
    }
    width
}

/// A glyph's coverage, rasterised once per font, size and quarter pixel:
/// outlines are slow to fill on the unit, and the same few glyphs repeat.
struct Glyph {
    left: i32,
    top: i32,
    width: usize,
    coverage: Vec<u8>,
}

type GlyphKey = (usize, u16, u32, u8);

thread_local! {
    static GLYPHS: std::cell::RefCell<std::collections::HashMap<GlyphKey, std::rc::Rc<Glyph>>> =
        Default::default();
}

fn glyph(font: &FontArc, id: ab_glyph::GlyphId, size: f32, quarter: u8) -> std::rc::Rc<Glyph> {
    let key = (font.font_data().as_ptr() as usize, id.0, size.to_bits(), quarter);
    if let Some(found) = GLYPHS.with(|g| g.borrow().get(&key).cloned()) {
        return found;
    }
    let scaled = font.as_scaled(PxScale::from(size));
    let positioned = id.with_scale_and_position(PxScale::from(size), point(quarter as f32 / 4.0, 0.0));
    let made = match scaled.outline_glyph(positioned) {
        Some(outline) => {
            let bounds = outline.px_bounds();
            if [bounds.min.x, bounds.min.y, bounds.max.x, bounds.max.y]
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
            {
                return std::rc::Rc::new(Glyph { left: 0, top: 0, width: 0, coverage: Vec::new() });
            }
            let (width, height) = (bounds.width() as usize, bounds.height() as usize);
            // Uploaded fonts may contain disproportionate glyph bounds. Reject
            // those masks before allocation, independently of the cache budget.
            if width > 1024 || height > 1024 || width.saturating_mul(height) > 1024 * 1024 {
                return std::rc::Rc::new(Glyph { left: 0, top: 0, width: 0, coverage: Vec::new() });
            }
            let mut coverage = vec![0u8; width * height];
            outline.draw(|x, y, c| {
                if let Some(cell) = coverage.get_mut(y as usize * width + x as usize) {
                    *cell = (c.clamp(0.0, 1.0) * 255.0) as u8;
                }
            });
            Glyph { left: bounds.min.x as i32, top: bounds.min.y as i32, width, coverage }
        }
        None => Glyph { left: 0, top: 0, width: 0, coverage: Vec::new() },
    };
    let made = std::rc::Rc::new(made);
    GLYPHS.with(|g| {
        let mut cache = g.borrow_mut();
        if cache.values().map(|glyph| glyph.coverage.len()).sum::<usize>() + made.coverage.len() > 4 * 1024 * 1024 {
            cache.clear();
        }
        cache.insert(key, made.clone());
    });
    made
}

/// Blends coverage `mask` (`width` wide) in colour `c` with its top left at
/// (x, y), each pixel at its coverage times `opacity`.
fn blend_mask(canvas: &mut Canvas, x: i32, y: i32, width: usize, mask: &[u8], c: [u8; 3], opacity: f32) {
    if width == 0 {
        return;
    }
    let c = canvas.rgb(ui_colour(c)).map(|v| v as u16);
    let opacity = (opacity.clamp(0.0, 1.0) * 255.0) as u16;
    let side = canvas.side as i32;
    for (row, line) in mask.chunks(width).enumerate() {
        let py = y + row as i32;
        if py < 0 || py >= side {
            continue;
        }
        for (column, &cover) in line.iter().enumerate() {
            let px = x + column as i32;
            if cover == 0 || px < 0 || px >= side {
                continue;
            }
            let a = cover as u16 * opacity / 255;
            let at = canvas.at(px as u32, py as u32);
            let data = canvas.pixmap.data_mut();
            for k in 0..3 {
                data[at + k] = ((c[k] * a + data[at + k] as u16 * (255 - a)) / 255) as u8;
            }
        }
    }
}

/// Draws `text` from `x` with its baseline at `y`; returns where it ends.
#[allow(clippy::too_many_arguments)] // a drawing primitive: where, what, how
pub fn text_at(
    canvas: &mut Canvas,
    font: &FontArc,
    size: f32,
    x: f32,
    y: f32,
    text: &str,
    spacing: f32,
    c: [u8; 3],
    opacity: f32,
) -> f32 {
    text_with(canvas, font, size, x, y, text, spacing, c, opacity, &mut Vec::new())
}

/// text_at, noting each glyph's rectangle (x, y, width, height) in pixels.
#[allow(clippy::too_many_arguments)]
fn text_with(
    canvas: &mut Canvas,
    font: &FontArc,
    size: f32,
    x: f32,
    y: f32,
    text: &str,
    spacing: f32,
    c: [u8; 3],
    opacity: f32,
    glyphs: &mut Vec<(i32, i32, usize, usize)>,
) -> f32 {
    // Laid out in pixels, at the canvas's scale.
    let s = canvas.scale();
    let (size, spacing) = (larger(size) * s, spacing * s);
    let scaled = font.as_scaled(PxScale::from(size));
    let mut x = x * s;
    let mut previous = None;
    let baseline = (y * s).round() as i32;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        if let Some(p) = previous {
            x += scaled.kern(p, id) + spacing;
        }
        let whole = x.floor();
        let quarter = ((x - whole) * 4.0) as u8;
        let g = glyph(font, id, size, quarter);
        let (gx, gy) = (whole as i32 + g.left, baseline + g.top);
        blend_mask(canvas, gx, gy, g.width, &g.coverage, c, opacity);
        if g.width > 0 {
            glyphs.push((gx, gy, g.width, g.coverage.len() / g.width));
        }
        x += scaled.h_advance(id);
        previous = Some(id);
    }
    x / s
}

/// A line of words too long for its place, scrolling through it: `text`
/// (`words` wide) in the window `width` wide from `left`, `offset` pixels
/// along, and after `gap` the same again coming in behind it, so the line
/// goes round. Its ends fade into what's behind (`still`: the canvas as it
/// is without the words). Returns the upright columns it drew in.
pub struct Ticker<'a> {
    pub font: &'a FontArc,
    pub size: f32,
    pub text: &'a str,
    pub words: f32,
    pub left: f32,
    pub width: f32,
    pub baseline: f32,
    pub colour: [u8; 3],
    pub gap: f32,
}

pub fn ticker(canvas: &mut Canvas, still: &Canvas, line: &Ticker, offset: f32) -> (u32, u32) {
    const FADE: i32 = 22;
    let (x0, x1) = (line.left.floor() as i32, (line.left + line.width).ceil() as i32);
    let size = larger(line.size);
    let (top, height) = ((line.baseline - size * 1.05).floor() as i32, (size * 1.5).ceil() as usize);
    canvas.restore(still, 0, top, SIZE as usize, height);
    // At rest its first letter stands clear of the faded end.
    let origin = line.left + FADE as f32 - offset;
    for start in [origin, origin + line.words + line.gap] {
        if start < x1 as f32 && start + line.words > x0 as f32 {
            text_at(canvas, line.font, line.size, start, line.baseline, line.text, 0.0, line.colour, 1.0);
        }
    }
    // Only in its window: the rest as it was, and the ends fading out.
    canvas.restore(still, 0, top, x0.max(0) as usize, height);
    canvas.restore(still, x1, top, (SIZE as i32 - x1).max(0) as usize, height);
    // The fade, in pixels.
    let (x0, top, _, height) = canvas.pixels(x0, top, (x1 - x0).max(0) as usize, height);
    let (x1, fade, side) = (
        (x1 as f32 * canvas.scale()).ceil() as i32,
        (FADE as f32 * canvas.scale()).round().max(1.0) as i32,
        canvas.side as i32,
    );
    let (y0, y1) = (top.max(0) as u32, (top + height as i32).clamp(0, side) as u32);
    for step in 0..fade {
        let keep = (step as f32 + 0.5) / fade as f32;
        for x in [x0 + step, x1 - 1 - step] {
            if !(0..side).contains(&x) {
                continue;
            }
            for y in y0..y1 {
                let at = canvas.at(x as u32, y);
                let (from, to) = (still.pixmap.data(), canvas.pixmap.data_mut());
                for k in 0..3 {
                    let (old, new) = (from[at + k] as f32, to[at + k] as f32);
                    to[at + k] = (old + (new - old) * keep).round() as u8;
                }
            }
        }
    }
    (x0.clamp(0, side - 1) as u32, (x1 - 1).clamp(0, side - 1) as u32)
}

/// Draws `text` centred on `cx`.
#[allow(clippy::too_many_arguments)]
pub fn text(canvas: &mut Canvas, font: &FontArc, size: f32, cx: f32, y: f32, text: &str, spacing: f32, c: [u8; 3]) {
    let width = measure(font, size, text, spacing);
    text_at(canvas, font, size, cx - width / 2.0, y, text, spacing, c, 1.0);
}

/// `text` shortened with an ellipsis to fit `width`.
pub fn fit(font: &FontArc, size: f32, text: &str, spacing: f32, width: f32) -> String {
    if measure(font, size, text, spacing) <= width {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate: String = chars.iter().collect::<String>().trim_end().to_owned() + "…";
        if measure(font, size, &candidate, spacing) <= width {
            return candidate;
        }
    }
    String::new()
}

/// An icon's coverage at one size: its side and a byte per pixel.
type Mask = std::rc::Rc<(usize, Vec<u8>)>;

thread_local! {
    static ICONS: std::cell::RefCell<std::collections::HashMap<(u64, u32), Mask>> = Default::default();
}

/// Drop thread-local masks when external content changes. Cache limits also
/// bound authored font sizes and vector rasters during one pack's lifetime.
pub fn visual_revision(revision: u64) {
    thread_local! { static SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(u64::MAX) }; }
    SEEN.with(|seen| {
        if seen.replace(revision) != revision {
            ICONS.with(|cache| cache.borrow_mut().clear());
            GLYPHS.with(|cache| cache.borrow_mut().clear());
        }
    });
}

/// Draws an icon `size` across, centred on (cx, cy), from its coverage at
/// that size, made once.
pub fn icon(canvas: &mut Canvas, icon: Icon, cx: f32, cy: f32, size: f32, c: Color) {
    let s = canvas.scale();
    let (cx, cy, size) = (cx * s, cy * s, size * s);
    let mask = cached_icon_mask(&icon, size);
    let side = mask.0;
    let u = c.to_color_u8();
    blend_mask(
        canvas,
        (cx - side as f32 / 2.0).round() as i32,
        (cy - side as f32 / 2.0).round() as i32,
        side,
        &mask.1,
        [u.red(), u.green(), u.blue()],
        u.alpha() as f32 / 255.0,
    );
}

fn cached_icon_mask(icon: &Icon, size: f32) -> Mask {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    icon.path.hash(&mut hash);
    icon.box_size.to_bits().hash(&mut hash);
    let key = (hash.finish(), size.to_bits());
    ICONS.with(|cache| cache.borrow().get(&key).cloned()).unwrap_or_else(|| {
        let made = std::rc::Rc::new(icon_mask(icon, size));
        ICONS.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.values().map(|mask| mask.1.len()).sum::<usize>() + made.1.len() > 4 * 1024 * 1024 {
                cache.clear();
            }
            cache.insert(key, made.clone());
        });
        made
    })
}

/// Rotate a small cached icon mask without rerasterising its vector paths.
pub fn icon_rotated(canvas: &mut Canvas, icon: Icon, cx: f32, cy: f32, size: f32, angle: f32, c: Color) {
    let s = canvas.scale();
    let (cx, cy, size) = (cx * s, cy * s, size * s);
    let mask = cached_icon_mask(&icon, size);
    let side = mask.0;
    let mut rotated = vec![0; side * side];
    let centre = (side as f32 - 1.0) / 2.0;
    let (sin, cos) = angle.sin_cos();
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 - centre, y as f32 - centre);
            let (sx, sy) = (dx * cos + dy * sin + centre, dy * cos - dx * sin + centre);
            let (left, top) = (sx.floor() as i32, sy.floor() as i32);
            let (fx, fy) = (sx - left as f32, sy - top as f32);
            let mut cover = 0.0;
            for (px, wx) in [(left, 1.0 - fx), (left + 1, fx)] {
                for (py, wy) in [(top, 1.0 - fy), (top + 1, fy)] {
                    if px >= 0 && py >= 0 && px < side as i32 && py < side as i32 {
                        cover += f32::from(mask.1[py as usize * side + px as usize]) * wx * wy;
                    }
                }
            }
            rotated[y * side + x] = cover.round() as u8;
        }
    }
    let u = c.to_color_u8();
    blend_mask(
        canvas,
        (cx - side as f32 / 2.0).round() as i32,
        (cy - side as f32 / 2.0).round() as i32,
        side,
        &rotated,
        [u.red(), u.green(), u.blue()],
        u.alpha() as f32 / 255.0,
    );
}

fn icon_mask(icon: &Icon, size: f32) -> (usize, Vec<u8>) {
    let side = size.ceil() as u32;
    let Some(mut pixmap) = Pixmap::new(side.max(1), side.max(1)) else { return (0, Vec::new()) };
    let Ok(svg) = kurbo::BezPath::from_svg(&icon.path) else { return (0, Vec::new()) };
    let mut path = PathBuilder::new();
    for element in svg.elements() {
        match *element {
            kurbo::PathEl::MoveTo(p) => path.move_to(p.x as f32, p.y as f32),
            kurbo::PathEl::LineTo(p) => path.line_to(p.x as f32, p.y as f32),
            kurbo::PathEl::QuadTo(a, p) => path.quad_to(a.x as f32, a.y as f32, p.x as f32, p.y as f32),
            kurbo::PathEl::CurveTo(a, b, p) => {
                path.cubic_to(a.x as f32, a.y as f32, b.x as f32, b.y as f32, p.x as f32, p.y as f32)
            }
            kurbo::PathEl::ClosePath => path.close(),
        }
    }
    let Some(path) = path.finish() else { return (0, Vec::new()) };
    let scale = size / icon.box_size;
    // Material Symbols' viewBox starts at y -960.
    let top = if icon.box_size == 960.0 { 960.0 * scale } else { 0.0 };
    let transform = Transform::from_row(scale, 0.0, 0.0, scale, 0.0, top);
    pixmap.fill_path(&path, &paint(colour(WHITE)), FillRule::Winding, transform, None);
    (side as usize, pixmap.data().as_chunks::<4>().0.iter().map(|p| p[3]).collect())
}

/// A frame for the panel (device::Frame) as a canvas, taking its pixels.
fn panel_canvas(frame: &mut Vec<u8>) -> Option<Canvas> {
    let side = side();
    let pixmap = Pixmap::from_vec(std::mem::take(frame), tiny_skia::IntSize::from_wh(side, side)?)?;
    Some(Canvas { pixmap, panel: true, side })
}

/// A hint on a frame for the panel (device::Frame): a pill low on the
/// display, its text centred.
pub fn hint(frame: &mut Vec<u8>, fonts: &Fonts, text: &str) {
    let Some(mut canvas) = panel_canvas(frame) else { return };
    let width = measure(fonts.medium(), 19.0, text, 0.2) + 32.0;
    // Between the cards (their bottoms at 389) and the dots.
    let (background, foreground) = if custom() { (SURFACE_CARD, INK) } else { ([36, 38, 42], [230, 233, 238]) };
    pill(&mut canvas, CENTRE - width / 2.0, 399.0, width, 30.0, colour(background));
    self::text(&mut canvas, fonts.medium(), 19.0, CENTRE, 420.0, text, 0.2, foreground);
    *frame = canvas.pixmap.take();
}

/// Where the cards are: a dot each at height `y`, `active` white, all at
/// `fade` of their brightness.
pub fn dots(canvas: &mut Canvas, count: usize, active: usize, y: f32, fade: f32) {
    if count < 2 {
        return;
    }
    let gap = 15.0;
    if custom() {
        // Thaw's: a lozenge where you are among dots.
        let width = gap * (count - 1) as f32 + 14.0;
        let mut x = CENTRE - width / 2.0;
        for i in 0..count {
            let (w, a) = if i == active { (22.0, 1.0) } else { (8.0, 0.32) };
            pill(canvas, x, y - 4.0, w, 8.0, alpha(ACCENT_LIGHT, a * fade.clamp(0.0, 1.0)));
            x += w + 7.0;
        }
        return;
    }
    let start = CENTRE - gap * (count - 1) as f32 / 2.0;
    for i in 0..count {
        let a = if i == active { 1.0 } else { 0.35 };
        circle(canvas, start + gap * i as f32, y, 4.0, alpha(WHITE, a * fade.clamp(0.0, 1.0)));
    }
}

/// The chooser's dots over a full-size card, on a frame for the panel
/// (device::Frame), where the cards don't zoom out (the gen 2): low on the
/// display, on a dark band so they show over any card.
pub fn chooser_dots(frame: &mut Vec<u8>, count: usize, active: usize) {
    if count < 2 {
        return;
    }
    let Some(mut canvas) = panel_canvas(frame) else { return };
    let width = 15.0 * (count - 1) as f32 + 36.0;
    let background = if custom() { alpha(SURFACE, 0.94) } else { Color::from_rgba8(0, 0, 0, 150) };
    pill(&mut canvas, CENTRE - width / 2.0, CHOOSER_DOTS_AT - 11.0, width, 22.0, background);
    dots(&mut canvas, count, active, CHOOSER_DOTS_AT, 1.0);
    *frame = canvas.pixmap.take();
}
/// Where chooser_dots go: as low as the round display is wide enough.
const CHOOSER_DOTS_AT: f32 = 438.0;

/// The chosen card's name above the zoomed-out cards (their tops at 91),
/// where the display is wide enough for a long one, and the dots below.
const TITLE_BASELINE: f32 = 68.0;
const DOTS_AT: f32 = 446.0;

/// How wide the round display is at height `y`, less a margin.
fn chord(y: f32) -> f32 {
    let from_centre = CENTRE - y;
    2.0 * (CENTRE * CENTRE - from_centre * from_centre).max(0.0).sqrt() - 12.0
}

/// The largest size a card's name fits at above the cards, where the
/// round display is narrow, and the width it has there; a name too long
/// even at the smallest is cut short to that width.
fn title_size(fonts: &Fonts, name: &str) -> (f32, f32) {
    let room = |size: f32| chord(TITLE_BASELINE - size * 0.72);
    for size in [32.0, 28.0, 25.0, 22.0, 19.0] {
        if measure(fonts.medium(), size, name, 0.0) <= room(size) {
            return (size, room(size));
        }
    }
    (19.0, room(19.0))
}

/// Around the cards zoomed out, on a frame for the panel (device::Frame):
/// the chosen one's name above at `title` of full opacity, and the dots
/// under them at `fade`.
pub fn around_cards(
    frame: &mut Vec<u8>,
    fonts: &Fonts,
    name: &str,
    title: f32,
    count: usize,
    active: usize,
    fade: f32,
) {
    let Some(mut canvas) = panel_canvas(frame) else { return };
    if title > 0.01 {
        let (size, room) = title_size(fonts, name);
        let name = fit(fonts.medium(), size, name, 0.0, room);
        let width = measure(fonts.medium(), size, &name, 0.0);
        text_at(
            &mut canvas,
            fonts.medium(),
            size,
            CENTRE - width / 2.0,
            TITLE_BASELINE,
            &name,
            0.0,
            WHITE,
            title.min(1.0),
        );
    }
    dots(&mut canvas, count, active, DOTS_AT, fade);
    *frame = canvas.pixmap.take();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A canvas whose every row (as it stands) holds its own y in red.
    fn rows_numbered() -> Canvas {
        let mut c = canvas_for(BLACK, false);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let at = c.at(x, y);
                c.pixmap.data_mut()[at] = y as u8;
            }
        }
        c
    }

    #[test]
    fn a_layer_slides_over_at_its_opacity_and_its_black_leaves_what_s_under() {
        let mut layer = canvas_for(BLACK, false);
        let at = layer.at(100, 200);
        layer.pixmap.data_mut()[at..at + 3].copy_from_slice(&[255, 255, 255]);
        let mut out = canvas_for([40, 40, 40], false);
        assert_eq!(columns_drawn(&layer, 150, 250), (100, 101));
        slide_over(&mut out, &layer, (100, 101), 150, 250, 10.0, 1.0);
        let moved = out.at(110, 200);
        assert_eq!(out.pixmap.data()[moved..moved + 3], [255, 255, 255], "moved 10 right, whole");
        let under = out.at(100, 200);
        assert_eq!(out.pixmap.data()[under..under + 3], [40, 40, 40], "black on the layer: left alone");
        let mut out = canvas_for([40, 40, 40], false);
        slide_over(&mut out, &layer, (100, 101), 150, 250, 0.0, 0.5);
        let half = out.pixmap.data()[under];
        assert!((145..=150).contains(&half), "half there, over half of what was under: {half}");
        let mut out = canvas_for([40, 40, 40], false);
        slide_over(&mut out, &layer, (100, 101), 210, 250, 0.0, 1.0);
        assert_eq!(out.pixmap.data()[under..under + 3], [40, 40, 40], "outside its band: nothing");
    }

    #[test]
    fn a_list_s_rows_slide_a_row_and_land_in_place() {
        let (old, new) = (rows_numbered(), canvas_for(WHITE, false));
        let pitch = crate::ui::screens::ROW_PITCH;
        let red = |c: &Canvas, y: u32| c.pixmap.data()[c.at(100, y)];
        let mut out = canvas_for(BLACK, false);
        slide_band(&mut out, &old, &new, 120.0, 412.0, pitch);
        assert_eq!((red(&out, 130), red(&out, 177)), (130, 177), "at the start the old rows, in place");
        slide_band(&mut out, &old, &new, 120.0, 412.0, 0.0);
        assert_eq!(red(&out, 200), 255, "at the end the new ones");
        slide_band(&mut out, &old, &new, 120.0, 412.0, pitch / 2.0);
        assert_eq!(red(&out, 130), 159, "half way on: the old rows half a row up");
        assert_eq!(red(&out, 300), 255, "and the new ones coming up under them");
        assert_eq!(red(&out, 50), 0, "the title untouched");
    }

    /// Draws the same things on both canvases: the panel's must be the
    /// upright one turned, in BGR.
    #[test]
    fn the_panel_canvas_is_the_upright_one_turned() {
        let draw = |canvas: &mut Canvas| {
            ring(canvas, |i| if i < 60 { colour([255, 169, 87]) } else { colour(DIM) }, &[60]);
            pill(canvas, 62.0, 128.0, 356.0, 54.0, colour(SELECT));
            dots(canvas, 5, 1, 440.0, 1.0);
        };
        let (mut upright, mut panel) = (canvas_for([10, 20, 30], false), canvas_for([10, 20, 30], true));
        draw(&mut upright);
        draw(&mut panel);
        let (u, p) = (upright.pixmap.data(), panel.pixmap.data());
        let mut worst = 0;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let (a, b) = (upright.at(x, y), panel.at(x, y));
                for (k, l) in [(0, 2), (1, 1), (2, 0)] {
                    worst = worst.max((u[a + k] as i32 - p[b + l] as i32).abs());
                }
            }
        }
        // tiny-skia samples edges finer along one axis than the other.
        assert!(worst <= 16, "differs by up to {worst} (antialiasing of turned paths)");
        assert_eq!(&p[panel.at(0, 0)..panel.at(0, 0) + 3], &[30, 20, 10]);
    }

    /// A scrolling line stays in its window, and comes round to where it began.
    #[test]
    fn a_ticker_draws_only_in_its_window_and_comes_round() {
        let font = FontArc::try_from_slice(include_bytes!("fonts/DMSans-Medium.ttf")).unwrap();
        let text = "2 lights on · playing The Hitchhiker's Guide to the Galaxy";
        let words = measure(&font, 23.0, text, 0.0);
        for panel in [false, true] {
            let still = canvas_for([10, 20, 30], panel);
            let line = Ticker {
                font: &font,
                size: 23.0,
                text,
                words,
                left: 95.0,
                width: 290.0,
                baseline: 412.0,
                colour: [255, 211, 154],
                gap: 72.0,
            };
            let draw = |offset: f32| {
                let mut canvas = still.clone();
                let columns = ticker(&mut canvas, &still, &line, offset);
                (canvas, columns)
            };
            let (start, columns) = draw(0.0);
            assert_eq!(columns, (95, 384));
            let differs = |canvas: &Canvas, x: u32, y: u32| {
                let at = canvas.at(x, y);
                canvas.pixmap.data()[at..at + 3] != still.pixmap.data()[at..at + 3]
            };
            let drawn = |canvas: &Canvas, columns: std::ops::Range<u32>| {
                columns.flat_map(|x| (380..430).map(move |y| (x, y))).filter(|&(x, y)| differs(canvas, x, y)).count()
            };
            assert!(drawn(&start, 95..385) > 500, "the words show in the window (panel {panel})");
            assert_eq!(drawn(&start, 0..95) + drawn(&start, 385..SIZE), 0, "and nowhere else");
            let (later, _) = draw(140.0);
            assert!(later.pixmap.data() != start.pixmap.data(), "it moves");
            let (round, _) = draw(words + 72.0);
            assert!(round.pixmap.data() == start.pixmap.data(), "and comes round to its start");
        }
    }

    /// A Live ring drawn through a sweep ends as a ring drawn whole.
    #[test]
    fn a_live_ring_ends_as_a_whole_one() {
        let lit = |top: usize| move |i: usize| if i <= top { colour([255, 169, 87]) } else { colour(DIM) };
        for panel in [false, true] {
            let still = canvas_for(BLACK, panel);
            let (mut canvas, mut live) = (still.clone(), Live::new(&still));
            for top in [40, 41, 45, 90, 60, 61] {
                live.columns = None;
                ring_live(&mut canvas, &mut live, lit(top), &[top]);
                settle(&mut live);
            }
            let mut whole = still.clone();
            ring(&mut whole, lit(61), &[61]);
            assert!(canvas.pixmap.data() == whole.pixmap.data(), "panel {panel}");
            live.columns = None;
            ring_live(&mut canvas, &mut live, lit(61), &[61]);
            assert_eq!(live.columns, None, "nothing changed, nothing drawn");
        }
    }
}
