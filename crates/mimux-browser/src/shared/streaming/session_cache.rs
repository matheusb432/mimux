//! Generation and response tracking for the one shared browser connection.

use std::cell::Cell;

use mimux_models::connections::client_event::SessionUnresponsiveCause;

/// How many new streams in a row may fail to open or answer by their opener's deadline before the
/// session is given up on, even while its older streams answer.
const STREAMS_UNANSWERED_MAX: u32 = 3;

/// Who opens streams on the shared session across its attempts, such as one terminal or one feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StreamOpener(u64);

impl StreamOpener {
    /// An opener distinct from every other on this page.
    pub(crate) fn new() -> Self {
        thread_local! {
            static NEXT: Cell<u64> = const { Cell::new(0) };
        }
        NEXT.with(|next| {
            let opener = next.get();
            next.set(opener.wrapping_add(1));
            Self(opener)
        })
    }
}

/// How a new stream on the session failed its opener.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StreamMiss {
    /// The session did not create the stream in time, which only the session causes.
    Creation,
    /// The stream received no first frame by its opener's deadline, which the server's own work
    /// for that opener, such as a terminal that is slow to attach, can cause too.
    Unanswered(StreamOpener),
}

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
    /// Whether the session had opened when the attempt joined it, so the attempt's deadline ran
    /// only on an open session.
    joined_open: bool,
}

