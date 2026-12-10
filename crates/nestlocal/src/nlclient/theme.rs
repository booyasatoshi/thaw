//! Legacy Lua-theme catalog types retained for compatibility checks.
//! Runtime selection is unsupported; controller visuals arrive as renderer API 1
//! packs through the native controller interface.

use std::path::Path;
#[cfg(test)]
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
use serde_json::{json, Value};

#[cfg(test)]
use crate::cloud::json::Fields;
#[cfg(test)]
use crate::{nlclient::settings_ui, thermostat::bridge};

/// Legacy Lua-theme directory inspected by retained management helpers.
pub(super) const INSTALLED: &str = "/media/scratch/.unfr0zen/themes";

/// nlclient's own dial, offered first.
const STOCK: &str = "stock";

/// The theme library's limits (nestlocal-theme's engine/theme.rs): the
/// longest a theme's folder name and its label, and the largest its
/// theme.lua, in bytes. What is past them is not offered.
const NAME_LIMIT: usize = 64;
const SOURCE_LIMIT: u64 = 256 << 10;

/// Whether `name` can name a theme: its folder's name.
pub(super) fn theme_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_LIMIT
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Whether the theme `name` can be shown: stock always, another once its
/// folder under `root` has a theme.lua the library would read.
fn installed(root: &Path, name: &str) -> bool {
    name == STOCK
        || (theme_id(name)
            && std::fs::metadata(root.join(name).join("theme.lua"))
                .is_ok_and(|f| f.is_file() && f.len() <= SOURCE_LIMIT))
}

/// The theme `name` as the THEMES settings entry shows it: the name its
/// theme.lua gives it (a `name = "..."` line), where that is one the
/// library takes and a line of the catalog can hold, else its folder's.
pub(super) fn label(root: &Path, name: &str) -> String {
    if name == STOCK {
        return "Stock".into();
    }
    std::fs::read_to_string(root.join(name).join("theme.lua"))
        .ok()
        .and_then(|lua| {
            lua.lines().find_map(|line| {
                let rest = line.trim_start().strip_prefix("name = \"")?;
                Some(rest[..rest.find('"')?].trim().to_string())
            })
        })
        .filter(|l| !l.is_empty() && l.len() <= NAME_LIMIT && !l.chars().any(char::is_control))
        .unwrap_or_else(|| name.to_string())
}

/// The themes the THEMES settings entry offers: stock, then every theme under
/// `root` in the order its folder lists them.
pub(super) fn themes(root: &Path) -> Vec<String> {
    let mut out = vec![STOCK.to_string()];
    if let Ok(entries) = std::fs::read_dir(root) {
        out.extend(
            entries
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter(|name| name != STOCK && installed(root, name)),
        );
    }
    out
}

/// What the catalog is made of: the themes offered, and when each one's
/// theme.lua, which names it, last changed.
#[cfg(test)]
fn listed(root: &Path) -> Vec<(String, Option<std::time::SystemTime>)> {
    themes(root)
        .into_iter()
        .map(|name| {
            let changed = std::fs::metadata(root.join(&name).join("theme.lua")).and_then(|f| f.modified()).ok();
            (name, changed)
        })
        .collect()
}

/// The themes offered, each as its id and label.
#[cfg(test)]
fn entries(root: &Path, listed: &[(String, Option<std::time::SystemTime>)]) -> Vec<(String, String)> {
    listed.iter().map(|(id, _)| (id.clone(), label(root, id))).collect()
}

/// theme.catalog: an `id<TAB>label` line for each theme offered.
#[cfg(test)]
fn catalog(root: &Path, listed: &[(String, Option<std::time::SystemTime>)]) -> String {
    entries(root, listed).iter().map(|(id, label)| format!("{id}\t{label}\n")).collect()
}

/// Legacy catalog state for compatibility tests. Production leaves it empty
/// and exposes no attachment or selection worker.
#[derive(Default)]
pub struct Catalog {
    /// The themes offered, as id and label, and the id of the one shown.
    state: Mutex<(Vec<(String, String)>, String)>,
    #[cfg(test)]
    on_change: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
}

impl Catalog {
    /// The themes offered, as id and label, stock first.
    pub fn offered(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().0.clone()
    }

