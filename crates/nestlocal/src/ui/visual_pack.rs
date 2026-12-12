//! Versioned, bounded controller appearance supplied by the local companion.
//!
//! Packs describe pixels and read-only scene bindings. Ring/button handling,
//! thermostat controls, timers and offline operation stay in the native runtime.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use ab_glyph::FontArc;
use base64::Engine;
use serde::Deserialize;

use super::icons::Icon;
use super::model::{Art, ClimateCard, Visual};
use super::paint::{self, Canvas, Fonts};
use super::screens::Screen;

pub const API: u32 = 1;
pub const MAX_BYTES: usize = 1024 * 1024;
pub const MAX_SCENES: usize = 64;
pub const MAX_NODES: usize = 512;
pub const MAX_GLYPHS: usize = 512;
pub const MAX_IMAGE_PIXELS: usize = 1024 * 1024;
pub const MAX_FONT_BYTES: usize = 512 * 1024;

static ACTIVE: RwLock<Option<Arc<Pack>>> = RwLock::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Parsed and validated content; decoded assets are immutable while active.
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    native_style: NativeStyle,
    palette: BTreeMap<String, [u8; 3]>,
    scenes: BTreeMap<String, Scene>,
    glyphs: BTreeMap<String, Glyph>,
    images: BTreeMap<String, Arc<Art>>,
    fonts: BTreeMap<String, FontArc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    api: u32,
    id: String,
    name: String,
    version: String,
    #[serde(default)]
    native_style: NativeStyle,
    #[serde(default)]
    palette: BTreeMap<String, String>,
    #[serde(default)]
    scenes: BTreeMap<String, Scene>,
    #[serde(default)]
    glyphs: BTreeMap<String, Glyph>,
    #[serde(default)]
    images: BTreeMap<String, String>,
    #[serde(default)]
    fonts: BTreeMap<String, String>,
}

/// Reusable native fallback geometry; scene primitives have no such restriction.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum NativeStyle {
    Stock,
    #[default]
    Paper,
    Dark,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Glyph {
    path: String,
    #[serde(default = "default_box")]
    box_size: f32,
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Op {
    Native,
    Rect,
    Circle,
    Line,
    Text,
    Path,
    Icon,
    Image,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    op: Op,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
    #[serde(default)]
    x2: f32,
    #[serde(default)]
    y2: f32,
    #[serde(default = "one")]
    width: f32,
    #[serde(default = "one")]
    height: f32,
    #[serde(default)]
    radius: f32,
    #[serde(default = "default_box")]
    size: f32,
    #[serde(default = "default_box")]
    box_size: f32,
    #[serde(default = "default_color")]
    color: String,
    #[serde(default = "one")]
    opacity: f32,
    #[serde(default)]
    text: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    source: String,
    #[serde(default = "default_font")]
    font: String,
    #[serde(default)]
    align: Align,
    #[serde(default = "default_width")]
    max_width: f32,
    #[serde(default)]
    spacing: f32,
    /// A binding name, or !binding; absent renders unconditionally.
    #[serde(default)]
    when: Option<String>,
}

fn one() -> f32 {
    1.0
}
fn default_box() -> f32 {
    24.0
}
fn default_width() -> f32 {
    400.0
}
fn default_color() -> String {
    "$text".into()
}
fn default_font() -> String {
    "regular".into()
}

/// Pack and resource names are data, not a firmware catalogue.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 96 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
}

fn hex_color(s: &str) -> Option<[u8; 3]> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&s[0..2], 16).ok()?,
        u8::from_str_radix(&s[2..4], 16).ok()?,
        u8::from_str_radix(&s[4..6], 16).ok()?,
    ])
}

fn validate_path(path: &str, box_size: f32) -> Result<(), String> {
    if path.is_empty() || path.len() > 16 * 1024 || !box_size.is_finite() || !(1.0..=4096.0).contains(&box_size) {
        return Err("invalid vector path size".into());
    }
    let parsed = kurbo::BezPath::from_svg(path).map_err(|_| "invalid vector path")?;
    if parsed.elements().len() > 2048 {
        return Err("too many vector segments".into());
    }
    let point_ok = |p: kurbo::Point| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 65536.0 && p.y.abs() <= 65536.0;
    for element in parsed.elements() {
        let good = match *element {
            kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) => point_ok(p),
            kurbo::PathEl::QuadTo(a, p) => point_ok(a) && point_ok(p),
            kurbo::PathEl::CurveTo(a, b, p) => point_ok(a) && point_ok(b) && point_ok(p),
            kurbo::PathEl::ClosePath => true,
        };
        if !good {
            return Err("vector coordinates out of bounds".into());
        }
    }
    Ok(())
}

