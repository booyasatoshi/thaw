//! A completion confirmation, explicitly requested once per companion action.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Deserialize;

#[derive(Default)]
pub(super) struct History {
    ids: VecDeque<String>,
    last: Option<Instant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    id: String,
}

impl History {
    pub(super) fn receive(&mut self, payload: &[u8], now: Instant) -> Result<bool, String> {
        if payload.len() > 256 {
            return Err("configuration confirmation is too large".into());
        }
        let action: Action = serde_json::from_slice(payload).map_err(|_| "invalid configuration confirmation")?;
        if action.id.is_empty()
            || action.id.len() > 64
            || !action.id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
        {
            return Err("configuration confirmation needs a short action id".into());
        }
        if self.ids.contains(&action.id) {
            return Ok(false);
        }
        self.ids.push_back(action.id);
        if self.ids.len() > 64 {
            self.ids.pop_front();
        }
        if self.last.is_some_and(|last| now.saturating_duration_since(last) < Duration::from_secs(2)) {
            return Ok(false);
        }
        self.last = Some(now);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmations_are_bounded_deduplicated_and_rate_limited() {
        let mut history = History::default();
        let now = Instant::now();
        assert_eq!(history.receive(br#"{"id":"save-1"}"#, now), Ok(true));
        assert_eq!(history.receive(br#"{"id":"save-1"}"#, now + Duration::from_secs(4)), Ok(false));
        assert_eq!(history.receive(br#"{"id":"save-2"}"#, now + Duration::from_secs(1)), Ok(false));
        assert_eq!(history.receive(br#"{"id":"save-3"}"#, now + Duration::from_secs(3)), Ok(true));
        assert!(history.receive(br#"{"id":"","secret":"not logged"}"#, now).is_err());
        assert!(history.receive(&[b'x'; 257], now).is_err());
    }
}