    pub fn active_id(&self) -> String {
        self.state.lock().unwrap().1.clone()
    }

    /// The label of the theme shown.
    pub fn shown(&self) -> String {
        let (offered, chosen) = &*self.state.lock().unwrap();
        offered.iter().find(|(id, _)| id == chosen).map_or_else(|| chosen.clone(), |(_, label)| label.clone())
    }

    /// Runs `f`, with any given before, whenever the themes offered or the
    /// one shown change.
    #[cfg(test)]
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.on_change.lock().unwrap().push(Box::new(f));
    }

    #[cfg(test)]
    fn set(&self, offered: Vec<(String, String)>, chosen: &str) {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let changed = state.0 != offered || state.1 != chosen;
            *state = (offered, chosen.to_string());
            changed
        };
        if changed {
            for f in self.on_change.lock().unwrap().iter() {
                f();
            }
        }
    }

    /// The id of the theme offered as `name`: its id, else its label.
    fn find(&self, name: &str) -> Option<String> {
        let offered = &self.state.lock().unwrap().0;
        offered
            .iter()
            .find(|(id, _)| id == name)
            .or_else(|| offered.iter().find(|(_, label)| label == name))
            .map(|(id, _)| id.clone())
    }

    /// Resolves a legacy id or label. Runtime selection is unsupported;
    /// compatibility tests retain the former request-file transport.
    pub fn pick(&self, name: &str) -> Result<(), String> {
        let id = self.find(name.trim()).ok_or_else(|| {
            let offered: Vec<_> = self.offered().into_iter().map(|(_, label)| label).collect();
            format!("no theme {name:?}; installed: {}", offered.join(", "))
        })?;
        self.pick_id(&id)
    }

    pub(super) fn pick_id(&self, _id: &str) -> Result<(), String> {
        #[cfg(test)]
        {
            settings_ui::publish("theme.request", _id.as_bytes()).map_err(|e| e.to_string())
        }
        #[cfg(not(test))]
        {
            Err("legacy Lua themes are not supported".into())
        }
    }
}

/// The marker image: the theme's size (the display's), in a colour the
/// preload knows it by.
#[cfg(test)]
fn marker() -> Result<Vec<u8>, String> {
    let size = crate::device::current().display;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, size as u32, size as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&[0x12, 0x34, 0x56, 0xff].repeat(size * size)).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

