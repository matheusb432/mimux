//! Which WebTransport sessions the relay keeps, decided from the wall clock, since the phone's CPU
//! sleeps between packets and a timer of the relay's may fire long after its time: a session the
//! page has not read from lately or that has lasted long ends, checked whenever a session sends
//! something or a new one arrives, and at the cap the session quiet longest gives way to a new one.

use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, SystemTime},
};

/// How many sessions the relay keeps at once.
pub const SESSIONS_MAX: usize = 8;
/// How long a session may go without a frame from its page.
pub const SESSION_SILENCE_MAX: Duration = Duration::from_secs(10);
/// How long a session may last; its page opens another.
pub const SESSION_LIFETIME_MAX: Duration = Duration::from_mins(30);

/// The sessions the relay keeps, by key, with when each opened and last sent a frame.
#[derive(Debug)]
pub(super) struct SessionBook<Key> {
    sessions: HashMap<Key, SessionTimes>,
}

#[derive(Clone, Copy, Debug)]
struct SessionTimes {
    opened_at: SystemTime,
    heard_at: SystemTime,
}

impl<Key: Copy + Eq + Hash> SessionBook<Key> {
    pub(super) fn new() -> Self {
        Self {
            sessions: HashMap::new(),
        }
    }

    /// Keeps the session `key` that opened at `now`, and gives back the sessions to close: those
    /// past their bounds and, at [`SESSIONS_MAX`], the one quiet longest.
    pub(super) fn admit(&mut self, key: Key, now: SystemTime) -> Vec<Key> {
        let mut ended = self.sweep(now);
        if self.sessions.len() >= SESSIONS_MAX
            && let Some(quietest) = self
                .sessions
                .iter()
                .min_by_key(|(_, times)| times.heard_at)
                .map(|(key, _)| *key)
        {
            self.sessions.remove(&quietest);
            ended.push(quietest);
        }
        self.sessions.insert(
            key,
            SessionTimes {
                opened_at: now,
                heard_at: now,
            },
        );
        ended
    }

    /// Notes a frame from the session `key` at `now`, and gives back the sessions to close, `key`
    /// among them once it lasted its longest.
    pub(super) fn heard(&mut self, key: Key, now: SystemTime) -> Vec<Key> {
        if let Some(times) = self.sessions.get_mut(&key) {
            times.heard_at = times.heard_at.max(now);
        }
        self.sweep(now)
    }

    /// Forgets the sessions past their bounds at `now` and gives them back.
    pub(super) fn sweep(&mut self, now: SystemTime) -> Vec<Key> {
        let since = |earlier: SystemTime| now.duration_since(earlier).unwrap_or_default();
        let ended = self
            .sessions
            .iter()
            .filter(|(_, times)| {
                since(times.heard_at) > SESSION_SILENCE_MAX
                    || since(times.opened_at) > SESSION_LIFETIME_MAX
            })
            .map(|(key, _)| *key)
            .collect::<Vec<_>>();
        for key in &ended {
            self.sessions.remove(key);
        }
        ended
    }

    /// Forgets the session `key`, which ended.
    pub(super) fn remove(&mut self, key: Key) {
        self.sessions.remove(&key);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.sessions.len()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::{SESSION_LIFETIME_MAX, SESSION_SILENCE_MAX, SESSIONS_MAX, SessionBook};

    const NO_SESSIONS: [usize; 0] = [];

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_796_256_000 + seconds)
    }

    #[test]
    fn a_session_the_page_stopped_reading_ends_at_the_next_event_of_any_session() {
        let mut book = SessionBook::new();
        assert_eq!(book.admit(1, at(0)), NO_SESSIONS);
        assert_eq!(book.admit(2, at(1)), NO_SESSIONS);
        assert_eq!(book.heard(1, at(8)), NO_SESSIONS);

        let silence = SESSION_SILENCE_MAX.as_secs();
        assert_eq!(book.heard(1, at(1 + silence + 1)), [2]);
        assert_eq!(book.len(), 1);
        assert_eq!(book.admit(3, at(1 + silence + 1 + silence + 1)), [1]);
    }

    #[test]
    fn a_session_ends_once_it_lasted_its_longest_however_often_it_reads() {
        let mut book = SessionBook::new();
        book.admit(1, at(0));
        let lifetime = SESSION_LIFETIME_MAX.as_secs();
        for second in (2..=lifetime).step_by(2) {
            assert_eq!(book.heard(1, at(second)), NO_SESSIONS, "{second}");
        }
        assert_eq!(book.heard(1, at(lifetime + 2)), [1]);
    }

    #[test]
    fn at_the_cap_the_session_quiet_longest_gives_way_to_a_new_one() {
        let mut book = SessionBook::new();
        for key in 0..SESSIONS_MAX {
            assert_eq!(book.admit(key, at(0)), NO_SESSIONS);
        }
        for key in (0..SESSIONS_MAX).filter(|key| *key != 3) {
            book.heard(key, at(5));
        }

        assert_eq!(book.admit(SESSIONS_MAX, at(6)), [3]);
        assert_eq!(book.len(), SESSIONS_MAX);
    }

    #[test]
    fn a_clock_moved_back_ends_no_session() {
        let mut book = SessionBook::new();
        book.admit(1, at(100));
        assert_eq!(book.heard(1, at(0)), NO_SESSIONS);
        assert_eq!(
            book.sweep(at(100 + SESSION_SILENCE_MAX.as_secs())),
            NO_SESSIONS
        );
    }
}
