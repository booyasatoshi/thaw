//! Screen presence and native alerts, observed without owning the sensor radio.

use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::ui::{self, Sensor};

/// Follow only new diagnostic lines; the event log's buffered detections may
/// describe activity from before the unit slept and must not wake the panel.
pub fn start(ui: Arc<ui::Ui>) {
    tokio::spawn(async move {
        let path = PathBuf::from("/media/log/nlclient");
        let mut position = None;
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let Ok(metadata) = std::fs::metadata(&path) else { continue };
            let (inode, at) = match position {
                Some((inode, at)) if inode == metadata.ino() && at <= metadata.len() => (inode, at),
                Some(_) => (metadata.ino(), 0),
                None => {
                    position = Some((metadata.ino(), metadata.len()));
                    continue;
                }
            };
            if at == metadata.len() {
                continue;
            }
            // Bound work and memory when a burst of logs arrived while asleep.
            let offset = at.max(metadata.len().saturating_sub(65536));
            let mut bytes = Vec::new();
            let read = std::fs::File::open(&path).and_then(|mut file| {
                file.seek(SeekFrom::Start(offset))?;
                file.take(65536).read_to_end(&mut bytes)
            });
            if read.is_err() {
                continue;
            }
            let Some(last) = bytes.iter().rposition(|byte| *byte == b'\n') else {
                position = Some((inode, offset));
                continue;
            };
            position = Some((inode, offset + last as u64 + 1));
            let text = String::from_utf8_lossy(&bytes[..=last]);
            for line in text.lines().skip(usize::from(offset != at)) {
                if line.contains("alert manager: showing alert:") {
                    ui::nest_alert();
                }
                if ui.has_presence() {
                    if let Some(sensor) = sensed(line) {
                        ui::sensed(sensor);
                    }
                }
            }
        }
    });
}

fn sensed(line: &str) -> Option<Sensor> {
    let (_, message) = line.split_once("backplate controller: ")?;
    if message.starts_with("publishing pir msg true") {
        return Some(Sensor::Motion);
    }
    if let Some(value) = message.strip_prefix("publishing near pir msg ") {
        let level = value.split_ascii_whitespace().next()?.parse::<u32>().ok()?;
        return (level > 0).then_some(Sensor::Near);
    }
    if message.starts_with("publishing tp - ") {
        let (_, level) = message.split_once("maxud:")?;
        level.split_ascii_whitespace().next()?.parse::<u32>().ok()?;
        return Some(Sensor::Near);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_live_motion_and_approach_messages_wake_the_panel() {
        assert_eq!(sensed("backplate controller: publishing pir msg true (0x0001)"), Some(Sensor::Motion));
        assert_eq!(sensed("backplate controller: publishing near pir msg 1"), Some(Sensor::Near));
        assert_eq!(sensed("backplate controller: publishing tp - maxl: 1 maxud: 435 minud: 0"), Some(Sensor::Near));
        for message in [
            "publishing near pir msg 0",
            "publishing near pir msg invalid",
            "publishing pir msg false",
            "tp crossings - 22",
            "pir 100; alv 0, alir 0",
        ] {
            assert_eq!(sensed(&format!("backplate controller: {message}")), None);
        }
        assert_eq!(sensed("2026-12-09T12:00:00 RealTimeOccupancy 2026-12-08T12:00:00"), None);
    }
}