/// theme.native.json: the theme and what the library draws from.
#[cfg(test)]
fn state(theme: &str, picked: u64, dev: Value, shared: Value, weather: Fields) -> Vec<u8> {
    let shown = match (&dev, &shared) {
        (Value::Object(dev), Value::Object(shared)) => Value::Object(bridge::state(dev, shared)),
        _ => Value::Null,
    };
    json!({"theme": theme, "picked": picked, "dev": dev, "shared": shared, "state": shown, "weather": weather})
        .to_string()
        .into_bytes()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Fills `catalog` as the theme thread does.
    pub fn set(catalog: &Catalog, offered: Vec<(String, String)>, chosen: &str) {
        catalog.set(offered, chosen);
    }

    #[test]
    fn stock_comes_first_then_every_theme_folder_as_listed() {
        let root = std::env::temp_dir().join(format!("theme-picker-{}", std::process::id()));
        for id in ["first", "second", "common"] {
            std::fs::create_dir_all(root.join(id)).unwrap();
            if id != "common" {
                std::fs::write(root.join(id).join("theme.lua"), "").unwrap();
            }
        }
        let listed: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "common")
            .collect();
        let offered = themes(&root);
        assert_eq!(offered[0], "stock");
        assert_eq!(offered[1..], listed);
        assert_eq!(label(&root, "stock"), "Stock");
        assert_eq!(label(&root, "missing"), "missing");
        assert!(!installed(&root, "common"));
        assert!(!installed(&root, "../first"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(themes(&root), ["stock"]);
    }

    #[test]
    fn themes_the_library_would_refuse_are_not_offered() {
        let root = std::env::temp_dir().join(format!("nestlocal-themes-{}", std::process::id()));
        let theme = |name: &str, lua: &str| {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("theme.lua"), lua).unwrap();
        };
        theme("mine", "return {\n  name = \" My Theme \",\n}");
        theme("tabbed", "return { }\nname = \"a\tb\",");
        theme("long", &format!("name = \"{}\",", "n".repeat(NAME_LIMIT + 1)));
        theme("huge", &" ".repeat(SOURCE_LIMIT as usize + 1));
        theme(&"n".repeat(NAME_LIMIT + 1), "");
        theme("not a theme", "");
        std::fs::create_dir_all(root.join("folder/theme.lua")).unwrap();
        let mut offered = themes(&root);
        offered.sort();
        assert_eq!(offered, ["long", "mine", "stock", "tabbed"]);
        assert_eq!(label(&root, "mine"), "My Theme");
        assert_eq!(label(&root, "tabbed"), "tabbed", "a label is one field of a catalog line");
        assert_eq!(label(&root, "long"), "long");
        // The catalog follows the folder: a theme added, renamed in its
        // theme.lua, or removed.
        let before = listed(&root);
        assert_eq!(before, listed(&root));
        assert!(
            catalog(&root, &before).contains("mine\tMy Theme\n")
                && catalog(&root, &before).starts_with("stock\tStock\n")
        );
        theme("added", "name = \"Added\",");
        let added = listed(&root);
        assert!(added != before && catalog(&root, &added).contains("added\tAdded\n"));
        let old = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        std::fs::File::options().write(true).open(root.join("added/theme.lua")).unwrap().set_modified(old).unwrap();
        assert!(listed(&root) != added, "a theme.lua changed is read again");
        std::fs::remove_dir_all(root.join("added")).unwrap();
        assert_eq!(listed(&root).len(), before.len());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_catalog_says_when_it_changes_and_picks_by_id_then_label() {
        let catalog = Catalog::default();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = changes.clone();
        catalog.on_change(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let offered = vec![
            ("stock".to_string(), "Stock".to_string()),
            ("lcd".to_string(), "LCD".to_string()),
            ("analog".to_string(), "lcd".to_string()),
        ];
        catalog.set(offered.clone(), "lcd");
        catalog.set(offered.clone(), "lcd");
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 1, "only a change is told");
        assert_eq!(catalog.shown(), "LCD");
        catalog.set(offered[..2].to_vec(), "lcd");
        assert_eq!(changes.load(std::sync::atomic::Ordering::SeqCst), 2, "a theme removed is a change");
        catalog.set(offered, "lcd");
        assert_eq!(catalog.find("lcd").as_deref(), Some("lcd"), "an id before a label");
        assert_eq!(catalog.find("Stock").as_deref(), Some("stock"));
        assert_eq!(catalog.find("missing"), None);
        let error = catalog.pick("missing").unwrap_err();
        assert!(error.contains("installed: Stock, LCD, lcd"), "{error}");
    }

    #[test]
    fn marker_is_the_colour_the_preload_looks_for() {
        let png = marker().unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (480, 480));
        assert!(pixels.as_chunks::<4>().0.iter().all(|p| *p == [0x12, 0x34, 0x56, 0xff]));
    }

    #[test]
    fn state_carries_the_theme_buckets_mqtt_state_and_weather() {
        let weather = json!({"temp_c": 4.5, "icon": "snow"}).as_object().unwrap().clone();
        let first: Value =
            serde_json::from_slice(&state("mine", 2, json!({"temperature_scale": "F"}), Value::Null, weather)).unwrap();
        assert_eq!(first["theme"], "mine");
        assert_eq!(first["picked"], 2);
        assert_eq!(first["dev"]["temperature_scale"], "F");
        assert!(first["shared"].is_null() && first["state"].is_null(), "no state before the unit reports");
        assert_eq!(first["weather"]["icon"], "snow");
        let second: Value = serde_json::from_slice(&state(
            "other",
            0,
            json!({"temperature_scale": "C", "current_humidity": 41}),
            json!({"target_temperature_type": "heat", "target_temperature": 20.6, "hvac_heater_state": true}),
            Fields::new(),
        ))
        .unwrap();
        assert_eq!(second["state"]["mode"], "heat");
        assert_eq!(second["state"]["target"], 20.6);
        assert_eq!(second["state"]["action"], "heating");
        assert_eq!(second["state"]["current_humidity"], 41);
    }
}
