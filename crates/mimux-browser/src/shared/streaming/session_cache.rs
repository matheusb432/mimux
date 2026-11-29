//! Generation and response tracking for the one shared browser connection.

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SessionGeneration(u64);

/// How the open stream session relates to one open at an earlier moment, such as when the page was
/// hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionSince {
    /// A session opened after that moment, so the box answered since.
    Opened,
    /// The session open at that moment is still open, which shows only that it has not closed yet.
    Kept,
    /// No session is open.
    Closed,
}

impl SessionSince {
    pub(super) fn new(earlier: Option<SessionGeneration>, open: Option<SessionGeneration>) -> Self {
        match open {
            None => Self::Closed,
            Some(open) if earlier.is_some_and(|earlier| open <= earlier) => Self::Kept,
            Some(_) => Self::Opened,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct SessionAttempt {
    pub(super) generation: SessionGeneration,
    responses: u64,
}

struct SessionEntry<T> {
    generation: SessionGeneration,
    responses: u64,
    /// The responses the session had received when the page last returned to the foreground.
    responses_at_return: Option<u64>,
    value: T,
}

pub(super) struct SessionCache<T> {
    generation: u64,
    entry: Option<SessionEntry<T>>,
}

impl<T> SessionCache<T> {
    pub(super) const fn new() -> Self {
        Self {
            generation: 0,
            entry: None,
        }
    }

    pub(super) fn get_or_insert_with(
        &mut self,
        create: impl FnOnce(SessionGeneration) -> T,
    ) -> (SessionAttempt, &T) {
        let entry = self.entry.get_or_insert_with(|| {
            self.generation = self.generation.wrapping_add(1);
            let generation = SessionGeneration(self.generation);
            SessionEntry {
                generation,
                responses: 0,
                responses_at_return: None,
                value: create(generation),
            }
        });
        (
            SessionAttempt {
                generation: entry.generation,
                responses: entry.responses,
            },
            &entry.value,
        )
    }

    pub(super) const fn is_occupied(&self) -> bool {
        self.entry.is_some()
    }

    pub(super) fn received(&mut self, generation: SessionGeneration) {
        if let Some(entry) = self
            .entry
            .as_mut()
            .filter(|entry| entry.generation == generation)
        {
            entry.responses = entry.responses.wrapping_add(1);
        }
    }

    pub(super) fn retire(&mut self, generation: SessionGeneration) -> Option<T> {
        self.clear_if(|entry| entry.generation == generation)
    }

    pub(super) fn retire_unresponsive(&mut self, attempt: SessionAttempt) -> Option<T> {
        self.clear_if(|entry| {
            entry.generation == attempt.generation && entry.responses == attempt.responses
        })
    }

    /// Remembers what the open session had received as the page returns to the foreground.
    pub(super) fn mark_returned(&mut self) {
        if let Some(entry) = self.entry.as_mut() {
            entry.responses_at_return = Some(entry.responses);
        }
    }

    /// Retires the session `generation` names when nothing on it answered since the page last
    /// returned, which a session opened since then never is.
    pub(super) fn retire_silent_since_return(
        &mut self,
        generation: SessionGeneration,
    ) -> Option<T> {
        self.clear_if(|entry| {
            entry.generation == generation && entry.responses_at_return == Some(entry.responses)
        })
    }

    fn clear_if(&mut self, matches: impl FnOnce(&SessionEntry<T>) -> bool) -> Option<T> {
        if self.entry.as_ref().is_some_and(matches) {
            self.clear()
        } else {
            None
        }
    }

    pub(super) fn clear(&mut self) -> Option<T> {
        self.entry.take().map(|entry| entry.value)
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionCache, SessionGeneration, SessionSince};

    #[test]
    fn only_a_session_opened_after_the_earlier_one_counts_as_opened_since() {
        let (hidden, reopened) = (SessionGeneration(3), SessionGeneration(4));
        assert_eq!(
            SessionSince::new(Some(hidden), Some(hidden)),
            SessionSince::Kept
        );
        assert_eq!(
            SessionSince::new(Some(hidden), Some(reopened)),
            SessionSince::Opened
        );
        assert_eq!(SessionSince::new(None, Some(hidden)), SessionSince::Opened);
        assert_eq!(SessionSince::new(Some(hidden), None), SessionSince::Closed);
    }

    #[test]
    fn concurrent_recovery_retires_once_and_old_events_preserve_the_replacement() {
        let mut cache = SessionCache::new();
        let (first, _) = cache.get_or_insert_with(|_| "first");
        let (joined, _) = cache.get_or_insert_with(|_| "unexpected");
        assert_eq!(first.generation, joined.generation);
        assert_eq!(cache.retire_unresponsive(first), Some("first"));
        let (replacement, value) = cache.get_or_insert_with(|_| "replacement");
        assert_eq!(*value, "replacement");
        assert_ne!(first.generation, replacement.generation);

        cache.received(first.generation);
        assert_eq!(cache.retire_unresponsive(joined), None);
        assert_eq!(cache.retire(first.generation), None);
        assert_eq!(cache.retire_unresponsive(replacement), Some("replacement"));
    }

    #[test]
    fn only_a_session_silent_since_the_return_is_retired_for_an_unanswered_probe() {
        let mut cache = SessionCache::new();
        let (before, _) = cache.get_or_insert_with(|_| "before");
        assert_eq!(
            cache.retire_silent_since_return(before.generation),
            None,
            "a session the page never returned to keeps serving"
        );
        cache.received(before.generation);
        cache.mark_returned();
        cache.received(before.generation);
        assert_eq!(
            cache.retire_silent_since_return(before.generation),
            None,
            "a session that answered since the return keeps serving"
        );

        cache.mark_returned();
        assert_eq!(
            cache.retire_silent_since_return(before.generation),
            Some("before")
        );
        let (replacement, _) = cache.get_or_insert_with(|_| "replacement");
        assert_eq!(cache.retire_silent_since_return(before.generation), None);
        assert_eq!(
            cache.retire_silent_since_return(replacement.generation),
            None,
            "a session opened after the return is not judged by it"
        );
    }

    #[test]
    fn a_response_on_another_stream_preserves_the_transport() {
        let mut cache = SessionCache::new();
        let (attempt, _) = cache.get_or_insert_with(|_| "connected");
        cache.received(attempt.generation);
        assert_eq!(cache.retire_unresponsive(attempt), None);
        let (next_attempt, _) = cache.get_or_insert_with(|_| "unexpected");
        assert_eq!(cache.retire_unresponsive(next_attempt), Some("connected"));
    }
}
