//! The Home Assistant side: MQTT discovery for the thermostat, one JSON
//! state topic every entity reads from, and command topics that change
//! buckets. A changed bucket goes to nlclient on its held subscribe; what
//! the unit then does comes back through its own PUTs, so Home Assistant
//! shows what the unit did, not what was asked.
//!
//!   <prefix>/<serial>/availability     online while nlclient calls in and the
//!                                      broker has nestlocal, else offline
//!                                      (retained, will)
//!   <prefix>/<serial>/state            the computed state (retained)
//!   <prefix>/<serial>/opentherm/state  read-only boiler state (retained)
//!   <prefix>/<serial>/opentherm/availability  freshness of boiler diagnostics
//!   <prefix>/<serial>/raw/<bucket>     each bucket, whole (retained)
//!   <prefix>/<serial>/heating_times    the schedule by day, thermostat/schedule.rs's
//!                                      shown (retained); set/heating_times
//!                                      replaces the days it names
//!   <prefix>/<serial>/hot_water_times  the hot water schedule by day,
//!                                      thermostat/hotwater.rs's shown (retained) while
//!                                      the unit has hot water control and
//!                                      nlclient has synced it, else empty;
//!                                      set/hot_water_times likewise
//!   <prefix>/<serial>/set/<command>    Home Assistant's commands
//!   <prefix>/<serial>/set/raw/<bucket> merge a JSON object into a bucket
//!                                      (anything the entities don't cover)
//!   <prefix>/<serial>/update           unfr0zen's installed and latest
//!                                      versions (retained, update/)
//!   <prefix>/<serial>/set/update       install installs the latest; an
//!                                      http(s) URL, the bundle there
//!   <prefix>/<serial>/set/theme        the home screen theme to show, by its
//!                                      id or label (with -themes, nlclient/theme.rs)

mod client;
mod discovery;
pub mod tls;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use tokio::sync::{mpsc, Notify};

use crate::cloud::json::{num, truthy, Fields};
use crate::cloud::liveness::Liveness;
use crate::cloud::store::Object;
use crate::logf;
use crate::system::clock;
use crate::thermostat::bridge::{eco_targets, hot_water_boost, hot_water_boost_step, Bridge};
use crate::thermostat::commands::LOCK_PIN_HASH;

/// A shared theme installer request; direct MQTT also receives its published status.
struct ThemeRequest {
    request: Value,
    reply: Option<std::sync::mpsc::Sender<Value>>,
}

pub(crate) struct State {
    pub(crate) base: String,
    discovery: String,
    live: Option<Arc<Liveness>>,
    boiler_published: Mutex<Option<crate::thermostat::opentherm::Snapshot>>,
    client: OnceLock<client::Client>,
    /// The unit's wakes since nestlocal started (system/wake.rs).
    wakes: AtomicU64,
    /// Actual physical backlight off-to-on edges since startup.
    screen_wakes: AtomicU64,
    announced: Mutex<Option<BTreeMap<String, String>>>, // discovery topic -> config last published
    /// <base>/hot_water_times as last published; None: not since connecting.
    hot_water_times: Mutex<Option<String>>,
    /// <base>/state as last published; None: not since connecting. A state
    /// that differs from it only by readings that moved
    /// less than thermostat/report.rs's steps is not sent: it is retained.
    state_published: Mutex<Option<Fields>>,
    /// Native hardware topics last queued, including each detection revision.
    hardware_published: Mutex<Option<crate::panel::presence::Snapshot>>,
    /// Each bucket as last published to <base>/raw/<bucket>, by key, held
    /// to the same steps.
    raw_published: Mutex<BTreeMap<String, Fields>>,
    /// A bucket changed: publish_changes sends the state once the change is
    /// in, however many buckets it took.
    state_due: Notify,
    /// The entities are removed, waiting out RENAME_WAIT.
    renaming: AtomicBool,
    time_asked: Mutex<Option<SystemTime>>, // when ask_time last asked, wall clock
    time_ok: mpsc::Sender<()>,             // Home Assistant answered in time
    time_ok_rx: Mutex<Option<mpsc::Receiver<()>>>,
    /// Has keep_boost look at the running hot water boost again: a bucket
    /// changed, or the unit woke.
    boost_check: Notify,
    theme_install: OnceLock<std::sync::mpsc::SyncSender<ThemeRequest>>,
    theme_busy: AtomicBool,
    theme_wire_until: Mutex<Option<Instant>>,
    themes_enabled: AtomicBool,
}

