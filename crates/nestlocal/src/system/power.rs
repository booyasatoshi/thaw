//! Independent attachment and USB power observations. Physical attachment
//! alone never proves a backplate power supply. Prefer hardware battery
//! capacity/status when available; otherwise expose a settled voltage estimate.

use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
const SETTLE: Duration = Duration::from_secs(30);
const STABLE: Duration = Duration::from_secs(5);
const SAMPLE_GAP: Duration = Duration::from_secs(2);
const SAVE_EVERY: Duration = Duration::from_secs(5 * 60);
const ESTIMATE_PATH: &str = "/media/data/thaw-battery-estimate.json";

/// Electrical settling continues while Linux is suspended. This clock is
/// independent of time synchronization and falls back on older kernels.
fn elapsed_time() -> Duration {
    #[cfg(target_os = "linux")]
    {
        let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: time is valid writable storage for clock_gettime.
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) } == 0
            && time.tv_sec >= 0
            && (0..1_000_000_000).contains(&time.tv_nsec)
        {
            return Duration::new(time.tv_sec as u64, time.tv_nsec as u32);
        }
    }
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// A wake-capable device can resume the suspended unit on a USB power edge.
/// This enables that event source, without holding the processor awake.
fn enable_wakeup(path: &std::path::Path) -> Result<bool, String> {
    let status = match std::fs::read_to_string(path) {
        Ok(status) => status,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if status.trim() != "disabled" {
        return Ok(false);
    }
    use std::io::Write;
    // Open an existing node only: a disappearing or absent device is not a
    // file to create, including when this helper is exercised off-device.
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    file.write_all(b"enabled").map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(true)
}

/// Include the USB supply's immediate device as well as known controllers.
/// Resolve symlinks to deduplicate class/bus aliases; do not walk up through
/// I2C or platform ancestors, which can include unrelated wake sources.
fn usb_wakeup_paths(usb: &std::path::Path, controllers: &[&str]) -> Vec<std::path::PathBuf> {
    let mut paths: Vec<_> = controllers.iter().map(|path| std::path::PathBuf::from(*path)).collect();
    if let Some(parent) = usb.parent() {
        paths.push(parent.join("power/wakeup"));
        paths.push(parent.join("device/power/wakeup"));
    }
    for path in &mut paths {
        if let Ok(canonical) = std::fs::canonicalize(path.as_path()) {
            *path = canonical;
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn usb_wakeup() {
    let power = &crate::device::current().power;
    for path in usb_wakeup_paths(std::path::Path::new(power.usb), power.usb_wake) {
        match enable_wakeup(&path) {
            Ok(true) => crate::logf!("power: enabled USB wake: {}", path.display()),
            Ok(false) => {}
            Err(error) => crate::logf!("power: USB wake: {error}"),
        }
    }
}

/// The existing voltage indicator's endpoints. These are not a calibrated
/// cell-capacity curve or evidence of the charger's Full state.
pub const EMPTY: f64 = 3.5;
const ESTIMATE_HIGH: f64 = 3.9;
/// Below this the battery is low: the unit starts to shut things down.
pub const LOW: f64 = 3.6;

/// An approximate voltage indicator in whole percent, not measured capacity.
pub fn percent(volts: f64) -> u8 {
    ((volts - EMPTY) / (ESTIMATE_HIGH - EMPTY) * 100.0).clamp(0.0, 100.0).round() as u8
}

/// A sysfs line: 1 or on, 0 or off.
fn line(text: &str) -> Option<bool> {
    match text.trim() {
        "1" | "on" => Some(true),
        "0" | "off" => Some(false),
        _ => None,
    }
}

/// A known source proves outside power; battery alone requires every source
/// to be known off, since an unreadable source could still be supplying it.
fn outside(lines: &[Option<bool>]) -> Option<bool> {
    if lines.contains(&Some(true)) {
        Some(true)
    } else if !lines.is_empty() && lines.iter().all(|line| *line == Some(false)) {
        Some(false)
    } else {
        None
    }
}

type Watcher = Box<dyn Fn() + Send + Sync>;

/// Confirmed supply status. USB connections count observed off-to-on changes,
/// never the initial reading or recovery from an unreadable USB status.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Reading {
    pub external: Option<bool>,
    /// Physical base attachment, independent of electrical supply.
    pub backplate: Option<bool>,
    pub usb: Option<bool>,
    pub usb_connections: u64,
    pub battery_voltage_mv: Option<u16>,
    pub hardware_revision: u64,
    pub battery: Battery,
}

/// A shared battery reading. A voltage estimate is retained while charging;
/// only the hardware's explicit Full status can establish a full charge.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Battery {
    pub level: Option<u8>,
    pub last_estimate: bool,
    pub full: Option<bool>,
    pub charging: Option<bool>,
}

#[derive(Default)]
struct HardwareBattery {
    capacity: Option<u8>,
    voltage: Option<f64>,
    full: Option<bool>,
    charging: Option<bool>,
}

struct BatterySupply(std::path::PathBuf);

impl BatterySupply {
    fn find() -> Option<Self> {
        std::fs::read_dir("/sys/class/power_supply").ok()?.filter_map(Result::ok).find_map(|entry| {
            std::fs::read_to_string(entry.path().join("type"))
                .is_ok_and(|kind| kind.trim() == "Battery")
                .then(|| Self(entry.path()))
        })
    }

    fn read(&self) -> HardwareBattery {
        let read = |name| std::fs::read_to_string(self.0.join(name)).ok();
        let capacity = read("capacity").and_then(|value| value.trim().parse::<u8>().ok()).filter(|value| *value <= 100);
        let voltage = read("voltage_now")
            .and_then(|value| value.trim().parse::<f64>().ok())
            .map(|microvolts| microvolts / 1_000_000.0)
            .filter(|volts| volts.is_finite() && (2.0..=5.5).contains(volts));
        let (full, charging) = match read("status").as_deref().map(str::trim) {
            Some("Full") => (Some(true), Some(false)),
            Some("Charging") => (Some(false), Some(true)),
            Some("Discharging" | "Not charging") => (Some(false), Some(false)),
            _ => (None, None),
        };
        HardwareBattery { capacity, voltage, full, charging }
    }
}

#[derive(Default)]
struct Estimate {
    last: Option<u8>,
    on_battery: Option<Duration>,
    stable: Option<(Duration, f64)>,
    sampled: Option<Duration>,
    settled: Option<SavedEstimate>,
}

/// Only a settled, directly read battery voltage is saved. This is a last
/// estimate after restart, never a new observation or a charger-full claim.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct SavedEstimate {
    level: u8,
    voltage: f64,
    measured_at: i64,
}

impl SavedEstimate {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let saved: Self = serde_json::from_slice(bytes).ok()?;
        (saved.voltage.is_finite()
            && (2.0..=5.5).contains(&saved.voltage)
            && saved.level <= 100
            && saved.level == percent(saved.voltage)
            && saved.measured_at >= 0)
            .then_some(saved)
    }
}

