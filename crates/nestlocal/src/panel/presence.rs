//! Screen presence and native alerts, observed without owning the sensor radio.

use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::ui::{self, Sensor};

/// Event windows are distinct from the long-lived Occupancy estimate.
const MOTION_HOLD_MS: i64 = 30_000;
const NEAR_HOLD_MS: i64 = 10_000;

type Watcher = Box<dyn Fn() + Send + Sync>;

/// Qualified detections since this process started; light stays unknown until
/// native hardware supplies an ambient sample. Revisions count real
/// positive events so MQTT off-delay timers can be refreshed independently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub motion: bool,
    pub near: bool,
    pub visible: Option<u32>,
    pub infrared: Option<u32>,
    pub motion_revision: u64,
    pub near_revision: u64,
    pub revision: u64,
}

#[derive(Default)]
struct State {
    motion_at: Option<i64>,
    near_at: Option<i64>,
    light_at: Option<i64>,
    snapshot: Snapshot,
}

impl State {
    fn snapshot(&mut self, now: i64) -> Snapshot {
        let held = |at: Option<i64>, hold| at.is_some_and(|at| at <= now && now - at < hold);
        let motion = held(self.motion_at, MOTION_HOLD_MS);
        let near = held(self.near_at, NEAR_HOLD_MS);
        if self.snapshot.motion != motion || self.snapshot.near != near {
            self.snapshot.motion = motion;
            self.snapshot.near = near;
            self.snapshot.revision = self.snapshot.revision.wrapping_add(1);
        }
        self.snapshot
    }
}

#[derive(Default)]
pub struct Telemetry {
    state: Mutex<State>,
    shown: Mutex<Snapshot>,
    watchers: Mutex<Vec<Watcher>>,
}

impl Telemetry {
    /// Wall time advances while the thermostat suspends, unlike its task timer.
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().snapshot(chrono::Utc::now().timestamp_millis())
    }

    pub fn on_change(&self, watcher: impl Fn() + Send + Sync + 'static) {
        self.watchers.lock().unwrap().push(Box::new(watcher));
    }

    fn reading(&self, reading: Reading, at: i64) {
        let mut state = self.state.lock().unwrap();
        match reading {
            Reading::Presence(Sensor::Motion, true) if state.motion_at.is_none_or(|last| at > last) => {
                state.motion_at = Some(at);
                state.snapshot.motion_revision = state.snapshot.motion_revision.wrapping_add(1);
                state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
            }
            Reading::Presence(Sensor::Near, true) if state.near_at.is_none_or(|last| at > last) => {
                state.near_at = Some(at);
                state.snapshot.near_revision = state.snapshot.near_revision.wrapping_add(1);
                state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
            }
            Reading::Light { visible } if state.light_at.is_none_or(|last| at >= last) => {
                state.light_at = Some(at);
                if state.snapshot.visible != Some(visible) {
                    state.snapshot.visible = Some(visible);
                    state.snapshot.revision = state.snapshot.revision.wrapping_add(1);
                }
            }
            // Native clear reports do not shorten the documented event holds.
            _ => {}
        }
        drop(state);
        self.update();
    }

    fn update(&self) {
        let next = self.snapshot();
        let changed = {
            let mut shown = self.shown.lock().unwrap();
            let changed = *shown != next;
            *shown = next;
            changed
        };
        if changed {
            for watcher in self.watchers.lock().unwrap().iter() {
                watcher();
            }
        }
    }
}

