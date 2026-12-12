//! Short-lived, low-priority companion greetings. Names are never persisted.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::Deserialize;

pub(super) const DURATION: Duration = Duration::from_secs(4);
const MAX_TTL_MS: u64 = 10_000;
const CLOCK_MIN_MS: u64 = 1_577_836_800_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u8,
    id: String,
    text: String,
    issued_at_ms: u64,
    expires_at_ms: u64,
}

pub(super) struct Notice {
    pub id: String,
    pub text: String,
    pub until: Instant,
}

#[derive(Default)]
pub(super) struct Inbox {
    ids: VecDeque<String>,
    pending: Option<Notice>,
}

impl Inbox {
    pub fn receive(&mut self, payload: &[u8], now: Instant, unix_ms: Option<u64>) -> Result<(), String> {
        if payload.len() > 1024 {
            return Err("greeting is too large".into());
        }
        let request: Request = serde_json::from_slice(payload).map_err(|_| "invalid greeting")?;
        let wall = unix_ms.filter(|value| *value >= CLOCK_MIN_MS).ok_or("greeting needs a valid device clock")?;
        let ttl = request.expires_at_ms.checked_sub(request.issued_at_ms).filter(|ttl| *ttl > 0 && *ttl <= MAX_TTL_MS);
        if request.schema != 1
            || request.id.is_empty()
            || request.id.len() > 64
            || !request.id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
            || ttl.is_none()
            || request.issued_at_ms > wall.saturating_add(2000)
            || request.expires_at_ms <= wall
        {
            return Err("greeting needs a fresh schema 1 request and short id".into());
        }
        let text = request.text.trim();
        if text.is_empty() || text.chars().count() > 80 || text.chars().any(char::is_control) {
            return Err("greeting needs 1 to 80 printable characters".into());
        }
        if self.ids.contains(&request.id) {
            return Ok(());
        }
        self.ids.push_back(request.id.clone());
        if self.ids.len() > 64 {
            self.ids.pop_front();
        }
        let duration = DURATION.min(Duration::from_millis(request.expires_at_ms - wall));
        self.pending = Some(Notice { id: request.id, text: text.to_owned(), until: now + duration });
        Ok(())
    }

    pub fn take(&mut self, now: Instant) -> Option<Notice> {
        self.pending.take().filter(|notice| now < notice.until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: &str, issued: u64, expires: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"schema":1,"id":id,"text":"Good evening Virgil",
            "issued_at_ms":issued,"expires_at_ms":expires}))
        .unwrap()
    }

    #[test]
    fn greetings_expire_deduplicate_and_require_a_fresh_clock() {
        let mut inbox = Inbox::default();
        let now = Instant::now();
        let wall = CLOCK_MIN_MS + 100_000;
        assert!(inbox.receive(&request("a", wall, wall + 5000), now, None).is_err());
        assert!(inbox.receive(&request("a", wall + 2001, wall + 5000), now, Some(wall)).is_err());
        assert!(inbox.receive(&request("a", wall, wall + 10_001), now, Some(wall)).is_err());
        assert!(inbox.receive(&request("a", wall - 1000, wall), now, Some(wall)).is_err());
        inbox.receive(&request("a", wall, wall + 5000), now, Some(wall)).unwrap();
        assert_eq!(inbox.take(now).unwrap().until, now + DURATION);
        inbox.receive(&request("a", wall, wall + 5000), now, Some(wall)).unwrap();
        assert!(inbox.take(now).is_none());
        inbox.receive(&request("b", wall, wall + 1000), now, Some(wall)).unwrap();
        assert!(inbox.take(now + Duration::from_millis(1000)).is_none());
    }
}