impl Estimate {
    fn restored(path: &std::path::Path) -> Self {
        let saved = std::fs::read(path).ok().and_then(|bytes| SavedEstimate::parse(&bytes));
        Self { last: saved.map(|saved| saved.level), ..Self::default() }
    }

    fn sample(&mut self, on_battery: bool, external: bool, hardware: HardwareBattery, now: Duration) -> Battery {
        if self.sampled.is_some_and(|last| now.saturating_sub(last) > SAMPLE_GAP) {
            // A reading from before suspend cannot establish post-resume
            // voltage stability; require fresh ADC samples for STABLE again.
            self.stable = None;
        }
        self.sampled = Some(now);
        let mut battery = Battery { full: hardware.full, charging: hardware.charging, ..Default::default() };
        let measured = hardware.capacity.or_else(|| (external && hardware.full == Some(true)).then_some(100));
        if let Some(level) = measured {
            self.last = Some(level);
            battery.level = Some(level);
            self.on_battery = None;
            self.stable = None;
            self.settled = None;
            return battery;
        }
        battery.level = self.last;
        battery.last_estimate = self.last.is_some();
        if !on_battery {
            self.on_battery = None;
            self.stable = None;
            return battery;
        }
        let since = *self.on_battery.get_or_insert(now);
        let Some(voltage) = hardware.voltage else {
            self.stable = None;
            return battery;
        };
        let stable = match self.stable {
            Some((since, reference)) if (reference - voltage).abs() <= 0.02 => since,
            _ => {
                self.stable = Some((now, voltage));
                now
            }
        };
        if now.saturating_sub(since) >= SETTLE && now.saturating_sub(stable) >= STABLE {
            let level = percent(voltage);
            self.last = Some(level);
            battery.level = Some(level);
            battery.last_estimate = false;
            self.settled = Some(SavedEstimate { level, voltage, measured_at: chrono::Utc::now().timestamp().max(0) });
        }
        battery
    }
}

