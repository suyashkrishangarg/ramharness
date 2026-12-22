//! Several API keys for one provider. A session keeps to one key while it
//! works, because providers cache a conversation per account, and moves to the
//! next when that key is at its limit or is refused.

use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

/// How long a key at its limit rests when the provider does not say.
const REST: Duration = Duration::from_secs(60);

/// The keys in a variable's value: one, or several separated by commas,
/// spaces or new lines.
pub fn split(value: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for key in value.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if !key.is_empty() && !keys.iter().any(|known| known == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    RestsUntil(Instant),
    Refused,
}

/// A provider's keys and which of them can be used now.
pub struct Keys {
    keys: Vec<(String, Mutex<State>)>,
}

impl Keys {
    pub fn new(value: Option<&str>) -> Self {
        Self {
            keys: split(value.unwrap_or_default())
                .into_iter()
                .map(|key| (key, Mutex::new(State::Ready)))
                .collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn state(&self, at: usize) -> State {
        let state = *lock(&self.keys[at].1);
        match state {
            State::RestsUntil(until) if until <= Instant::now() => State::Ready,
            state => state,
        }
    }

    /// The first key that is ready, else the one that rests the shortest,
    /// else the first one, whose refusal then tells the user what is wrong.
    pub fn pick(&self) -> Option<String> {
        let indexes = 0..self.keys.len();
        let at = indexes
            .clone()
            .find(|&at| self.state(at) == State::Ready)
            .or_else(|| {
                indexes
                    .filter_map(|at| match self.state(at) {
                        State::RestsUntil(until) => Some((until, at)),
                        _ => None,
                    })
                    .min()
                    .map(|(_, at)| at)
            })
            .unwrap_or(0);
        self.keys.get(at).map(|(key, _)| key.clone())
    }

    /// Notes that the provider answered a call with `key` with HTTP `status`.
    /// True when another key is ready, so the call can go out again at once.
    pub fn failed(&self, key: &str, status: u16, wait: Option<Duration>) -> bool {
        let state = match status {
            429 => State::RestsUntil(Instant::now() + wait.unwrap_or(REST)),
            401..=403 => State::Refused,
            _ => return false,
        };
        if let Some((_, slot)) = self.keys.iter().find(|(known, _)| known == key) {
            *lock(slot) = state;
        }
        (0..self.keys.len()).any(|at| self.state(at) == State::Ready)
    }

    /// How long until a resting key is ready; `None` when none rests.
    pub fn rest(&self) -> Option<Duration> {
        (0..self.keys.len())
            .filter_map(|at| match self.state(at) {
                State::RestsUntil(until) => Some(until.saturating_duration_since(Instant::now())),
                _ => None,
            })
            .min()
    }
}

fn lock(slot: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_holds_one_key_or_several() {
        assert_eq!(split(" one "), ["one"]);
        assert_eq!(split("one,two\n three;two"), ["one", "two", "three"]);
        assert!(split(" , ").is_empty());
        assert!(Keys::new(None).pick().is_none());
    }

    #[test]
    fn a_session_keeps_its_key_until_the_key_is_at_its_limit() {
        let keys = Keys::new(Some("a,b"));
        assert_eq!(keys.pick().as_deref(), Some("a"));
        assert!(!keys.failed("a", 500, None));
        assert_eq!(keys.pick().as_deref(), Some("a"));
        assert!(keys.failed("a", 429, Some(Duration::from_secs(5))));
        assert_eq!(keys.pick().as_deref(), Some("b"));
        // Both rest: the one that is ready first is next.
        assert!(!keys.failed("b", 429, None));
        assert_eq!(keys.pick().as_deref(), Some("a"));
        assert!(keys.rest().is_some_and(|rest| rest <= REST));
    }

    #[test]
    fn a_refused_key_is_not_used_again() {
        let keys = Keys::new(Some("bad,good"));
        assert!(keys.failed("bad", 401, None));
        assert!(!keys.failed("good", 429, Some(Duration::from_secs(9))));
        assert_eq!(keys.pick().as_deref(), Some("good"));
        assert!(!keys.failed("good", 403, None));
        assert_eq!(keys.pick().as_deref(), Some("bad"));
    }
}
