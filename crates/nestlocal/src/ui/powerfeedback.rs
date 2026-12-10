//! A redocking acknowledgement has a bounded lifetime and never invents
//! a connection from startup or an unreadable power supply.

use std::time::{Duration, Instant};

use crate::system::power::Reading;

const SHOWN: Duration = Duration::from_secs(4);

/// Count observed physical backlight transitions, never the initial lit
/// state, MQTT wake requests or presence reports while already lit.
#[derive(Default)]
pub(super) struct ScreenWake {
    lit: Option<bool>,
}

impl ScreenWake {
    pub fn observe(&mut self, lit: Option<bool>) -> bool {
        std::mem::replace(&mut self.lit, lit) == Some(false) && lit == Some(true)
    }
}

#[derive(Default)]
pub(super) struct Feedback {
    initialized: bool,
    reading: Reading,
    since: Option<Instant>,
    disconnected: bool,
}

impl Feedback {
    /// True once for each confirmed USB connection, independently of the
    /// previous screen, battery percentage, or ordinary click preference.
    pub fn observe(&mut self, reading: Reading, now: Instant) -> bool {
        let initialized = std::mem::replace(&mut self.initialized, true);
        self.disconnected = initialized && self.reading.usb == Some(true) && reading.usb == Some(false);
        let connected =
            initialized && reading.usb == Some(true) && reading.usb_connections != self.reading.usb_connections;
        self.reading = reading;
        if connected {
            self.since = Some(now);
        } else if reading.usb != Some(true) || self.since.is_some_and(|since| now.duration_since(since) >= SHOWN) {
            self.since = None;
        }
        connected
    }

    /// One confirmed USB removal; startup and unknown supplies are silent.
    pub fn disconnected(&self) -> bool {
        self.disconnected
    }

    pub fn showing(&self) -> bool {
        self.since.is_some()
    }

    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        self.since.map(|since| now.duration_since(since))
    }

    pub fn dismiss(&mut self) {
        self.since = None;
    }

    pub fn on_battery(&self) -> bool {
        self.reading.external == Some(false)
    }
}

/// A gesture that dismisses the charging screen belongs to that screen,
/// including a button release delivered in a later input batch.
pub(super) fn consume_input(events: &mut Vec<super::device::Event>, dismiss: bool, held: &mut bool) {
    use super::device::{EV_KEY, KEY_ENTER};
    if dismiss {
        for event in events.iter().filter(|event| event.kind == EV_KEY && event.code == KEY_ENTER) {
            *held = event.value != 0;
        }
        events.clear();
    } else if *held {
        events.retain(|event| {
            if event.kind == EV_KEY && event.code == KEY_ENTER {
                if event.value == 0 {
                    *held = false;
                }
                false
            } else {
                true
            }
        });
    }
}

/// The charging screen temporarily owns input, including the release of a
/// button that dismissed it. Normal runtime requests remain the state to
/// restore rather than accidentally releasing a grab the cards still need.
#[derive(Default)]
pub(super) struct Grab {
    normal: bool,
    charge: bool,
    update: bool,
}

impl Grab {
    pub fn normal(&mut self, held: bool) -> Option<bool> {
        let before = self.normal || self.charge || self.update;
        self.normal = held;
        self.changed(before)
    }

    pub fn charge(&mut self, showing: bool, button_held: bool) -> Option<bool> {
        let before = self.normal || self.charge || self.update;
        self.charge = showing || self.charge && button_held;
        self.changed(before)
    }

    pub fn update(&mut self, showing: bool, button_held: bool) -> Option<bool> {
        let before = self.normal || self.charge || self.update;
        self.update = showing || self.update && button_held;
        self.changed(before)
    }