/// Follow new diagnostic lines. A bounded initial tail restores the current
/// native process's last alert policy; historical detections never wake it.
pub fn start(ui: Arc<ui::Ui>, telemetry: Arc<Telemetry>) {
    tokio::spawn(async move {
        let path = PathBuf::from("/media/log/nlclient");
        let mut position = None;
        let mut policy = AlertPolicy::default();
        let mut yielded = false;
        let mut protected = false;
        let mut native_pid = None;
        let mut pid_checked = Instant::now() - Duration::from_secs(2);
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            telemetry.update();
            if pid_checked.elapsed() >= Duration::from_secs(2) {
                pid_checked = Instant::now();
                let current = crate::pids("nlclient").into_iter().next().map(|pid| pid as u32);
                if native_pid != current {
                    native_pid = current;
                    policy = AlertPolicy::default();
                    position = None;
                    yielded = false;
                    protected = false;
                    ui.set_detached_base(false);
                    ui.set_native_alert_protected(false);
                }
            }
            let suppress = policy.suppressed(crate::system::hardware::physical_wires());
            ui.set_detached_base(suppress);
            let next_protected = policy.protected(crate::system::hardware::physical_wires());
            if protected != next_protected {
                protected = next_protected;
                ui.set_native_alert_protected(protected);
            }
            if yielded && !suppress {
                // A formerly empty base now has wires, or its attachment
                // changed: restore its equipment-power notice.
                ui::nest_alert();
            }
            yielded = suppress;
            let Ok(metadata) = std::fs::metadata(&path) else { continue };
            let initial = position.is_none();
            let (inode, at) = match position {
                Some((inode, at)) if inode == metadata.ino() && at <= metadata.len() => (inode, at),
                Some(_) => (metadata.ino(), 0),
                None => (metadata.ino(), metadata.len().saturating_sub(65536)),
            };
            if at == metadata.len() {
                position = Some((inode, at));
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
            for line in text.lines().skip(usize::from(offset != at || (initial && offset != 0))) {
                crate::system::hardware::line(line);
                if policy.observe(line, native_pid) {
                    let wires = crate::system::hardware::physical_wires();
                    yielded = policy.suppressed(wires);
                    protected = policy.protected(wires);
                    ui.set_detached_base(yielded);
                    // A real new alert restores protection even if a previous
                    // protected alert was acknowledged on its verified dial.
                    ui.set_native_alert_protected(protected);
                    if !initial && protected {
                        ui::nest_alert();
                    }
                }
                // Startup restores the current native process's last alert
                // without replaying a wake. Old sensor detections stay silent.
                if !initial {
                    if let Some(reading) = reading(line) {
                        let now = chrono::Utc::now().timestamp_millis();
                        let Some(at) = logged_at(line) else { continue };
                        if at > now {
                            continue;
                        }
                        telemetry.reading(reading, at);
                        if ui.has_presence() {
                            if let Reading::Presence(sensor, true) = reading {
                                let hold = match sensor {
                                    Sensor::Motion => MOTION_HOLD_MS,
                                    Sensor::Near => NEAR_HOLD_MS,
                                };
                                if now - at < hold {
                                    ui::sensed(sensor);
                                }
                            }
                        }
                    }
                }
            }
        }
    });
}

/// The last actual alert event is distinct from having observed no event.
/// Protection is restored at startup without inventing an alert from missing
/// logs, and is discarded when the reporting native process changes.
#[derive(Default)]
struct AlertPolicy {
    observed: bool,
    notice: Option<StandaloneNotice>,
}

impl AlertPolicy {
    fn observe(&mut self, line: &str, native_pid: Option<u32>) -> bool {
        if !line.contains("alert manager: showing alert:") || native_pid.is_none() || log_pid(line) != native_pid {
            return false;
        }
        self.observed = true;
        self.notice = standalone_notice(line);
        true
    }

    fn suppressed(&self, wires: Option<bool>) -> bool {
        self.observed && suppresses_notice(self.notice, wires)
    }

    fn protected(&self, wires: Option<bool>) -> bool {
        self.observed && !self.suppressed(wires)
    }
}

fn log_pid(line: &str) -> Option<u32> {
    let (_, name) = line.split_once(" nlclient[")?;
    let digits = name.split([':', ']']).next()?;
    digits.parse().ok()
}

/// These notices never change native equipment checks or relay interlocks.
/// Their shared native alert class also contains real wiring and thermal faults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StandaloneNotice {
    Attachment,
    EquipmentPower,
}

fn suppresses_notice(notice: Option<StandaloneNotice>, physical_wires: Option<bool>) -> bool {
    match notice {
        Some(StandaloneNotice::Attachment) => true,
        Some(StandaloneNotice::EquipmentPower) => physical_wires == Some(false),
        None => false,
    }
}

fn standalone_notice(line: &str) -> Option<StandaloneNotice> {
    let (_, alert) = line.split_once("alert manager: showing alert:")?;
    let alert = alert.trim().trim_matches(['\'', '"']);
    if matches!(
        alert,
        "To use the thermostat, attach the display to its base."
            | "Please attach the display to its base"
            | "Please remove the thermostat from its base, then reattach it."
    ) {
        return Some(StandaloneNotice::Attachment);
    }
    if alert == "The power from your equipment to the thermostat may be off." {
        return Some(StandaloneNotice::EquipmentPower);
    }
    alert.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.')).find_map(|identifier| match identifier
    {
        "backplateconnectionsalert.pleaseattach.aw" | "backplateconnectionsalert.pleasereattach.aw" => {
            Some(StandaloneNotice::Attachment)
        }
        "backplateconnectionsalert.poweroff.aw" => Some(StandaloneNotice::EquipmentPower),
        _ => None,
    })
}

#[derive(Clone, Copy)]
enum Reading {
    Presence(Sensor, bool),
    Light { visible: u32 },
}

/// Native diagnostic timestamps are UTC and include subsecond precision.
fn logged_at(line: &str) -> Option<i64> {
    let mut words = line.split_ascii_whitespace();
    let timestamp = format!("{} {}", words.next()?, words.next()?);
    chrono::NaiveDateTime::parse_from_str(&timestamp, "%Y-%m-%d %H:%M:%S%.f")
        .ok()
        .map(|time| time.and_utc().timestamp_millis())
}