impl Pack {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err("visual pack exceeds byte limit".into());
        }
        let doc: Document = serde_json::from_slice(bytes).map_err(|e| format!("visual pack: {e}"))?;
        if doc.api != API {
            return Err("unsupported visual renderer api".into());
        }
        if !valid_id(&doc.id)
            || doc.name.is_empty()
            || doc.name.len() > 128
            || doc.version.is_empty()
            || doc.version.len() > 64
        {
            return Err("invalid visual pack identity".into());
        }
        if doc.scenes.len() > MAX_SCENES
            || doc.scenes.values().map(|s| s.nodes.len()).sum::<usize>() > MAX_NODES
            || doc.glyphs.len() > MAX_GLYPHS
            || doc.palette.len() > 64
            || doc.images.len() > 32
            || doc.fonts.len() > 8
        {
            return Err("visual pack resource count exceeded".into());
        }
        let mut palette = BTreeMap::new();
        for (key, value) in doc.palette {
            if !valid_key(&key) {
                return Err("invalid palette key".into());
            }
            palette.insert(key, hex_color(&value).ok_or("invalid palette colour")?);
        }
        // Every scene is named by the stable runtime API. Unknown scenes are kept
        // for forwards compatibility; an absent current scene uses native drawing.
        for (key, scene) in &doc.scenes {
            if !valid_key(key) || scene.nodes.is_empty() || scene.nodes.len() > 128 {
                return Err("invalid scene".into());
            }
            if protected_scene(key)
                && (scene.nodes.len() != 1 || scene.nodes[0].op != Op::Native || scene.nodes[0].when.is_some())
            {
                return Err("control confirmations and PIN pads require the native layer".into());
            }
            let mut native = 0;
            for (index, n) in scene.nodes.iter().enumerate() {
                if [
                    n.x,
                    n.y,
                    n.x2,
                    n.y2,
                    n.width,
                    n.height,
                    n.radius,
                    n.size,
                    n.box_size,
                    n.opacity,
                    n.max_width,
                    n.spacing,
                ]
                .iter()
                .any(|v| !v.is_finite())
                    || [n.x, n.y, n.x2, n.y2].iter().any(|v| v.abs() > 960.0)
                    || !(0.0..=960.0).contains(&n.width)
                    || !(0.0..=960.0).contains(&n.height)
                    || !(0.0..=480.0).contains(&n.radius)
                    || !(1.0..=480.0).contains(&n.size)
                    || !(0.0..=1.0).contains(&n.opacity)
                    || !(1.0..=960.0).contains(&n.max_width)
                    || n.spacing.abs() > 32.0
                {
                    return Err("scene geometry out of bounds".into());
                }
                if n.text.len() > 1024
                    || n.name.len() > 256
                    || n.source.len() > 256
                    || n.font.len() > 96
                    || n.when.as_ref().is_some_and(|s| s.len() > 96)
                {
                    return Err("scene string exceeds limit".into());
                }
                if n.op == Op::Text && n.size > 160.0 {
                    return Err("text size exceeds limit".into());
                }
                if n.op != Op::Native && n.op != Op::Image {
                    if let Some(token) = n.color.strip_prefix('$') {
                        if !palette.contains_key(token) {
                            return Err(format!("missing palette token {token}"));
                        }
                    } else if hex_color(&n.color).is_none() {
                        return Err("invalid node colour".into());
                    }
                }
                match n.op {
                    Op::Native => {
                        native += 1;
                        if native > 1 || index != 0 {
                            return Err("native layer must be first and unique".into());
                        }
                    }
                    Op::Path => validate_path(&n.path, n.box_size)?,
                    Op::Text
                        if !matches!(n.font.as_str(), "regular" | "medium" | "digits" | "clock")
                            && !doc.fonts.contains_key(&n.font) =>
                    {
                        return Err("missing font".into())
                    }
                    Op::Image
                        if !n.source.starts_with('$')
                            && !n.source.contains('{')
                            && !doc.images.contains_key(&n.source) =>
                    {
                        return Err("missing image".into())
                    }
                    _ => {}
                }
            }
        }
        for (key, glyph) in &doc.glyphs {
            if !valid_key(key) {
                return Err("invalid glyph key".into());
            }
            validate_path(&glyph.path, glyph.box_size)?;
        }
        let mut images = BTreeMap::new();
        let mut pixels = 0;
        for (key, data) in doc.images {
            if !valid_key(&key) {
                return Err("invalid image key".into());
            }
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "invalid image base64")?;
            // Header bounds precede decoding, so a compact decompression bomb
            // cannot allocate a giant image inside Art::decode.
            if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
                return Err("pack image must be PNG".into());
            }
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            if width == 0 || height == 0 || width > 480 || height > 480 {
                return Err("pack image dimensions exceed limit".into());
            }
            pixels += width as usize * height as usize;
            if pixels > MAX_IMAGE_PIXELS {
                return Err("pack decoded images exceed limit".into());
            }
            images.insert(key, Arc::new(Art::decode_pack_png(&bytes)?));
        }
        let mut fonts = BTreeMap::new();
        let mut font_bytes = 0;
        for (key, data) in doc.fonts {
            if !valid_key(&key) {
                return Err("invalid font key".into());
            }
            let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "invalid font base64")?;
            font_bytes += bytes.len();
            if font_bytes > MAX_FONT_BYTES {
                return Err("pack fonts exceed limit".into());
            }
            fonts.insert(key, FontArc::try_from_vec(bytes).map_err(|_| "invalid font")?);
        }
        Ok(Self {
            id: doc.id,
            name: doc.name,
            version: doc.version,
            native_style: doc.native_style,
            palette,
            scenes: doc.scenes,
            glyphs: doc.glyphs,
            images,
            fonts,
        })
    }

    pub fn glyph(&self, name: &str) -> Option<Icon> {
        let glyph = self.glyphs.get(name)?;
        Some(Icon { path: Cow::Owned(glyph.path.clone()), box_size: glyph.box_size })
    }

    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({"renderer_api":API,"id":self.id,"name":self.name,"version":self.version,
            "scenes":self.scenes.len(),"nodes":self.scenes.values().map(|s|s.nodes.len()).sum::<usize>(),
            "glyphs":self.glyphs.len(),"images":self.images.len(),"fonts":self.fonts.len()})
    }

    pub fn custom(&self) -> bool {
        !matches!(self.native_style, NativeStyle::Stock)
    }
    pub fn dark(&self) -> bool {
        matches!(self.native_style, NativeStyle::Dark)
    }

    pub fn color(&self, token: &str) -> Option<[u8; 3]> {
        self.palette.get(token).copied()
    }

    pub fn image(&self, key: &str) -> Option<&Art> {
        self.images.get(key).map(AsRef::as_ref)
    }

    fn node_color(&self, node: &Node) -> [u8; 3] {
        node.color
            .strip_prefix('$')
            .and_then(|key| self.color(key))
            .or_else(|| hex_color(&node.color))
            .unwrap_or([255, 255, 255])
    }
}