    fn changed(&self, before: bool) -> Option<bool> {
        let after = self.normal || self.charge || self.update;
        (before != after).then_some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_wakes_are_physical_dark_to_lit_edges_not_startup_or_repeated_lit_samples() {
        let mut wakes = ScreenWake::default();
        assert!(!wakes.observe(Some(true)));
        assert!(!wakes.observe(Some(true)));
        assert!(!wakes.observe(Some(false)));
        assert!(!wakes.observe(Some(false)));
        assert!(wakes.observe(Some(true)));
        assert!(!wakes.observe(Some(true)));
        assert!(!wakes.observe(Some(false)));
        assert!(wakes.observe(Some(true)));
        assert!(!wakes.observe(Some(false)));
        assert!(!wakes.observe(None));
        assert!(!wakes.observe(Some(true)), "an unreadable gap must not create a transition");
    }

    fn supply(usb: Option<bool>, connections: u64) -> Reading {
        Reading { external: usb, usb, usb_connections: connections, ..Reading::default() }
    }

    #[test]
    fn startup_does_not_chime_but_redocking_does_once() {
        let now = Instant::now();
        let mut feedback = Feedback::default();
        assert!(!feedback.observe(supply(Some(true), 0), now));
        assert!(!feedback.showing());
        assert!(!feedback.observe(supply(Some(false), 0), now));
        assert!(feedback.on_battery());
        assert!(feedback.observe(supply(Some(true), 1), now));
        assert!(!feedback.observe(supply(Some(true), 1), now + Duration::from_secs(1)));
        assert!(feedback.showing());
        assert!(!feedback.observe(supply(Some(true), 1), now + SHOWN));
        assert!(!feedback.showing());
    }

    #[test]
    fn connections_observed_before_the_ui_started_are_not_replayed() {
        let mut feedback = Feedback::default();
        assert!(!feedback.observe(supply(Some(true), 7), Instant::now()));
        assert!(!feedback.showing());
    }

    #[test]
    fn dismissing_a_charge_screen_does_not_press_the_underlying_control() {
        use super::super::device::{Event, EV_KEY, EV_REL, KEY_ENTER, REL_DIAL};
        let mut held = false;
        let mut events = vec![Event { at: Instant::now(), kind: EV_KEY, code: KEY_ENTER, value: 1 }];
        consume_input(&mut events, true, &mut held);
        assert!(events.is_empty());
        assert!(held);
        events.push(Event { at: Instant::now(), kind: EV_KEY, code: KEY_ENTER, value: 0 });
        consume_input(&mut events, false, &mut held);
        assert!(events.is_empty());
        assert!(!held);
        events.push(Event { at: Instant::now(), kind: EV_REL, code: REL_DIAL, value: 1 });
        consume_input(&mut events, true, &mut held);
        assert!(events.is_empty());
        events.push(Event { at: Instant::now(), kind: EV_REL, code: REL_DIAL, value: 1 });
        consume_input(&mut events, false, &mut held);
        assert_eq!(events.len(), 1, "the next gesture operates the restored screen");
    }

    #[test]
    fn a_native_charge_screen_holds_input_until_its_dismissing_button_is_released() {
        use super::super::device::{Event, EV_KEY, KEY_ENTER};
        let mut grab = Grab::default();
        assert_eq!(grab.charge(true, false), Some(true), "take input from the native screen");
        let mut held = false;
        let mut events = vec![Event { at: Instant::now(), kind: EV_KEY, code: KEY_ENTER, value: 1 }];
        consume_input(&mut events, true, &mut held);
        assert_eq!(grab.charge(false, held), None, "the button's release still belongs to charging");
        events.push(Event { at: Instant::now(), kind: EV_KEY, code: KEY_ENTER, value: 0 });
        consume_input(&mut events, false, &mut held);
        assert!(events.is_empty());
        assert_eq!(grab.charge(false, held), Some(false), "native input resumes after the consumed release");
    }

    #[test]
    fn charging_preserves_normal_grabs_and_tracks_changes_while_a_release_is_pending() {
        let mut grab = Grab::default();
        assert_eq!(grab.normal(true), Some(true));
        assert_eq!(grab.charge(true, false), None);
        assert_eq!(grab.charge(false, false), None, "the cards keep their existing input grab");
        assert_eq!(grab.charge(true, false), None);
        assert_eq!(grab.charge(false, true), None);
        assert_eq!(grab.normal(false), None, "keep charging's grab until the release");
        assert_eq!(grab.charge(false, false), Some(false), "restore the latest normal request");
    }

    #[test]
    fn lost_contact_or_unknown_power_ends_the_confirmation() {
        let now = Instant::now();
        let mut feedback = Feedback::default();
        feedback.observe(supply(Some(false), 0), now);
        assert!(feedback.observe(supply(Some(true), 1), now));
        feedback.observe(supply(None, 1), now);
        assert!(!feedback.showing());
        assert!(!feedback.on_battery());
        assert!(!feedback.observe(supply(Some(true), 1), now));
        feedback.observe(supply(Some(false), 1), now);
        assert!(feedback.observe(supply(Some(true), 2), now));
        feedback.dismiss();
        assert!(!feedback.showing());
        assert!(!feedback.observe(supply(Some(true), 2), now));
    }
}