/// Two matching known samples confirm a transition. Losing a source's status
/// makes it unknown immediately and requires confirmation when it returns.
#[derive(Default)]
struct Debounce {
    confirmed: Option<bool>,
    candidate: Option<bool>,
}

impl Debounce {
    fn sample(&mut self, value: Option<bool>) -> Option<bool> {
        match value {
            None => {
                self.confirmed = None;
                self.candidate = None;
            }
            value if value == self.confirmed => self.candidate = None,
            value if value == self.candidate => {
                self.confirmed = value;
                self.candidate = None;
            }
            value => self.candidate = value,
        }
        self.confirmed
    }
}

#[derive(Default)]
struct Samples {
    backplate: Debounce,
    usb: Debounce,
    reading: Reading,
}

impl Samples {
    fn sample(&mut self, backplate: Option<bool>, usb: Option<bool>) -> Reading {
        let backplate = self.backplate.sample(backplate);
        let usb = self.usb.sample(usb);
        let connected = self.reading.usb == Some(false) && usb == Some(true);
        self.reading = Reading {
            external: outside(&[backplate.filter(|attached| !attached), usb]),
            backplate,
            usb,
            usb_connections: self.reading.usb_connections.saturating_add(u64::from(connected)),
            battery: self.reading.battery,
            battery_voltage_mv: self.reading.battery_voltage_mv,
            hardware_revision: self.reading.hardware_revision,
        };
        self.reading
    }
}

/// The unit's confirmed supplies, and who is told when they change.
#[derive(Default)]
pub struct Watch {
    reading: Mutex<Reading>,
    watchers: Mutex<Vec<Watcher>>,
}

impl Watch {
    /// Outside power; none where the unit doesn't say.
    pub fn external(&self) -> Option<bool> {
        self.reading().external
    }

    pub fn reading(&self) -> Reading {
        *self.reading.lock().unwrap()
    }

    pub fn battery(&self) -> Battery {
        self.reading().battery
    }

    /// Calls f whenever a confirmed supply or the USB connection count changes.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        self.watchers.lock().unwrap().push(Box::new(f));
    }

    #[cfg(test)]
    pub(crate) fn set(&self, external: Option<bool>) {
        self.set_reading(Reading { external, ..self.reading() });
    }

    #[cfg(test)]
    pub(crate) fn set_battery(&self, battery: Battery) {
        self.set_reading(Reading { battery, ..self.reading() });
    }

    fn set_reading(&self, reading: Reading) {
        let changed = {
            let mut current = self.reading.lock().unwrap();
            std::mem::replace(&mut *current, reading) != reading
        };
        if changed {
            for w in self.watchers.lock().unwrap().iter() {
                w();
            }
        }
    }
}

