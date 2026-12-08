//! Who waits for the shared stream session to open or close.

use futures_channel::oneshot;

use super::SessionGeneration;

/// The session whose transport is ready, and who waits for it to close or for the next to open.
pub(super) struct OpenSession {
    generation: Option<SessionGeneration>,
    closed: Vec<oneshot::Sender<()>>,
    opened: Vec<oneshot::Sender<()>>,
}

impl OpenSession {
    pub(super) const fn new() -> Self {
        Self {
            generation: None,
            closed: Vec::new(),
            opened: Vec::new(),
        }
    }

    pub(super) const fn generation(&self) -> Option<SessionGeneration> {
        self.generation
    }

    /// Waits for the open session to close; `None` without one.
    pub(super) fn wait_closed(&mut self) -> Option<oneshot::Receiver<()>> {
        self.generation?;
        let (sender, receiver) = oneshot::channel();
        self.closed.retain(|waiting| !waiting.is_canceled());
        self.closed.push(sender);
        Some(receiver)
    }

    /// Waits for the next session to open.
    pub(super) fn wait_opened(&mut self) -> oneshot::Receiver<()> {
        let (sender, receiver) = oneshot::channel();
        self.opened.retain(|waiting| !waiting.is_canceled());
        self.opened.push(sender);
        receiver
    }

    /// Marks `generation` open, returning who waited for a session to open.
    pub(super) fn open(&mut self, generation: SessionGeneration) -> Vec<oneshot::Sender<()>> {
        self.generation = Some(generation);
        std::mem::take(&mut self.opened)
    }

    /// Marks `generation` closed when it is the open session, returning who waited for that.
    pub(super) fn close(&mut self, generation: SessionGeneration) -> Vec<oneshot::Sender<()>> {
        if self.generation != Some(generation) {
            return Vec::new();
        }
        self.generation = None;
        std::mem::take(&mut self.closed)
    }

    /// Forgets the open session, as when the app moves to another box, and those waiting for it to
    /// close; those waiting for the next session to open, such as terminals that stay mounted
    /// across the move, keep waiting.
    pub(super) fn forget(&mut self) {
        self.generation = None;
        self.closed.clear();
    }
}

/// Wakes each of `waiting`.
pub(super) fn wake(waiting: Vec<oneshot::Sender<()>>) {
    for sender in waiting {
        let _ = sender.send(());
    }
}

#[cfg(test)]
mod tests {
    use super::{super::session_cache::SessionCache, OpenSession, wake};

    #[test]
    fn a_wait_for_the_next_session_outlasts_forgetting_the_open_one() {
        let mut cache = SessionCache::new();
        let (first, _) = cache.get_or_insert_with(|_| "session");
        let mut open = OpenSession::new();
        wake(open.open(first.generation));
        let mut opened = open.wait_opened();

        open.forget();
        assert_eq!(open.generation(), None);
        cache.clear();
        let (next, _) = cache.get_or_insert_with(|_| "session");
        wake(open.open(next.generation));

        assert_eq!(opened.try_recv(), Ok(Some(())));
        assert_eq!(open.generation(), Some(next.generation));
    }

    #[test]
    fn only_the_open_session_closing_wakes_who_waits_for_it_to_close() {
        let mut cache = SessionCache::new();
        let (earlier, _) = cache.get_or_insert_with(|_| "session");
        cache.clear();
        let (current, _) = cache.get_or_insert_with(|_| "session");
        let mut open = OpenSession::new();
        assert!(open.wait_closed().is_none(), "no session is open to close");
        wake(open.open(current.generation));
        let mut closed = open.wait_closed().unwrap();

        wake(open.close(earlier.generation));
        assert_eq!(closed.try_recv(), Ok(None));

        wake(open.close(current.generation));
        assert_eq!(closed.try_recv(), Ok(Some(())));
    }
}