impl State {
    pub(crate) fn new(prefix: &str, discovery: &str, serial: &str, live: Option<Arc<Liveness>>) -> Self {
        let (time_ok, time_ok_rx) = mpsc::channel(1);
        Self {
            base: format!("{prefix}/{serial}"),
            discovery: discovery.into(),
            live,
            boiler_published: Mutex::new(None),
            client: OnceLock::new(),
            wakes: AtomicU64::new(0),
            screen_wakes: AtomicU64::new(0),
            announced: Mutex::new(None),
            hot_water_times: Mutex::new(None),
            state_published: Mutex::new(None),
            hardware_published: Mutex::new(None),
            raw_published: Mutex::new(BTreeMap::new()),
            state_due: Notify::new(),
            renaming: AtomicBool::new(false),
            time_asked: Mutex::new(None),
            time_ok,
            time_ok_rx: Mutex::new(Some(time_ok_rx)),
            boost_check: Notify::new(),
            theme_install: OnceLock::new(),
            theme_busy: AtomicBool::new(false),
            theme_wire_until: Mutex::new(None),
            themes_enabled: AtomicBool::new(false),
        }
    }
}

impl Bridge {
    pub(crate) fn publish_update(&self) {
        if let Some(updates) = self.updates() {
            self.publish(&format!("{}/update", self.mqtt.base), true, updates.state().to_string().as_bytes());
            self.publish(
                &format!("{}/update/progress", self.mqtt.base),
                true,
                serde_json::to_string(&updates.progress()).expect("update progress serializes").as_bytes(),
            );
        }
    }

    /// Connects to the broker, and from then on publishes every change and
    /// takes Home Assistant's commands.
    pub fn run(
        self: &Arc<Self>,
        broker: &client::Broker,
        user: &str,
        password: &str,
        tls: Option<Arc<rustls::ClientConfig>>,
        themes_enabled: bool,
    ) {
        self.mqtt.themes_enabled.store(themes_enabled, Ordering::Relaxed);
        let options = client::Options {
            client_id: format!("nestlocal-{}", self.serial),
            user: (!user.is_empty()).then(|| user.to_string()),
            password: password.into(),
            will: (format!("{}/availability", self.mqtt.base), b"offline".to_vec()),
            tls,
        };
        let (client, connection) = client::Client::new(broker.clone(), options);
        let _ = self.mqtt.client.set(client);
        let bridge = self.clone();
        self.store.watch(move |o| bridge.changed(o));
        let bridge = Arc::downgrade(self);
        self.readings.on_change(move || {
            if let Some(b) = bridge.upgrade() {
                b.publish_state();
            }
        });
        let bridge = Arc::downgrade(self);
        self.occupancy.on_change(move || {
            if let Some(bridge) = bridge.upgrade() {
                bridge.publish_state();
            }
        });
        let bridge = Arc::downgrade(self);
        self.hardware_sensors.on_change(move || {
            if let Some(bridge) = bridge.upgrade() {
                bridge.mqtt.state_due.notify_one();
            }
        });
        let bridge = Arc::downgrade(self);
        self.opentherm.on_change("mqtt", move || {
            if let Some(bridge) = bridge.upgrade() {
                bridge.publish_state();
            }
        });
        let bridge = Arc::downgrade(self);
        self.brightness.on_change(move || {
            if let Some(bridge) = bridge.upgrade() {
                bridge.publish_state();
            }
        });
        let bridge = Arc::downgrade(self);
        self.power.on_change(move || {
            if let Some(bridge) = bridge.upgrade() {
                bridge.publish_state();
            }
        });
        if let Some(live) = &self.mqtt.live {
            let bridge = self.clone();
            live.on_change(move |alive| bridge.publish_availability(alive));
        }
        self.start_theme_installer();
        tokio::spawn(self.clone().keep_time());
        tokio::spawn(self.clone().keep_boost());
        tokio::spawn(self.clone().publish_changes());
        tokio::spawn(self.clone().publish_beacons());
        tokio::spawn(connection.run(self.clone()));
    }

    /// Asks Home Assistant for the time (its time automation); the answer
    /// comes to <base>/set/time.
    fn ask_time(&self) {
        let Some(c) = self.mqtt.client.get().filter(|c| c.is_connected()) else {
            return;
        };
        // The wall clock, not the monotonic one: that one stops while the
        // unit sleeps, and an answer that waited out a sleep must count as
        // late.
        *self.mqtt.time_asked.lock().unwrap() = Some(SystemTime::now());
        c.publish(&format!("{}/time/request", self.mqtt.base), b"", 0, false);
    }