/// Samples while the unit is awake; the timer holds no wake lock and does not
/// stop Linux suspending between interactions.
pub fn watch(watch: Arc<Watch>) {
    usb_wakeup();
    let power = &crate::device::current().power;
    let read = |path: &str| std::fs::read_to_string(path).ok().as_deref().and_then(line);
    std::thread::spawn(move || {
        let mut samples = Samples::default();
        let mut estimate = Estimate::restored(std::path::Path::new(ESTIMATE_PATH));
        let mut saved_at: Option<Duration> = None;
        let mut saved_level = estimate.last;
        let mut was_external = None;
        let mut battery = BatterySupply::find();
        loop {
            // These are sysfs logical values. Do not invert the backplate
            // solely because its signal name is active low: the driver may
            // already normalize that polarity.
            let before = [read(power.backplate), read(power.usb)];
            if battery.is_none() {
                battery = BatterySupply::find();
            }
            let hardware = battery.as_ref().map(BatterySupply::read).unwrap_or_default();
            let after = [read(power.backplate), read(power.usb)];
            let mut reading = samples.sample(after[0], after[1]);
            super::hardware::attachment(reading.backplate);
            reading.external = outside(&[super::hardware::backplate_supply(reading.backplate), reading.usb]);
            reading.battery_voltage_mv = hardware.voltage.map(|volts| (volts * 1000.0).round() as u16);
            reading.hardware_revision = super::hardware::revision();
            // Any raw external/unknown sample blocks voltage estimation at
            // once, even before debouncing notices a connection. Rechecking
            // after the ADC read also rejects a connection during that read.
            let on_battery = outside(&[super::hardware::backplate_supply(before[0]), before[1]]) == Some(false)
                && outside(&[super::hardware::backplate_supply(after[0]), after[1]]) == Some(false)
                && reading.external == Some(false);
            let external = before[1] == Some(true) && after[1] == Some(true) && reading.external == Some(true);
            let now = elapsed_time();
            reading.battery = estimate.sample(on_battery, external, hardware, now);
            if let Some(saved) = estimate.settled {
                let changed = saved_level != Some(saved.level);
                let connecting = external && was_external == Some(false);
                let due = saved_at.is_none_or(|last| now.saturating_sub(last) >= SAVE_EVERY);
                if due && (changed || saved_at.is_none()) || connecting && changed {
                    if let Ok(bytes) = serde_json::to_vec(&saved) {
                        match crate::system::durable::replace(std::path::Path::new(ESTIMATE_PATH), &bytes, 0o600) {
                            Ok(()) => {
                                saved_at = Some(now);
                                saved_level = Some(saved.level);
                            }
                            Err(error) => {
                                // A failed save must not turn polling into
                                // repeated flash writes or repeated errors.
                                saved_at = Some(now);
                                crate::logf!("power: cannot preserve battery estimate: {error}");
                            }
                        }
                    }
                }
            }
            was_external = Some(external);
            watch.set_reading(reading);
            std::thread::sleep(POLL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volts(voltage: f64) -> HardwareBattery {
        HardwareBattery { voltage: Some(voltage), ..HardwareBattery::default() }
    }

    #[test]
    fn fresh_voltage_settles_on_battery_and_never_becomes_a_usb_charge_measurement() {
        let mut estimate = Estimate::default();
        assert_eq!(estimate.sample(false, true, volts(3.95), Duration::ZERO).level, None);
        for seconds in 1..=31 {
            let reading = estimate.sample(true, false, volts(3.7), Duration::from_secs(seconds));
            assert_eq!(reading.level, (seconds == 31).then_some(50));
            assert_ne!(reading.full, Some(true));
        }
        let charging = estimate.sample(false, true, volts(4.1), Duration::from_secs(32));
        assert_eq!(charging.level, Some(50));
        assert!(charging.last_estimate);
        assert_eq!(charging.full, None);
    }

    #[test]
    fn suspended_settling_uses_elapsed_time_but_requires_fresh_stable_samples_afterward() {
        let mut estimate = Estimate::default();
        estimate.sample(true, false, volts(3.7), Duration::ZERO);
        for seconds in 100..105 {
            assert_eq!(estimate.sample(true, false, volts(3.7), Duration::from_secs(seconds)).level, None);
        }
        let reading = estimate.sample(true, false, volts(3.7), Duration::from_secs(105));
        assert_eq!(reading.level, Some(50));
        assert!(!reading.last_estimate);
    }

    #[test]
    fn saved_voltage_estimates_survive_restart_as_explicitly_retained_readings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("estimate.json");
        let saved = SavedEstimate { level: 50, voltage: 3.7, measured_at: 1_796_850_000 };
        crate::system::durable::replace(&path, &serde_json::to_vec(&saved).unwrap(), 0o600).unwrap();
        let mut estimate = Estimate::restored(&path);
        let reading = estimate.sample(false, true, volts(3.99), Duration::ZERO);
        assert_eq!(reading.level, Some(50));
        assert!(reading.last_estimate);
        assert_eq!(reading.full, None);
        assert!(SavedEstimate::parse(br#"{"level":100,"voltage":3.7,"measured_at":0}"#).is_none());
        assert!(SavedEstimate::parse(br#"{"level":50,"voltage":0.0,"measured_at":0}"#).is_none());
    }

    #[test]
    fn usb_wakeup_enables_an_existing_disabled_device_once() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("wakeup");
        std::fs::write(&path, "disabled\n").unwrap();
        assert!(enable_wakeup(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "enabled");
        std::fs::write(&path, "enabled\n").unwrap();
        assert!(!enable_wakeup(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "enabled\n", "already enabled stays untouched");
    }

    #[test]
    fn usb_wakeup_leaves_missing_and_unsupported_devices_untouched() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("wakeup");
        assert!(!enable_wakeup(&path).unwrap());
        assert!(!path.exists());
        std::fs::write(&path, "unsupported\n").unwrap();
        assert!(!enable_wakeup(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "unsupported\n");
    }

    #[test]
    fn usb_wakeup_resolves_only_usb_device_aliases_and_known_controllers() {
        let directory = tempfile::tempdir().unwrap();
        let usb = directory.path().join("usb");
        let controller = directory.path().join("controller/power/wakeup");
        let unrelated = directory.path().join("power/wakeup");
        std::fs::create_dir_all(usb.join("power")).unwrap();
        std::fs::create_dir_all(controller.parent().unwrap()).unwrap();
        std::fs::create_dir_all(unrelated.parent().unwrap()).unwrap();
        for path in [&usb.join("power/wakeup"), &controller, &unrelated] {
            std::fs::write(path, "disabled").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&usb, usb.join("device")).unwrap();
        let paths = usb_wakeup_paths(&usb.join("vbus"), &[controller.to_str().unwrap()]);
        #[cfg(unix)]
        assert_eq!(paths.len(), 2, "device alias is not enabled twice");
        for path in paths {
            enable_wakeup(&path).unwrap();
        }
        assert_eq!(std::fs::read_to_string(usb.join("power/wakeup")).unwrap(), "enabled");
        assert_eq!(std::fs::read_to_string(controller).unwrap(), "enabled");
        assert_eq!(std::fs::read_to_string(unrelated).unwrap(), "disabled", "never walk up into the bus");
    }

    #[test]
    fn percent_is_linear_from_empty_to_full_and_clamped() {
        for (volts, want) in [(3.0, 0), (3.5, 0), (3.6, 25), (3.7, 50), (3.864, 91), (3.9, 100), (4.2, 100)] {
            assert_eq!(percent(volts), want, "{volts}");
        }
    }

    #[test]
    fn either_line_gives_outside_power_and_none_read_says_nothing() {
        for (text, want) in [("1\n", Some(true)), ("on\n", Some(true)), ("0", Some(false)), ("off", Some(false))] {
            assert_eq!(line(text), want, "{text:?}");
        }
        assert_eq!(line("Vbus off, timeout 1100"), None);
        assert_eq!(outside(&[Some(false), Some(true)]), Some(true), "USB alone");
        assert_eq!(outside(&[Some(true), None]), Some(true), "backplate alone");
        assert_eq!(outside(&[Some(false), Some(false)]), Some(false), "on the battery");
        assert_eq!(outside(&[Some(false), None]), None, "USB could still be supplying power");
        assert_eq!(outside(&[None, Some(false)]), None, "backplate could still be supplying power");
        assert_eq!(outside(&[None, None]), None);
    }

    #[test]
    fn startup_connected_and_unknown_recovery_do_not_count_as_usb_connections() {
        let mut samples = Samples::default();
        assert_eq!(samples.sample(Some(false), Some(true)), Reading::default());
        assert_eq!(
            samples.sample(Some(false), Some(true)),
            Reading {
                external: Some(true),
                backplate: Some(false),
                usb: Some(true),
                usb_connections: 0,
                ..Reading::default()
            }
        );
        assert_eq!(samples.sample(Some(false), None).usb, None);
        assert_eq!(samples.sample(Some(false), Some(true)).usb, None);
        assert_eq!(samples.sample(Some(false), Some(true)).usb_connections, 0);

        // An unreadable interval also breaks an earlier known-off history.
        samples.sample(Some(false), Some(false));
        samples.sample(Some(false), Some(false));
        samples.sample(Some(false), None);
        samples.sample(Some(false), Some(true));
        assert_eq!(samples.sample(Some(false), Some(true)).usb_connections, 0);
    }

    #[test]
    fn usb_contact_bounce_is_ignored_and_each_confirmed_reconnection_counts_once() {
        let mut samples = Samples::default();
        samples.sample(Some(false), Some(false));
        assert_eq!(samples.sample(Some(false), Some(false)).external, Some(false));
        assert_eq!(samples.sample(Some(false), Some(true)).usb, Some(false));
        assert_eq!(samples.sample(Some(false), Some(false)).usb_connections, 0);
        samples.sample(Some(false), Some(true));
        assert_eq!(samples.sample(Some(false), Some(true)).usb_connections, 1);

        for usb in [Some(false), Some(true), Some(false), Some(true), Some(true)] {
            let reading = samples.sample(Some(false), usb);
            assert_eq!(reading.usb, Some(true));
            assert_eq!(reading.usb_connections, 1);
        }
        samples.sample(Some(false), Some(false));
        assert_eq!(samples.sample(Some(false), Some(false)).usb, Some(false));
        samples.sample(Some(false), Some(true));
        assert_eq!(samples.sample(Some(false), Some(true)).usb_connections, 2);
    }

    #[test]
    fn usb_changes_are_reported_independently_of_backplate_attachment() {
        let watch = Watch::default();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = calls.clone();
        watch.on_change(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        let mut samples = Samples::default();
        for usb in [Some(false), Some(false), Some(true), Some(true), Some(true)] {
            watch.set_reading(samples.sample(Some(true), usb));
        }
        assert_eq!(watch.external(), Some(true));
        assert_eq!(watch.reading().usb, Some(true));
        assert_eq!(watch.reading().usb_connections, 1);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
    }

    #[test]
    fn attachment_never_claims_external_power_or_a_cable_connection() {
        let mut samples = Samples::default();
        samples.sample(Some(true), Some(false));
        let attached = samples.sample(Some(true), Some(false));
        assert_eq!(attached.backplate, Some(true));
        assert_eq!(attached.usb, Some(false));
        assert_eq!(attached.external, None, "attachment supplies no electrical evidence");
        samples.sample(Some(false), Some(false));
        assert_eq!(samples.sample(Some(false), Some(false)).external, Some(false));
    }

    #[test]
    fn watchers_hear_only_changes() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = Watch::default();
        let counted = calls.clone();
        w.on_change(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        for external in [Some(true), Some(true), Some(false), None, None] {
            w.set(external);
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 3);
        assert_eq!(w.external(), None);
    }
}