thread_local! { static NATIVE_FALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(test)]
thread_local! { static TEST_PACK: std::cell::RefCell<Option<Arc<Pack>>> = const { std::cell::RefCell::new(None) }; }

#[cfg(test)]
pub(super) fn with_test_pack<T>(pack: Pack, draw: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<Pack>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_PACK.with(|state| state.replace(self.0.take()));
        }
    }
    let _restore = Restore(TEST_PACK.with(|state| state.replace(Some(Arc::new(pack)))));
    draw()
}

/// Draw neutral controls for safety overlays, previews and validation while an
/// installed pack remains active for the surrounding screen and other threads.
pub fn with_native_fallback<T>(draw: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            NATIVE_FALLBACK.with(|state| state.set(self.0));
        }
    }
    let previous = NATIVE_FALLBACK.with(|state| state.replace(true));
    let _restore = Restore(previous);
    draw()
}

pub fn active() -> Option<Arc<Pack>> {
    if NATIVE_FALLBACK.with(|state| state.get()) {
        return None;
    }
    #[cfg(test)]
    if let Some(pack) = TEST_PACK.with(|state| state.borrow().clone()) {
        return Some(pack);
    }
    ACTIVE.read().unwrap_or_else(|e| e.into_inner()).clone()
}
pub fn set_active(pack: Option<Arc<Pack>>) {
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = pack;
    REVISION.fetch_add(1, Ordering::Release);
}
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}

