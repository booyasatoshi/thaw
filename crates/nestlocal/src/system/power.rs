//! The unit's power: whether it has outside power, from its backplate or
//! USB, or runs on its battery alone, read where Nest's shutdown daemon
//! (nlshutdownd) reads it (device::Power); and the battery's charge, from
//! its voltage, the only measure the unit gives.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);
const SETTLE: Duration = Duration::from_secs(30);
const STABLE: Duration = Duration::from_secs(5);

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

/// The voltages read as an empty and a full battery: at 3.5 V the battery
/// is critical, and a charged unit on its wiring holds 3.86-3.93 V.
pub const EMPTY: f64 = 3.5;
const FULL: f64 = 3.9;
/// Below this the battery is low: the unit starts to shut things down.
pub const LOW: f64 = 3.6;

/// The battery's charge in whole percent, linear between EMPTY and FULL.
pub fn percent(volts: f64) -> u8 {
    ((volts - EMPTY) / (FULL - EMPTY) * 100.0).clamp(0.0, 100.0).round() as u8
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
    pub usb: Option<bool>,
    pub usb_connections: u64,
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
    on_battery: Option<Instant>,
    stable: Option<(Instant, f64)>,
}

impl Estimate {
    fn sample(&mut self, on_battery: bool, external: bool, hardware: HardwareBattery, now: Instant) -> Battery {
        let mut battery = Battery { full: hardware.full, charging: hardware.charging, ..Default::default() };
        let measured = hardware.capacity.or_else(|| (external && hardware.full == Some(true)).then_some(100));
        if let Some(level) = measured {
            self.last = Some(level);
            battery.level = Some(level);
            self.on_battery = None;
            self.stable = None;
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
        if now.duration_since(since) >= SETTLE && now.duration_since(stable) >= STABLE {
            let level = percent(voltage);
            self.last = Some(level);
            battery.level = Some(level);
            battery.last_estimate = false;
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
            external: outside(&[backplate, usb]),
            usb,
            usb_connections: self.reading.usb_connections.saturating_add(u64::from(connected)),
            battery: self.reading.battery,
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
        let mut estimate = Estimate::default();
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
            // Any raw external/unknown sample blocks voltage estimation at
            // once, even before debouncing notices a connection. Rechecking
            // after the ADC read also rejects a connection during that read.
            let on_battery =
                outside(&before) == Some(false) && outside(&after) == Some(false) && reading.external == Some(false);
            let external =
                outside(&before) == Some(true) && outside(&after) == Some(true) && reading.external == Some(true);
            reading.battery = estimate.sample(on_battery, external, hardware, Instant::now());
            watch.set_reading(reading);
            std::thread::sleep(POLL);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
            Reading { external: Some(true), usb: Some(true), usb_connections: 0, ..Reading::default() }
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
    fn usb_changes_are_reported_even_while_the_backplate_supplies_power() {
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