    /// Takes Home Assistant's answer, seconds since 1970, if it is prompt.
    pub fn time_answer(&self, arg: &str) -> Result<(), String> {
        let seconds =
            arg.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 1e9).ok_or("expected seconds since 1970")?;
        let Some(asked) = self.mqtt.time_asked.lock().unwrap().take() else {
            return Ok(()); // not asked
        };
        if clock::answer(asked, UNIX_EPOCH + Duration::from_secs_f64(seconds), "Home Assistant") {
            let _ = self.mqtt.time_ok.try_send(());
        }
        Ok(())
    }

    /// Asks Home Assistant for the time every minute until it answers, then
    /// every 6 hours.
    async fn keep_time(self: Arc<Self>) {
        let Some(mut answered) = self.mqtt.time_ok_rx.lock().unwrap().take() else {
            return;
        };
        loop {
            self.ask_time();
            tokio::select! {
                Some(()) = answered.recv() => tokio::time::sleep(clock::RECHECK).await,
                _ = tokio::time::sleep(clock::RETRY) => {}
            }
        }
    }

    /// Publishes the state when the running hot water boost's length steps
    /// down or ends, which no bucket change marks. The boost ends on the
    /// wall clock and tokio's timers stop while the unit sleeps: each wake
    /// looks again.
    async fn keep_boost(self: Arc<Self>) {
        let mut seen = None;
        loop {
            let dev = self.store.get(&format!("device.{}", self.serial)).map(|o| o.value).unwrap_or_default();
            if boost_stepped(&dev, &mut seen) {
                self.publish_state();
            }
            let step = hot_water_boost_step(&dev).map(|left| Duration::from_secs_f64(left + 1.0));
            tokio::select! {
                _ = self.mqtt.boost_check.notified() => {}
                _ = tokio::time::sleep(step.unwrap_or(Duration::ZERO)), if step.is_some() => {}
            }
        }
    }

    /// Publishes the state after bucket changes. The unit's PUT merges its
    /// buckets one by one, each a change: on the one runtime thread this
    /// runs once the PUT is through, so one state goes out for all of them,
    /// not one per bucket with the others not yet in.
    async fn publish_changes(self: Arc<Self>) {
        loop {
            self.mqtt.state_due.notified().await;
            self.publish_state();
        }
    }

    /// Only receiver health is retained. Observations are bounded and drained
    /// even while disconnected, so a reconnect never replays stale presence.
    async fn publish_beacons(self: Arc<Self>) {
        let mut last = Value::Null;
        let mut heartbeat = Instant::now();
        loop {
            let state = crate::beacons::snapshot();
            let mut signature = state.clone();
            signature.as_object_mut().unwrap().remove("published_at_ms");
            if (signature != last || heartbeat.elapsed() >= Duration::from_secs(15))
                && self.publish(&format!("{}/beacons/state", self.mqtt.base), true, state.to_string().as_bytes())
            {
                last = signature;
                heartbeat = Instant::now();
            }
            if let Some(batch) = crate::beacons::take_batch() {
                if let Some(client) = self.mqtt.client.get() {
                    client.publish_ephemeral(
                        &format!("{}/beacons/advertisements", self.mqtt.base),
                        batch.to_string().as_bytes(),
                        Duration::from_secs(2),
                    );
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    fn connected(&self) {
        logf!("mqtt: connected");
        crate::beacons::connected();
        *self.mqtt.announced.lock().unwrap() = None;
        *self.mqtt.hot_water_times.lock().unwrap() = None;
        *self.mqtt.state_published.lock().unwrap() = None;
        *self.mqtt.hardware_published.lock().unwrap() = None;
        self.mqtt.raw_published.lock().unwrap().clear();
        *self.mqtt.boiler_published.lock().unwrap() = None;
        if let Some(c) = self.mqtt.client.get() {
            c.subscribe(&format!("{}/set/#", self.mqtt.base));
            c.subscribe("homeassistant/status");
        }
        self.publish_availability(self.mqtt.live.as_ref().is_some_and(|l| l.alive()));
        self.ask_time();
        for o in self.store.all() {
            self.publish_raw(&o);
        }
        self.publish_state();
        self.publish_update();
        self.publish_panel();
        self.publish_privacy();
        self.publish_beacon_state();
        if self.themes().is_some() {
            self.publish_theme_inventory();
        } else if !self.mqtt.themes_enabled.load(Ordering::Relaxed) {
            if let Some(c) = self.mqtt.client.get() {
                c.publish(&format!("{}/theme_install/inventory", self.mqtt.base), b"", 1, true);
            }
        }
    }

    fn message(&self, topic: &str, payload: &[u8]) {
        if topic == "homeassistant/status" {
            if payload == b"online" {
                // Home Assistant restarted: announce again, and rename again
                // if it may have missed the last.
                self.naming.lock().unwrap().home_assistant_started();
                *self.mqtt.announced.lock().unwrap() = None;
                *self.mqtt.boiler_published.lock().unwrap() = None;
                *self.mqtt.state_published.lock().unwrap() = None;
                *self.mqtt.hardware_published.lock().unwrap() = None;
                self.publish_state();
                self.publish_update();
                self.publish_privacy();
            }
        } else if topic == format!("{}/set/update", self.mqtt.base) {
            let text = String::from_utf8_lossy(payload);
            match (self.updates(), crate::update::request(&text)) {
                (Some(updates), Some(request)) => updates.install(request),
                _ => logf!("mqtt: update {text:?}: install, or a bundle's http(s) URL"),
            }
        } else if topic == format!("{}/set/visual_pack", self.mqtt.base) && self.panel.enabled() {
            let status = self.panel.ui.visual_pack_request(payload);
            if status["state"] == "receiving" {
                // Keep the CPU available between acknowledged chunks without
                // lighting the display or extending a hold after abandonment.
                self.theme_wire_activity();
            }
            self.publish(&format!("{}/ui/visual_pack", self.mqtt.base), true, status.to_string().as_bytes());
        } else if topic == format!("{}/set/theme_install", self.mqtt.base) {
            self.theme_install_request(payload);
        } else if topic == format!("{}/set/theme", self.mqtt.base) {
            let name = String::from_utf8_lossy(payload);
            match self.themes() {
                Some(themes) => {
                    if let Err(e) = themes.pick(&name) {
                        logf!("mqtt: theme: {e}");
                    }
                }
                None => logf!("mqtt: theme {name:?}: themes are not installed (-themes)"),
            }
        } else if topic.starts_with(&format!("{}/set/", self.mqtt.base)) {
            self.command(topic, payload);
        }
    }

    pub(crate) fn start_theme_installer(&self) {
        if self.themes().is_none() || self.mqtt.theme_install.get().is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<ThemeRequest>(4);
        let bridge = self.me.clone();
        if std::thread::Builder::new()
            .name("theme-install".into())
            .spawn(move || {
                let installer = crate::nlclient::theme_install::Installer::device();
                loop {
                    let request = rx.recv_timeout(Duration::from_secs(1));
                    if matches!(request, Err(std::sync::mpsc::RecvTimeoutError::Disconnected)) {
                        break;
                    }
                    let Some(bridge) = bridge.upgrade() else {
                        break;
                    };
                    let Some(catalog) = bridge.themes() else {
                        break;
                    };
                    if installer.recover(catalog) {
                        bridge.publish_theme_inventory();
                    }
                    if let Ok(request) = request {
                        bridge.mqtt.theme_busy.store(true, Ordering::Relaxed);
                        let status = if request.request["op"] == "inventory" {
                            crate::nlclient::theme_install::device_inventory(catalog)
                        } else {
                            installer.request(&request.request, catalog)
                        };
                        bridge.mqtt.theme_busy.store(false, Ordering::Relaxed);
                        if let Some(reply) = request.reply {
                            let _ = reply.send(status.clone());
                        } else {
                            bridge.publish_theme_status(&status);
                        }
                        if matches!(status["state"].as_str(), Some("installed" | "active" | "removed" | "rolled_back"))
                        {
                            bridge.publish_theme_inventory();
                        }
                    }
                }
            })
            .is_ok()
        {
            let _ = self.mqtt.theme_install.set(tx);
        }
    }

    fn theme_install_request(&self, payload: &[u8]) {
        if payload.len() > 24 * 1024 {
            return;
        }
        let Ok(request) = serde_json::from_slice::<Value>(payload) else {
            return;
        };
        let queued = self
            .mqtt
            .theme_install
            .get()
            .is_some_and(|tx| tx.try_send(ThemeRequest { request: request.clone(), reply: None }).is_ok());
        if !queued {
            self.publish_theme_status(&serde_json::json!({"job":request["job"],"state":"error",
                "error":"theme installer unavailable or busy"}));
        }
    }

    /// Submit a request from a non-MQTT transport without blocking its protocol loop.
    pub(crate) fn submit_theme_request(&self, request: Value) -> Result<std::sync::mpsc::Receiver<Value>, ()> {
        let (reply, rx) = std::sync::mpsc::channel();
        self.mqtt
            .theme_install
            .get()
            .ok_or(())?
            .try_send(ThemeRequest { request, reply: Some(reply) })
            .map_err(|_| ())?;
        Ok(rx)
    }

    /// A paged theme operation can span multiple radio interactions. Expire
    /// the wake hold automatically if the controller stops sending pages.
    pub(crate) fn theme_wire_activity(&self) {
        *self.mqtt.theme_wire_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(10));
    }

    fn publish_theme_status(&self, status: &Value) {
        if let Some(c) = self.mqtt.client.get() {
            c.publish(&format!("{}/theme_install/status", self.mqtt.base), status.to_string().as_bytes(), 1, false);
        }
    }

    pub(crate) fn publish_theme_inventory(&self) {
        if let Some(catalog) = self.themes() {
            if let Some(c) = self.mqtt.client.get() {
                let inventory = crate::nlclient::theme_install::device_inventory(catalog);
                c.publish(
                    &format!("{}/theme_install/inventory", self.mqtt.base),
                    inventory.to_string().as_bytes(),
                    1,
                    true,
                );
            }
        }
    }

    /// The unit woke (system/wake.rs): the connection checks its keepalive.
    pub fn woke(&self) {
        self.mqtt.wakes.fetch_add(1, Ordering::Relaxed);
        self.mqtt.state_due.notify_one();
        self.mqtt.boost_check.notify_one();
        if let Some(c) = self.mqtt.client.get() {
            c.woke();
        }
    }

    pub(crate) fn screen_woke(&self) {
        self.mqtt.screen_wakes.fetch_add(1, Ordering::Relaxed);
        self.mqtt.state_due.notify_one();
    }

    /// Whether `topic` sets the boiler's supply limit. A retained one is an
    /// old command the broker replays on every subscription, which must not
    /// move the boiler's limit again: the handler drops it.
    fn supply_command(&self, topic: &str) -> bool {
        topic.strip_prefix(&self.mqtt.base) == Some("/set/opentherm_live_supply_limit")
    }

    /// Whether the connection, an update or a supply write needs the unit
    /// awake for now (system/wake.rs).
    pub fn holds_awake(&self) -> bool {
        self.mqtt.client.get().is_some_and(client::Client::holds_awake)
            || self.panel.holds_awake()
            || self.updates().is_some_and(|u| u.installing())
            || self.opentherm.writing()
            || self.mqtt.theme_busy.load(Ordering::Relaxed)
            || self.mqtt.theme_wire_until.lock().unwrap().is_some_and(|until| Instant::now() < until)
    }

    fn publish_availability(&self, alive: bool) {
        if let Some(c) = self.mqtt.client.get() {
            c.publish(
                &format!("{}/availability", self.mqtt.base),
                if alive { "online" } else { "offline" }.as_bytes(),
                1,
                true,
            );
        }
    }

    /// Whether the publish was queued.
    pub(crate) fn publish(&self, topic: &str, retain: bool, payload: &[u8]) -> bool {
        self.mqtt.client.get().is_some_and(|c| c.publish(topic, payload, 0, retain))
    }

    fn publish_beacon_state(&self) {
        self.publish(
            &format!("{}/beacons/state", self.mqtt.base),
            true,
            crate::beacons::snapshot().to_string().as_bytes(),
        );
    }

    fn changed(&self, o: &Object) {
        self.publish_raw(o);
        self.mqtt.state_due.notify_one();
        self.mqtt.boost_check.notify_one();
        if o.key == format!("device.{}", self.serial) {
            self.keep_farsight();
        }
    }

    fn publish_raw(&self, o: &Object) {
        let typ = o.key.split_once('.').map_or(o.key.as_str(), |(t, _)| t);
        // The lock PIN's hash stays on the unit: four digits are soon guessed from it.
        let mut value = o.value.clone();
        value.remove(LOCK_PIN_HASH);
        let mut published = self.mqtt.raw_published.lock().unwrap();
        if published.get(&o.key).is_some_and(|last| !raw_differs(typ, last, &value)) {
            return;
        }
        if self.publish(
            &format!("{}/raw/{typ}", self.mqtt.base),
            true,
            Value::Object(value.clone()).to_string().as_bytes(),
        ) {
            published.insert(o.key.clone(), value);
        }
        drop(published);
        if o.key == format!("schedule.{}", self.serial) {
            let configured = self.configured_schedule();
            let o = configured.as_ref().unwrap_or(o);
            let times = crate::thermostat::schedule::shown(&o.value);
            self.publish(
                &format!("{}/schedule", self.mqtt.base),
                true,
                crate::thermostat::schedule::schedule_json(&o.value, &times).to_string().as_bytes(),
            );
            self.publish(&format!("{}/heating_times", self.mqtt.base), true, times.to_string().as_bytes());
        }
    }

    /// What nlclient runs with since thermostat/heatlink.rs restarted it.
    pub(crate) fn publish_state(&self) {
        self.publish_boiler();
        let buckets = self.buckets();
        let (Some(dev), Some(sh)) = (buckets.get("device"), buckets.get("shared")) else {
            return; // the unit has not reported yet
        };
        self.announce(dev, sh);
        self.publish_hardware_sensors();
        let shown = self.shown(dev, sh);
        // Preserve the existing legacy voltage entity topic and history.
        self.publish(
            &format!("{}/power", self.mqtt.base),
            true,
            serde_json::json!({"input":shown.get("backplate_input_voltage")}).to_string().as_bytes(),
        );
        // Diagnostic wake counters are actual state changes too: report an
        // observed edge even when the thermostat temperature is unchanged.
        let compared = shown.clone();
        let mut last = self.mqtt.state_published.lock().unwrap();
        // Remembered once queued: one dropped goes again with the next change.
        if last.as_ref().is_none_or(|last| crate::thermostat::report::differs(last, &compared))
            && self.publish(&format!("{}/state", self.mqtt.base), true, Value::Object(shown).to_string().as_bytes())
        {
            *last = Some(compared);
        }
        drop(last);
        self.publish_hot_water_times(dev);
    }

    /// Preserve existing hardware entity topics and their HA off-delay behavior.
    /// Positive pulses are never retained; retained clears initialize new HA
    /// subscriptions without replaying a historical detection.
    fn publish_hardware_sensors(&self) {
        let snapshot = self.hardware_sensors.snapshot();
        let mut last = self.mqtt.hardware_published.lock().unwrap();
        let Some(client) = self.mqtt.client.get().filter(|client| client.is_connected()) else {
            return;
        };
        let publish = |key: &str, payload: &[u8], retain| {
            client.publish(&format!("{}/{key}", self.mqtt.base), payload, 1, retain)
        };
        let mut queued = true;
        if last
            .as_ref()
            .is_none_or(|old| old.motion != snapshot.motion || old.motion_revision != snapshot.motion_revision)
        {
            queued &= publish("motion", if snapshot.motion { b"ON" } else { b"OFF" }, !snapshot.motion);
        }
        if last.as_ref().is_none_or(|old| old.near != snapshot.near || old.near_revision != snapshot.near_revision) {
            queued &= publish("near", if snapshot.near { b"ON" } else { b"OFF" }, !snapshot.near);
        }
        if let Some(visible) = snapshot.visible {
            if last.as_ref().is_none_or(|old| old.visible != snapshot.visible || old.infrared != snapshot.infrared) {
                let light = serde_json::json!({"visible": visible, "infrared": snapshot.infrared});
                queued &= publish("light", light.to_string().as_bytes(), true);
            }
        }
        if queued {
            *last = Some(snapshot);
        }
    }

    /// The boiler is a linked device, with its own state and freshness.
    fn publish_boiler(&self) {
        let snapshot = self.opentherm.snapshot();
        let mut last = self.mqtt.boiler_published.lock().unwrap();
        if last.as_ref() == Some(&snapshot) {
            return;
        }
        let state = Value::Object(snapshot.values.clone()).to_string();
        let sent = self.publish(&format!("{}/opentherm/state", self.mqtt.base), true, state.as_bytes());
        let available = if snapshot.available() { b"online".as_slice() } else { b"offline".as_slice() };
        if self.publish(&format!("{}/opentherm/availability", self.mqtt.base), true, available) && sent {
            *last = Some(snapshot);
        }
    }

    /// The hot water schedule, only on a unit with hot water control: an
    /// empty retained message clears it otherwise. Sent when it changes.
    fn publish_hot_water_times(&self, dev: &Fields) {
        let times = match self.hot_water_schedule() {
            Some(hw) if truthy(dev.get("has_hot_water_control")) => {
                crate::thermostat::hotwater::shown(&hw.value).to_string()
            }
            _ => String::new(),
        };
        let mut last = self.mqtt.hot_water_times.lock().unwrap();
        // Remembered once queued: one dropped goes again with the next state.
        if last.as_deref() != Some(times.as_str())
            && self.publish(&format!("{}/hot_water_times", self.mqtt.base), true, times.to_string().as_bytes())
        {
            *last = Some(times);
        }
    }

    /// The state, with what no bucket holds: occupancy, the brightness the
    /// unit shows, outside power and the stand-in sensor.
    fn shown(&self, dev: &Fields, sh: &Fields) -> Fields {
        let mut shown = self.state(dev, sh);
        if let Some((heat, cool)) = eco_targets(&shown) {
            let low = heat.map_or(Value::Null, num);
            let high = cool.map_or(Value::Null, num);
            match shown["mode"].as_str() {
                Some("heat") => {
                    shown.insert("target".into(), low);
                }
                Some("cool") => {
                    shown.insert("target".into(), high);
                }
                Some("heat_cool") => {
                    shown.insert("target_low".into(), low);
                    shown.insert("target_high".into(), high);
                }
                _ => {}
            }
        }
        shown.insert("occupancy".into(), self.occupancy.occupied().into());
        let hardware = self.hardware_sensors.snapshot();
        shown.insert("motion".into(), hardware.motion.into());
        shown.insert("near".into(), hardware.near.into());
        shown.insert("visible_light".into(), hardware.visible.map_or(Value::Null, Value::from));
        shown.insert("infrared_light".into(), hardware.infrared.map_or(Value::Null, Value::from));
        let (brightness, automatic) = crate::nlclient::brightness::reported(dev, self.brightness.shown());
        shown.insert("screen_brightness".into(), brightness.map_or(Value::Null, Value::from));
        shown.insert("screen_brightness_auto".into(), automatic.into());
        let power = self.power.reading();
        shown.insert("external_power".into(), power.external.map_or(Value::Null, Value::from));
        if let Some(millivolts) = power.battery_voltage_mv {
            shown.insert("battery_level".into(), Value::from(f64::from(millivolts) / 1000.0));
        }
        shown.extend(crate::system::hardware::fields(dev, sh, power));
        shown.insert("mac_address".into(), dev.get("mac_address").cloned().unwrap_or(Value::Null));
        if let Some(sensor) = self.sensor.get() {
            shown.insert("external_temperature".into(), sensor.reading().map_or(Value::Null, Value::from));
        }
        if let Some(source) = self.temperature_source() {
            shown.insert("temperature_source".into(), source.into());
        }
        let menu = self.paired_menu();
        if menu.choices.len() > 1 {
            shown.insert("paired_sensor".into(), menu.selected.into());
            shown.insert("paired_sensors".into(), serde_json::json!(menu.choices));
        }
        // How the connection fares, since nestlocal started: in the state a
        // reconnection publishes, so a drop shows at once.
        if let Some(themes) = self.themes() {
            shown.insert("theme".into(), themes.shown().into());
            let offered = themes.offered().into_iter().map(|(id, label)| serde_json::json!({"id": id, "label": label}));
            shown.insert("themes".into(), Value::Array(offered.collect()));
        }
        let (reconnects, last_end) = self.mqtt.client.get().map(client::Client::diagnostics).unwrap_or_default();
        shown.insert("mqtt_reconnects".into(), reconnects.into());
        shown.insert("mqtt_last_disconnect".into(), last_end.map_or(Value::Null, Value::from));
        shown.insert("wakes".into(), self.mqtt.wakes.load(Ordering::Relaxed).into());
        shown.insert("screen_wakes".into(), self.mqtt.screen_wakes.load(Ordering::Relaxed).into());
        shown
    }

    /// Handles one command: the change it makes is merged into this unit's
    /// bucket, which then reaches nlclient on its held subscribe.
    pub fn command(&self, topic: &str, payload: &[u8]) {
        let name = topic.strip_prefix(&format!("{}/set/", self.mqtt.base)).unwrap_or(topic);
        if name == "beacons" {
            if let Err(error) = crate::beacons::command(payload) {
                logf!("beacons: {error}");
            }
            self.publish_beacon_state();
            return;
        }
        if name == "check_update" {
            if let Some(updates) = self.updates() {
                updates.check_now();
            }
            return;
        }
        if let Some(result) = self.panel.receive(name, payload) {
            match result {
                Ok(()) if name == "ui" => self.keep_farsight(),
                Err(error) => logf!("panel: {name}: {error}"),
                _ => {}
            }
            return;
        }
        let arg = String::from_utf8_lossy(payload).trim().to_string();
        let _ = self.apply("mqtt", name, &arg);
    }
}

impl client::Handler for Bridge {
    fn connected(&self) {
        Bridge::connected(self);
    }
    fn message(&self, topic: &str, payload: &[u8], retained: bool) {
        if retained && topic.strip_prefix(&self.mqtt.base) == Some("/set/beacons") {
            return logf!("mqtt: ignored retained beacon configuration command");
        }
        if retained
            && self.panel.enabled()
            && topic.strip_prefix(&format!("{}/set/", self.mqtt.base)).is_some_and(crate::panel::transient_command)
        {
            return logf!("mqtt: {topic}: ignored retained panel action");
        }
        if retained && topic.strip_prefix(&self.mqtt.base) == Some("/set/theme_install") {
            return logf!("mqtt: {topic}: ignored retained theme deployment command");
        }
        if retained && self.supply_command(topic) {
            return logf!("mqtt: {topic}: ignored a retained supply limit, publish it unretained");
        }
        Bridge::message(self, topic, payload);
    }
}

/// Whether a bucket moved enough to publish again: as the state, and a
/// paired sensor's by its temperature, not the time it last sent one.
fn raw_differs(typ: &str, last: &Fields, now: &Fields) -> bool {
    if typ == "kryptonite" {
        let without = |f: &Fields| {
            let mut f = f.clone();
            f.remove("last_updated_at");
            f
        };
        return crate::thermostat::report::differs(&without(last), &without(now));
    }
    crate::thermostat::report::differs(last, now)
}

/// Whether the boost length shown differs from the one `seen` holds, which
/// it then takes; the first look sees no change.
fn boost_stepped(dev: &Fields, seen: &mut Option<Option<i64>>) -> bool {
    let now = Some(hot_water_boost(dev));
    let stepped = seen.is_some() && *seen != now;
    *seen = now;
    stepped
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod presence_tests {
    use super::*;
    use crate::fields;
    use crate::thermostat::bridge::tests::test_bridge;

    const PRESENCE: &[u8] = br#"{"cards":[],"presence":{"far":"glance","near":"wake"},"glance":{}}"#;

    fn disabled() -> Fields {
        fields! {"farsight_screen" => "none", "should_wake_on_approach" => false,
        "temperature_scale" => "F", "click_sound" => "off"}
    }

    #[test]
    fn configuring_panel_presence_enables_native_detection_and_preserves_other_preferences() {
        let bridge = test_bridge();
        let original = disabled();
        bridge.store.merge("device.S", &original, 0, 0, true);
        bridge.command("nestlocal/S/set/ui", PRESENCE);
        assert_eq!(bridge.store.get("device.S").unwrap().value, original, "panel is opt-in");
        bridge.panel.enable();
        let expected = fields! {"farsight_screen" => "target_temp", "should_wake_on_approach" => true,
        "temperature_scale" => "F", "click_sound" => "off"};
        bridge.command("nestlocal/S/set/ui", br#"{"cards":[]}"#);
        assert_eq!(bridge.store.get("device.S").unwrap().value, expected, "native presence is enabled by default");
        bridge.command("nestlocal/S/set/ui", PRESENCE);
        let device = bridge.store.get("device.S").unwrap();
        assert_eq!(device.value, expected);
        bridge.command("nestlocal/S/set/ui", PRESENCE);
        assert_eq!(bridge.store.get("device.S").unwrap().revision, device.revision, "already enabled is not rewritten");
    }

    #[test]
    fn late_device_buckets_and_native_changes_reapply_only_the_active_presence_policy() {
        let bridge = test_bridge();
        bridge.panel.enable();
        let watched = Arc::downgrade(&bridge);
        bridge.store.watch(move |object| {
            if let Some(bridge) = watched.upgrade() {
                bridge.changed(object);
            }
        });
        bridge.command("nestlocal/S/set/ui", PRESENCE);
        assert!(bridge.store.get("device.S").is_none(), "do not invent a device before it reports");
        bridge.store.merge("device.S", &disabled(), 0, 0, true);
        let enabled = bridge.store.get("device.S").unwrap().value;
        assert_eq!(enabled["farsight_screen"], "target_temp");
        assert_eq!(enabled["should_wake_on_approach"], true);
        bridge.store.merge("device.S", &disabled(), 0, 0, true);
        assert_eq!(bridge.store.get("device.S").unwrap().value, enabled, "native disable is repaired");
        bridge.store.merge("device.OTHER", &disabled(), 0, 0, true);
        assert_eq!(bridge.store.get("device.OTHER").unwrap().value, disabled(), "another unit is untouched");
        bridge.command("nestlocal/S/set/ui", br#"{"cards":[]}"#);
        bridge.store.merge("device.S", &disabled(), 0, 0, true);
        assert_eq!(bridge.store.get("device.S").unwrap().value, enabled, "native presence defaults remain enabled");
    }

    #[test]
    fn malformed_ui_configuration_does_not_reenable_native_detection() {
        let bridge = test_bridge();
        bridge.panel.enable();
        bridge.command("nestlocal/S/set/ui", PRESENCE);
        bridge.store.merge("device.S", &disabled(), 0, 0, true);
        bridge.command("nestlocal/S/set/ui", b"{");
        assert_eq!(bridge.store.get("device.S").unwrap().value, disabled());
    }
}