/// Whether the active pack supplies this screen. Native optimizations must not
/// paint fragments at fixed positions over a differently laid-out scene.
pub fn preserves_native(screen: &Screen<'_>) -> bool {
    if runtime_prompt(screen) {
        return true;
    }
    preserves_native_scene(scene_name(screen))
}

pub fn preserves_native_scene(name: &str) -> bool {
    active()
        .and_then(|pack| pack.scenes.get(name).map(|s| s.nodes.len() == 1 && s.nodes[0].op == Op::Native))
        .unwrap_or(true)
}

fn protected_scene(name: &str) -> bool {
    matches!(name, "alarm.pad" | "settings.pad" | "alarm.open" | "climate.mode")
}

fn runtime_prompt(screen: &Screen<'_>) -> bool {
    protected_scene(scene_name(screen)) || matches!(screen,Screen::NestCard{nest,..} if nest.asked.is_some())
}

pub fn scene_name(screen: &Screen<'_>) -> &'static str {
    match screen {
        Screen::LightsCard { .. } => "lights.card",
        Screen::MediaCard { .. } => "media.card",
        Screen::SettingsCard => "settings.card",
        Screen::ActionCard { .. } => "action.card",
        Screen::CameraCard { .. } => "camera.card",
        Screen::CameraView { .. } => "camera.view",
        Screen::Alert { .. } => "alert",
        Screen::OptionsCard { .. } => "options.card",
        Screen::OptionList { .. } => "options.list",
        Screen::Members { .. } => "lights.members",
        Screen::CoverCard { .. } => "cover.card",
        Screen::CoverSet { .. } => "cover.set",
        Screen::FanCard { .. } => "fan.card",
        Screen::FanSet { .. } => "fan.set",
        Screen::AlarmCard { .. } => "alarm.card",
        Screen::AlarmView { .. } => "alarm.view",
        Screen::AlarmPad { .. } => "alarm.pad",
        Screen::SettingsPad { .. } => "settings.pad",
        Screen::AlarmModes { .. } => "alarm.modes",
        Screen::AlarmOpen { .. } => "alarm.open",
        Screen::Glance { .. } => "glance",
        Screen::Focus { .. } => "focus",
        Screen::LightList { .. } => "lights.list",
        Screen::LightDim { .. } => "light.dim",
        Screen::LightWarmth { .. } => "light.warmth",
        Screen::LightHue { .. } => "light.hue",
        Screen::Volume { .. } => "media.volume",
        Screen::NestCard { .. } => "climate.card",
        Screen::NestSet { .. } => "climate.set",
        Screen::Settings { .. } => "settings.list",
        Screen::SettingSet { .. } => "settings.value",
        Screen::TimeFormatPick { .. } => "settings.time",
        Screen::BrightnessPick { .. } => "settings.brightness",
        Screen::BrightnessSet { .. } => "settings.brightness_value",
        Screen::ModePrompt { .. } => "climate.mode",
    }
}

#[derive(Default)]
struct Context<'a> {
    values: BTreeMap<String, String>,
    art: Option<&'a Art>,
    photo: Option<&'a Art>,
}