struct SessionEntry<T> {
    generation: SessionGeneration,
    responses: u64,
    /// Whether the session opened.
    opened: bool,
    /// New streams that failed to open or answer in time since one last answered.
    streams_unanswered: u32,
    /// The openers whose unanswered streams count among them, each once.
    openers_unanswered: Vec<StreamOpener>,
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
                opened: false,
                streams_unanswered: 0,
                openers_unanswered: Vec::new(),
                responses_at_return: None,
                value: create(generation),
            }
        });
        (
            SessionAttempt {
                generation: entry.generation,
                responses: entry.responses,
                joined_open: entry.opened,
            },
            &entry.value,
        )
    }

    pub(super) const fn is_occupied(&self) -> bool {
        self.entry.is_some()
    }

    /// Notes that the session `generation` opened.
    pub(super) fn mark_opened(&mut self, generation: SessionGeneration) {
        if let Some(entry) = self.entry_mut(generation) {
            entry.opened = true;
        }
    }

    fn entry_mut(&mut self, generation: SessionGeneration) -> Option<&mut SessionEntry<T>> {
        self.entry
            .as_mut()
            .filter(|entry| entry.generation == generation)
    }

    /// Counts a frame the session `generation` received, the first of its stream when
    /// `first_on_stream`.
    pub(super) fn received(&mut self, generation: SessionGeneration, first_on_stream: bool) {
        if let Some(entry) = self.entry_mut(generation) {
            entry.responses = entry.responses.wrapping_add(1);
            if first_on_stream {
                entry.streams_unanswered = 0;
                entry.openers_unanswered.clear();
            }
        }
    }

    pub(super) fn retire(&mut self, generation: SessionGeneration) -> Option<T> {
        self.clear_if(|entry| entry.generation == generation)
    }

    /// Notes that a stream `attempt` opened on its session failed its opener as `miss` says, and
    /// retires the session, with why, when nothing on it answered since the attempt joined it open
    /// or its new streams failed too many times in a row.
    ///
    /// A session still opening is left to its own bound. A stream whose deadline ran while its
    /// session was opening is judged only by its creation, and an opener's unanswered streams count
    /// once, so one opener whose server is slow to answer it does not retire the session.
    pub(super) fn retire_after_unanswered_stream(
        &mut self,
        attempt: SessionAttempt,
        miss: StreamMiss,
    ) -> Option<(T, SessionUnresponsiveCause)> {
        let entry = self
            .entry_mut(attempt.generation)
            .filter(|entry| entry.opened)?;
        let counted = match miss {
            StreamMiss::Creation => true,
            StreamMiss::Unanswered(opener) => {
                let first_of_opener =
                    attempt.joined_open && !entry.openers_unanswered.contains(&opener);
                if first_of_opener {
                    entry.openers_unanswered.push(opener);
                }
                first_of_opener
            }
        };
        if counted {
            entry.streams_unanswered = entry.streams_unanswered.saturating_add(1);
        }
        let cause = if attempt.joined_open && entry.responses == attempt.responses {
            SessionUnresponsiveCause::NoResponse
        } else if entry.streams_unanswered >= STREAMS_UNANSWERED_MAX {
            SessionUnresponsiveCause::StreamsUnanswered
        } else {
            return None;
        };
        self.clear().map(|value| (value, cause))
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
    use super::{
        STREAMS_UNANSWERED_MAX, SessionAttempt, SessionCache, SessionGeneration, SessionSince,
        SessionUnresponsiveCause, StreamMiss, StreamOpener,
    };

    type Cache = SessionCache<&'static str>;

    /// Starts `value`'s session and opens it.
    fn opened(cache: &mut Cache, value: &'static str) -> SessionGeneration {
        let (attempt, _) = cache.get_or_insert_with(|_| value);
        cache.mark_opened(attempt.generation);
        attempt.generation
    }

    fn join(cache: &mut Cache) -> SessionAttempt {
        cache.get_or_insert_with(|_| "unexpected").0
    }

    /// Joins the session, whose heartbeat answers meanwhile, and reports `miss` on it.
    fn miss_while_answering(
        cache: &mut Cache,
        miss: StreamMiss,
    ) -> Option<(&'static str, SessionUnresponsiveCause)> {
        let attempt = join(cache);
        cache.received(attempt.generation, false);
        cache.retire_after_unanswered_stream(attempt, miss)
    }

    fn unanswered() -> StreamMiss {
        StreamMiss::Unanswered(StreamOpener::new())
    }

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
        let mut cache = Cache::new();
        let first_generation = opened(&mut cache, "first");
        let first = join(&mut cache);
        let joined = join(&mut cache);
        assert_eq!(first.generation, joined.generation);
        assert_eq!(
            cache.retire_after_unanswered_stream(first, unanswered()),
            Some(("first", SessionUnresponsiveCause::NoResponse))
        );
        let replacement_generation = opened(&mut cache, "replacement");
        assert_ne!(first_generation, replacement_generation);
        let replacement = join(&mut cache);

        cache.received(first_generation, true);
        assert_eq!(
            cache.retire_after_unanswered_stream(joined, unanswered()),
            None
        );
        assert_eq!(cache.retire(first_generation), None);
        assert_eq!(
            cache.retire_after_unanswered_stream(replacement, unanswered()),
            Some(("replacement", SessionUnresponsiveCause::NoResponse))
        );
    }

    #[test]
    fn a_session_still_opening_is_left_to_its_own_bound() {
        let mut cache = Cache::new();
        let (opening, _) = cache.get_or_insert_with(|_| "opening");
        for _ in 0..STREAMS_UNANSWERED_MAX {
            assert_eq!(
                cache.retire_after_unanswered_stream(opening, StreamMiss::Creation),
                None
            );
            assert_eq!(
                cache.retire_after_unanswered_stream(opening, unanswered()),
                None
            );
        }

        cache.mark_opened(opening.generation);
        for _ in 1..STREAMS_UNANSWERED_MAX {
            assert_eq!(
                miss_while_answering(&mut cache, StreamMiss::Creation),
                None,
                "misses before the session opened do not count"
            );
        }
        assert_eq!(
            miss_while_answering(&mut cache, StreamMiss::Creation),
            Some(("opening", SessionUnresponsiveCause::StreamsUnanswered))
        );
    }

    #[test]
    fn a_stream_whose_deadline_ran_while_its_session_opened_is_judged_only_by_its_creation() {
        let mut cache = Cache::new();
        let (joined_opening, _) = cache.get_or_insert_with(|_| "slow to open");
        cache.mark_opened(joined_opening.generation);

        for _ in 0..STREAMS_UNANSWERED_MAX {
            assert_eq!(
                cache.retire_after_unanswered_stream(joined_opening, unanswered()),
                None,
                "the session that just opened had no time to answer"
            );
        }
        for _ in 1..STREAMS_UNANSWERED_MAX {
            assert_eq!(
                cache.retire_after_unanswered_stream(joined_opening, StreamMiss::Creation),
                None
            );
        }
        assert_eq!(
            cache.retire_after_unanswered_stream(joined_opening, StreamMiss::Creation),
            Some(("slow to open", SessionUnresponsiveCause::StreamsUnanswered))
        );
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
        cache.received(before.generation, true);
        cache.mark_returned();
        cache.received(before.generation, false);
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
        let mut cache = Cache::new();
        let generation = opened(&mut cache, "connected");
        let attempt = join(&mut cache);
        cache.received(generation, true);
        assert_eq!(
            cache.retire_after_unanswered_stream(attempt, unanswered()),
            None
        );
        let next_attempt = join(&mut cache);
        assert_eq!(
            cache.retire_after_unanswered_stream(next_attempt, unanswered()),
            Some(("connected", SessionUnresponsiveCause::NoResponse))
        );
    }

    #[test]
    fn new_streams_of_distinct_openers_failing_in_a_row_retire_a_session_whose_older_streams_answer()
     {
        let mut cache = Cache::new();
        let generation = opened(&mut cache, "stalled");
        cache.received(generation, true);

        for _ in 1..STREAMS_UNANSWERED_MAX {
            assert_eq!(miss_while_answering(&mut cache, unanswered()), None);
        }
        let answered = join(&mut cache);
        cache.received(answered.generation, true);
        for _ in 1..STREAMS_UNANSWERED_MAX {
            assert_eq!(
                miss_while_answering(&mut cache, unanswered()),
                None,
                "a new stream that answered starts the count again"
            );
        }

        assert_eq!(
            miss_while_answering(&mut cache, unanswered()),
            Some(("stalled", SessionUnresponsiveCause::StreamsUnanswered))
        );
    }

    #[test]
    fn one_opener_whose_streams_go_unanswered_leaves_a_session_that_answers_alone() {
        let mut cache = Cache::new();
        opened(&mut cache, "answering");
        let terminal = StreamMiss::Unanswered(StreamOpener::new());

        for _ in 0..3 * STREAMS_UNANSWERED_MAX {
            assert_eq!(miss_while_answering(&mut cache, terminal), None);
        }
    }

    #[test]
    fn streams_the_session_fails_to_create_in_a_row_retire_it_whoever_opens_them() {
        let mut cache = Cache::new();
        opened(&mut cache, "full");

        for _ in 1..STREAMS_UNANSWERED_MAX {
            assert_eq!(miss_while_answering(&mut cache, StreamMiss::Creation), None);
        }

        assert_eq!(
            miss_while_answering(&mut cache, StreamMiss::Creation),
            Some(("full", SessionUnresponsiveCause::StreamsUnanswered))
        );
    }
}
