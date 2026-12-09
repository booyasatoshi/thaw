//! The on-device format overrides both Home Assistant cards and native
//! Farsight themes. Rendering never checks the preference file per frame.

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const PREFERENCE: &str = "/media/data/thaw-clock-format";
const CHECK_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Cached {
    checked: Option<Instant>,
    hours: Option<u8>,
}

impl Cached {
    fn twelve_at(&mut self, path: &Path, now: Instant, fallback: bool) -> bool {
        match self.hours_at(path, now) {
            Some(12) => true,
            Some(24) => false,
            _ => fallback,
        }
    }

    fn hours_at(&mut self, path: &Path, now: Instant) -> Option<u8> {
        self.refresh_at(now, || std::fs::read_to_string(path).ok())
    }

    fn refresh_at(&mut self, now: Instant, read: impl FnOnce() -> Option<String>) -> Option<u8> {
        if self.checked.is_none_or(|then| now.saturating_duration_since(then) >= CHECK_EVERY) {
            self.checked = Some(now);
            self.hours = read().and_then(|text| match text.trim() {
                "12" => Some(12),
                "24" => Some(24),
                _ => None,
            });
        }
        self.hours
    }
}

pub(crate) fn twelve(fallback: bool) -> bool {
    static CACHE: OnceLock<Mutex<Cached>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(|| Mutex::new(Cached::default())).lock().unwrap_or_else(|e| e.into_inner());
    cache.twelve_at(Path::new(PREFERENCE), Instant::now(), fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_file_overrides_native_hours_and_changes_after_the_cache_expires() {
        let dir = std::env::temp_dir().join(format!("thaw-theme-clock-format-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("format");
        let now = Instant::now();
        let mut cache = Cached::default();
        assert_eq!(cache.hours_at(&path, now), None, "absent: follow the native setting");
        assert!(cache.twelve_at(&path, now, true));
        assert!(!cache.twelve_at(&path, now, false));
        std::fs::write(&path, "24\n").unwrap();
        assert_eq!(cache.hours_at(&path, now + CHECK_EVERY), Some(24));
        assert!(!cache.twelve_at(&path, now + CHECK_EVERY, true), "local 24-hour overrides native 12-hour");
        std::fs::write(&path, "12\n").unwrap();
        assert_eq!(cache.hours_at(&path, now + CHECK_EVERY + Duration::from_millis(999)), Some(24));
        assert_eq!(cache.hours_at(&path, now + CHECK_EVERY * 2), Some(12));
        assert!(cache.twelve_at(&path, now + CHECK_EVERY * 2, false), "local 12-hour overrides native 24-hour");
        std::fs::write(&path, "unknown\n").unwrap();
        assert_eq!(cache.hours_at(&path, now + CHECK_EVERY * 3), None, "invalid: follow native");
        assert!(!cache.twelve_at(&path, now + CHECK_EVERY * 3, false));
        assert!(cache.twelve_at(&path, now + CHECK_EVERY * 3, true));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(cache.hours_at(&path, now + CHECK_EVERY * 4), None);
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn many_frames_read_the_preference_at_most_once_a_second() {
        let now = Instant::now();
        let mut cache = Cached::default();
        let mut reads = 0;
        for millis in 0..2000 {
            assert_eq!(
                cache.refresh_at(now + Duration::from_millis(millis), || {
                    reads += 1;
                    Some("24".into())
                }),
                Some(24)
            );
        }
        assert_eq!(reads, 2, "two thousand frames perform just two file reads");
    }
}