impl<'a> Context<'a> {
    fn put(&mut self, key: impl Into<String>, value: impl ToString) {
        self.values.insert(key.into(), value.to_string());
    }
    fn visual(&mut self, visual: &'a Visual) {
        self.art = visual.shown().map(AsRef::as_ref);
        self.photo = visual.photo.0.as_deref();
    }
    fn climate(&mut self, card: &'a ClimateCard) {
        self.put("id", &card.id);
        self.put("name", &card.name);
        self.put("icon", &card.icon);
        self.put("mode", &card.mode);
        self.put("state", &card.action);
        self.put("action", &card.action);
        self.put("unit", &card.unit);
        self.put("value", number(card.target));
        self.put("target", number(card.target));
        self.put("current", number(card.current));
        self.put("fan", card.fan_running == Some(true));
        self.put(
            "fan_state",
            match card.fan_running {
                Some(true) => "Running",
                Some(false) => "Stopped",
                None => "",
            },
        );
        self.visual(&card.visual);
    }
    fn template(&self, text: &str) -> String {
        let mut output = String::new();
        let mut rest = text;
        while let Some(start) = rest.find('{') {
            output.push_str(&rest[..start]);
            rest = &rest[start + 1..];
            let Some(end) = rest.find('}') else {
                output.push('{');
                output.push_str(rest);
                return output;
            };
            if let Some(value) = self.values.get(&rest[..end]) {
                output.extend(value.chars().take(512));
            }
            rest = &rest[end + 1..];
            if output.len() > 4096 {
                output.truncate(output.floor_char_boundary(4096));
                return output;
            }
        }
        output.push_str(rest);
        output
    }
    fn truth(&self, key: &str) -> bool {
        let (invert, key) = key.strip_prefix('!').map(|k| (true, k)).unwrap_or((false, key));
        let yes = match key {
            "art" => self.art.is_some(),
            "photo" => self.photo.is_some(),
            _ => self.values.get(key).is_some_and(|s| !s.is_empty() && s != "false" && s != "0" && s != "off"),
        };
        yes != invert
    }
}

fn number(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map(|v| super::screens::rounded_number(v, usize::from(v.fract().abs() >= 0.001)))
        .unwrap_or_default()
}

