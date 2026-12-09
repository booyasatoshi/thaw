//! The local clock preference is separate from Home Assistant's retained
//! cards. Until someone chooses a format, each clock follows its HA setting.

use std::cell::Cell;
use std::io;
use std::path::Path;

thread_local! {
    // Clock drawing and its preference live on the UI thread. Host render
    // tests can choose a format without affecting another test's clocks.
    static HOURS: Cell<Option<u8>> = const { Cell::new(None) };
}

pub(super) fn apply(hours: Option<u8>) {
    HOURS.set(hours.filter(|hours| matches!(hours, 12 | 24)));
}

pub(super) fn current() -> Option<u8> {
    HOURS.get()
}

pub(super) fn twelve(reported: u8) -> bool {
    current().unwrap_or(reported) == 12
}

pub(super) fn show_ampm(reported: bool) -> bool {
    match current() {
        Some(12) => true,
        Some(24) => false,
        _ => reported,
    }
}

pub(super) fn load(path: impl AsRef<Path>) -> Option<u8> {
    match std::fs::read_to_string(path).ok()?.trim() {
        "12" => Some(12),
        "24" => Some(24),
        _ => None,
    }
}

/// Keep the old choice if writing or replacing the new one fails. Applying
/// it to the renderer is the caller's, once this succeeds.
pub(super) fn save(path: impl AsRef<Path>, hours: u8) -> io::Result<()> {
    if !matches!(hours, 12 | 24) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "clock format must be 12 or 24"));
    }
    let path = path.as_ref();
    let pending = path.with_extension("pending");
    std::fs::write(&pending, format!("{hours}\n"))?;
    std::fs::rename(pending, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::model::Clock;

    #[test]
    fn a_local_choice_survives_a_restart_and_new_ha_clock_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clock-format");
        assert_eq!(load(&path), None);
        apply(load(&path));
        assert_eq!(Clock { hours: 12, ampm: true }.time(23 * 60 + 7, true), "11:07 PM");
        save(&path, 24).unwrap();
        apply(load(&path));
        for hours in [12, 24, 12] {
            let clock = Clock { hours, ampm: true };
            assert_eq!(clock.time(23 * 60 + 7, true), "23:07");
            assert!(!clock.twelve());
            assert!(!clock.show_ampm());
        }
        save(&path, 12).unwrap();
        apply(load(&path));
        assert_eq!(Clock { hours: 24, ampm: true }.time(0, true), "12:00 AM");
        assert_eq!(Clock { hours: 24, ampm: true }.time(12 * 60, true), "12:00 PM");
        assert_eq!(Clock { hours: 24, ampm: true }.time(-1, true), "11:59 PM");
        assert_eq!(Clock { hours: 24, ampm: true }.time(1440, true), "12:00 AM");
        let clock = Clock { hours: 24, ampm: false };
        assert!(clock.show_ampm(), "a local 12-hour choice includes the half-day marker");
        assert_eq!(clock.schedule_time("23:07"), "11:07 PM");
        assert_eq!(clock.schedule_time("unknown"), "unknown");
        assert_eq!(clock.schedule_time("24:10"), "24:10");
        apply(None);
    }

    #[test]
    fn an_invalid_choice_does_not_replace_the_kept_format() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clock-format");
        save(&path, 24).unwrap();
        assert!(save(&path, 13).is_err());
        assert_eq!(load(&path), Some(24));
        std::fs::write(&path, "unknown").unwrap();
        assert_eq!(load(&path), None);
    }
}