fn number(line: &str, key: &str) -> Option<u32> {
    let value = line.split_once(key)?.1.trim_start();
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn reading(line: &str) -> Option<Reading> {
    let (_, message) = line.split_once("backplate controller: ")?;
    if let Some(value) = message.strip_prefix("publishing pir msg ") {
        return match value.split_ascii_whitespace().next()?.trim_end_matches(',') {
            "true" => Some(Reading::Presence(Sensor::Motion, true)),
            "false" => Some(Reading::Presence(Sensor::Motion, false)),
            _ => None,
        };
    }
    if let Some(value) = message.strip_prefix("publishing near pir msg ") {
        let level = value.split_ascii_whitespace().next()?.trim_end_matches(',').parse::<u32>().ok()?;
        return Some(Reading::Presence(Sensor::Near, level > 0));
    }
    if message.starts_with("publishing tp - ") {
        number(message, "maxud:")?;
        return Some(Reading::Presence(Sensor::Near, true));
    }
    if message.starts_with("ambient light ") {
        return Some(Reading::Light { visible: number(message, "ambient light ")? });
    }
    None
}

#[cfg(test)]
fn sensed(line: &str) -> Option<Sensor> {
    match reading(line)? {
        Reading::Presence(sensor, true) => Some(sensor),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_logs_and_previous_process_alerts_do_not_invent_a_fault_or_a_notice() {
        let mut policy = AlertPolicy::default();
        assert!(!policy.suppressed(Some(false)));
        assert!(!policy.protected(Some(false)));
        assert!(!policy.observe(
            "2026-12-12 06:00:00.000000 unit nlclient[12:alerts] alert manager: showing alert: thermal",
            Some(13)
        ));
        assert!(!policy.protected(Some(false)));
        assert!(!policy.observe("alert manager: showing alert: thermal", Some(13)));
        assert!(!policy.observe("2026-12-12 06:00:00.000000 unit nlclient[13:alerts] ambient light 4", Some(13)));
    }

    #[test]
    fn current_native_faults_stay_protected_until_a_real_replacement_notice() {
        let mut policy = AlertPolicy::default();
        let line = |alert: &str| {
            format!("2026-12-12 06:00:00.000000 unit nlclient[13:alerts] alert manager: showing alert: {alert}")
        };
        assert!(policy.observe(&line("backplateconnectionsalert.pleaseattach.aw"), Some(13)));
        assert!(policy.suppressed(None));
        assert!(!policy.protected(None));
        assert!(policy.observe(&line("backplateconnectionsalert.poweroffduetotemp.aw"), Some(13)));
        assert!(!policy.suppressed(Some(false)), "empty wiring never reclassifies a thermal fault");
        assert!(policy.protected(Some(false)));
        assert!(policy.observe(&line("backplateconnectionsalert.poweroff.aw"), Some(13)));
        assert!(policy.protected(None), "unknown equipment power keeps native priority");
        assert!(policy.suppressed(Some(false)), "confirmed empty wiring permits the exact base power notice");
    }

    #[test]
    fn standalone_notices_require_exact_identity_and_power_requires_empty_physical_wiring() {
        for alert in [
            "Please attach the display to its base",
            "To use the thermostat, attach the display to its base.",
            "Please remove the thermostat from its base, then reattach it.",
            "backplateconnectionsalert.pleaseattach.aw",
            "backplateconnectionsalert.pleasereattach.aw",
        ] {
            let notice = standalone_notice(&format!("alert manager: showing alert: {alert}"));
            assert_eq!(notice, Some(StandaloneNotice::Attachment));
            for wires in [None, Some(false), Some(true)] {
                assert!(suppresses_notice(notice, wires));
            }
        }
        for alert in
            ["The power from your equipment to the thermostat may be off.", "backplateconnectionsalert.poweroff.aw"]
        {
            let notice = standalone_notice(&format!("alert manager: showing alert: {alert}"));
            assert_eq!(notice, Some(StandaloneNotice::EquipmentPower));
            assert!(suppresses_notice(notice, Some(false)));
            assert!(!suppresses_notice(notice, Some(true)));
            assert!(!suppresses_notice(notice, None));
        }
        for alert in [
            "BackplateConnectionsAlert",
            "Low battery",
            "Wiring fault",
            "backplate not connected",
            "backplateconnectionsalert.poweroffduetotemp.aw",
            "backplateconnectionsalert.wirechanged.aw",
            "backplateconnectionsalert.unsupported.aw",
        ] {
            assert_eq!(standalone_notice(&format!("alert manager: showing alert: {alert}")), None);
        }
    }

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