fn context<'a>(screen: &'a Screen<'_>) -> Context<'a> {
    let mut c = Context::default();
    c.put("scene", scene_name(screen));
    match screen {
        Screen::NestCard { nest, .. } | Screen::NestSet { nest, .. } | Screen::ModePrompt { nest, .. } => {
            // Borrowed and owned thermostat views both live for this draw.
            c.climate(&nest.card);
            if let Screen::NestSet { target, .. } = screen {
                c.put("value", number(Some(*target)));
                c.put("target", number(Some(*target)));
            }
        }
        Screen::LightsCard { card } | Screen::LightList { card, .. } | Screen::Members { card, .. } => {
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.visual(&card.visual);
            let on = card.lights.iter().filter(|l| l.on).count();
            c.put("on", on > 0);
            c.put("value", on);
            c.put("state", if on > 0 { "On" } else { "Off" });
            if let Screen::LightList { selected, .. } | Screen::Members { selected, .. } = screen {
                c.put("selected", selected);
            }
        }
        Screen::LightDim { light, .. } | Screen::LightWarmth { light, .. } | Screen::LightHue { light, .. } => {
            c.put("id", &light.id);
            c.put("name", &light.name);
            c.put("icon", &light.icon);
            c.put("on", light.on);
            c.put("state", if light.on { "On" } else { "Off" });
            c.visual(&light.visual);
            match screen {
                Screen::LightDim { on, value, .. } => {
                    let known = light.brightness.is_some() || *value > 0;
                    c.put("on", on);
                    c.put("value", if known { value.to_string() } else { "—".to_owned() });
                    c.put("unit", if known { "%" } else { "" });
                    c.put("state", if *on { "On" } else { "Off" });
                }
                Screen::LightWarmth { value, .. } => {
                    c.put("value", value);
                    c.put("unit", "K");
                }
                Screen::LightHue { value, .. } => {
                    c.put("value", value);
                    c.put("unit", "°");
                }
                _ => {}
            }
        }
        Screen::MediaCard { card, .. } | Screen::Volume { card, .. } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("state", &card.state);
            c.put("title", &card.title);
            c.put("artist", &card.artist);
            c.put("value", card.volume.map(|v| v.to_string()).unwrap_or_default());
            c.put("unit", "%");
            c.visual(&card.visual);
            c.art = card.art.as_deref().or(c.art);
            match screen {
                Screen::Volume { value, .. } => c.put("value", value),
                Screen::MediaCard { volume, progress, .. } => {
                    if let Some(v) = volume {
                        c.put("value", v);
                    }
                    if let Some(p) = progress {
                        c.put("progress", format!("{:.0}", p * 100.0));
                    }
                }
                _ => {}
            }
        }
        Screen::CoverCard { card } | Screen::CoverSet { card, .. } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("state", &card.state);
            c.put("value", card.position.map(|v| v.to_string()).unwrap_or_default());
            c.put("unit", "%");
            c.visual(&card.visual);
            if let Screen::CoverSet { value, .. } = screen {
                c.put("value", value);
            }
        }
        Screen::FanCard { card } | Screen::FanSet { card, .. } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("on", card.on);
            c.put("state", if card.on { "On" } else { "Off" });
            c.put("value", card.percentage.map(|v| v.to_string()).unwrap_or_default());
            c.put("unit", "%");
            c.visual(&card.visual);
            if let Screen::FanSet { on, value, .. } = screen {
                c.put("on", on);
                c.put("state", if *on { "On" } else { "Off" });
                c.put("value", value);
            }
        }
        Screen::ActionCard { card, done, opened } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("done", done);
            c.put("opened", opened);
            c.put("state", if *done { "Done" } else { "Press to run" });
            c.visual(&card.visual);
        }
        Screen::CameraCard { card } | Screen::CameraView { card } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.visual(&card.visual);
            c.art = card.art.as_deref().or(c.art);
        }
        Screen::Alert { alert } => {
            c.put("id", &alert.id);
            c.put("name", &alert.title);
            c.put("title", &alert.title);
            c.put("message", &alert.message);
            c.put("icon", &alert.icon);
            c.visual(&alert.visual);
        }
        Screen::OptionsCard { card } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("value", card.current.as_deref().unwrap_or_default());
            c.visual(&card.visual);
        }
        Screen::OptionList { card, selected } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("selected", selected);
            c.put(
                "value",
                selected.checked_sub(1).and_then(|i| card.options.get(i)).map(String::as_str).unwrap_or("Back"),
            );
            c.visual(&card.visual);
        }
        Screen::AlarmCard { card }
        | Screen::AlarmView { card, .. }
        | Screen::AlarmPad { card, .. }
        | Screen::AlarmModes { card, .. }
        | Screen::AlarmOpen { card, .. } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("icon", &card.icon);
            c.put("state", &card.state);
            c.visual(&card.visual);
        }
        Screen::Glance { at } => {
            c.put("time", at.glance.clock.time((at.now + at.glance.offset).div_euclid(60), true));
            c.put("name", "Glance");
            c.visual(&at.glance.visual);
            for (i, (text, icon)) in super::screens::visual_glance_lines(at).into_iter().enumerate() {
                c.put(format!("line{i}"), text);
                c.put(format!("line{i}_icon"), icon);
            }
            if let Some(n) = at.nest {
                c.put("current", number(n.card.current));
                c.put("target", number(n.card.target));
                c.put("unit", &n.card.unit);
                c.put("state", &n.card.action);
            }
            if let Some(w) = &at.glance.weather {
                c.put("weather", &w.condition);
                c.put("weather_temperature", number(w.temperature));
                c.put("weather_unit", &w.unit);
            }
            if let Some(big) = &at.glance.big {
                c.put("value", &big.value);
                c.put("label", &big.label);
                c.put("unit", &big.unit);
            }
            if let Some(b) = &at.glance.battery {
                c.put("value", b.level.map(|n| format!("{n:.0}")).unwrap_or_default());
                c.put("label", &b.label);
                c.put("unit", "%");
            }
        }
        Screen::Focus { card, at, opened, far } => {
            c.put("id", &card.id);
            c.put("name", &card.name);
            c.put("state", at.focus.phase.name());
            let sec = at.focus.left_at(at.now).max(0.0) as u64;
            c.put("value", format!("{}:{:02}", sec / 60, sec % 60));
            c.put("opened", opened);
            c.put("far", far);
            c.visual(&card.visual);
        }
        Screen::BrightnessSet { value } => {
            c.put("name", "Brightness");
            c.put("value", value);
            c.put("unit", "%");
        }
        Screen::BrightnessPick { automatic, percent } => {
            c.put("name", "Brightness");
            c.put("value", percent);
            c.put("automatic", automatic);
        }
        Screen::TimeFormatPick { hours } => {
            c.put("name", "Time format");
            c.put("value", hours);
        }
        Screen::SettingSet { value, .. } => {
            c.put("name", "Temperature");
            c.put("value", number(Some(*value)));
        }
        Screen::Settings { selected, .. } => {
            c.put("name", "Settings");
            c.put("selected", selected);
        }
        Screen::SettingsCard | Screen::SettingsPad { .. } => {
            c.put("name", "Settings");
            c.put("icon", "mdi:cog");
        }
    }
    if let Some(edge) = super::screens::parked(screen) {
        c.put("limit", edge.limit);
        c.put("past_limit", edge.past);
    }
    c
}

