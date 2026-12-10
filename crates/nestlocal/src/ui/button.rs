//! One physical button gesture produces either a press or a hold, never both.
//! Event timestamps preserve its duration when drawing delays input delivery.

use super::machine::Input;
use std::time::{Duration, Instant};

pub(super) const HOLD: Duration = Duration::from_millis(600);

struct Down {
    at: Instant,
    lit: bool,
    held: bool,
}

#[derive(Default)]
pub(super) struct Button {
    down: Option<Down>,
}

impl Button {
    pub fn pressed(&self) -> bool {
        self.down.is_some()
    }

    /// Ignore duplicate down reports rather than restarting the hold timer.
    pub fn begin(&mut self, at: Instant, lit: bool) -> bool {
        if self.down.is_some() {
            return false;
        }
        self.down = Some(Down { at, lit, held: false });
        true
    }

    /// Run before each queued event, and while waiting with the button down.
    pub fn advance(&mut self, at: Instant) -> Option<bool> {
        let down = self.down.as_mut()?;
        if down.held || at.saturating_duration_since(down.at) < HOLD {
            return None;
        }
        down.held = true;
        Some(down.lit)
    }

    pub fn release(&mut self, at: Instant) -> Option<(Input, bool)> {
        let down = self.down.take()?;
        if down.held {
            return None;
        }
        let input = if at.saturating_duration_since(down.at) >= HOLD { Input::LongPress } else { Input::Press };
        Some((input, down.lit))
    }

    /// A replacement screen cannot inherit the gesture that preceded it.
    pub fn cancel(&mut self) {
        self.down = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_down_and_release_keep_the_physical_hold_duration() {
        let now = Instant::now();
        let mut button = Button::default();
        button.begin(now, true);
        assert_eq!(button.release(now + HOLD), Some((Input::LongPress, true)));
        assert_eq!(button.release(now + HOLD), None);
    }

    #[test]
    fn a_timer_hold_has_no_short_press_on_release() {
        let now = Instant::now();
        let mut button = Button::default();
        button.begin(now, false);
        assert_eq!(button.advance(now + HOLD), Some(false));
        assert_eq!(button.advance(now + HOLD + HOLD), None);
        assert_eq!(button.release(now + HOLD + HOLD), None);
    }

    #[test]
    fn a_hold_precedes_a_queued_ring_event_and_is_not_repeated() {
        let now = Instant::now();
        let mut button = Button::default();
        button.begin(now, true);
        assert_eq!(button.advance(now + HOLD - Duration::from_millis(1)), None);
        assert_eq!(button.advance(now + HOLD + Duration::from_millis(1)), Some(true));
        assert_eq!(button.release(now + HOLD + Duration::from_millis(2)), None);
    }

    #[test]
    fn a_short_press_stays_short_and_duplicate_down_does_not_reset_a_hold() {
        let now = Instant::now();
        let mut button = Button::default();
        button.begin(now, true);
        assert_eq!(button.release(now + HOLD - Duration::from_millis(1)), Some((Input::Press, true)));
        button.begin(now, true);
        assert!(!button.begin(now + HOLD, true));
        assert_eq!(button.release(now + HOLD), Some((Input::LongPress, true)));
    }

    #[test]
    fn changing_context_consumes_the_old_gestures_release() {
        let now = Instant::now();
        let mut button = Button::default();
        button.begin(now, true);
        button.cancel();
        assert_eq!(button.advance(now + HOLD), None);
        assert_eq!(button.release(now + HOLD), None);
        assert!(button.begin(now + HOLD, true));
        assert_eq!(button.release(now + HOLD + Duration::from_millis(20)), Some((Input::Press, true)));
    }
}