/// Render only a supplied scene; the caller provides native drawing without
/// recursively re-entering this renderer. Missing scenes retain native output.
pub fn render(fonts: &Fonts, screen: &Screen<'_>, native: impl FnOnce() -> Canvas) -> Option<Canvas> {
    if runtime_prompt(screen) {
        return Some(paint::without_native_background(native));
    }
    let pack = active()?;
    let scene = pack.scenes.get(scene_name(screen))?;
    paint::visual_revision(revision());
    let context = context(screen);
    let mut canvas = paint::canvas(pack.color("background").unwrap_or([0, 0, 0]));
    let mut native = Some(native);
    paint::literal_colors(true, || {
        for node in &scene.nodes {
            if node.when.as_ref().is_some_and(|key| !context.truth(key)) {
                continue;
            }
            let rgb = pack.node_color(node);
            let color = paint::alpha(rgb, node.opacity);
            match node.op {
                Op::Native => {
                    if let Some(draw) = native.take() {
                        canvas = paint::literal_colors(false, draw);
                    }
                }
                Op::Rect => paint::rounded(&mut canvas, node.x, node.y, node.width, node.height, node.radius, color),
                Op::Circle => paint::circle(&mut canvas, node.x, node.y, node.radius, color),
                Op::Line => paint::line(&mut canvas, node.x, node.y, node.x2, node.y2, node.width, color),
                Op::Text => {
                    let font = pack.fonts.get(&node.font).unwrap_or_else(|| match node.font.as_str() {
                        "medium" => fonts.medium(),
                        "digits" => fonts.digits(),
                        "clock" => fonts.clock(),
                        _ => fonts.regular(),
                    });
                    let text = context.template(&node.text);
                    let text = paint::fit(font, node.size, &text, node.spacing, node.max_width);
                    let width = paint::measure(font, node.size, &text, node.spacing);
                    let x = match node.align {
                        Align::Left => node.x,
                        Align::Center => node.x - width / 2.0,
                        Align::Right => node.x - width,
                    };
                    paint::text_at(&mut canvas, font, node.size, x, node.y, &text, node.spacing, rgb, node.opacity);
                }
                Op::Path => paint::icon(
                    &mut canvas,
                    Icon { path: Cow::Owned(node.path.clone()), box_size: node.box_size },
                    node.x,
                    node.y,
                    node.size,
                    color,
                ),
                Op::Icon => {
                    let name = context.template(&node.name);
                    if let Some(icon) = pack.glyph(&name).or_else(|| {
                        super::icons::lookup(&name, context.values.get("id").map(String::as_str).unwrap_or(""))
                    }) {
                        paint::icon(&mut canvas, icon, node.x, node.y, node.size, color);
                    }
                }
                Op::Image => {
                    let source = context.template(&node.source);
                    let image = match source.as_str() {
                        "$art" => context.art,
                        "$photo" => context.photo,
                        _ => pack.images.get(&source).map(AsRef::as_ref),
                    };
                    if let Some(art) = image {
                        paint::picture_resized(
                            &mut canvas,
                            &art.rgb,
                            art.alpha.as_deref(),
                            art.size,
                            node.size,
                            node.x,
                            node.y,
                            node.opacity,
                        );
                    }
                }
            }
        }
    });
    // Night dimming applies after all external drawing, preserving the user's
    // configured night behavior even when a pack replaces the glance layout.
    if let Screen::Glance { at } = screen {
        if at.glance.dim {
            paint::warm_dim(&mut canvas, at.glance.dim_level.unwrap_or(paint::DIM_LEVEL));
        }
    }
    Some(canvas)
}

#[cfg(test)]
mod number_tests {
    #[test]
    fn negative_zero_api1_bindings_follow_their_display_precision() {
        assert_eq!(super::number(Some(-0.0)), "0");
        assert_eq!(super::number(Some(-0.0001)), "0");
        assert_eq!(super::number(Some(-0.04)), "0.0");
        assert_eq!(super::number(Some(-0.06)), "-0.1");
        assert_eq!(super::number(Some(-1.0)), "-1");
        assert_eq!(super::number(None), "");
    }
}
