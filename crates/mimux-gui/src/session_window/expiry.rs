//! Notices the window shows until they have shown long enough, such as a finished upload's
//! status or why a tab move failed.

use std::{cell::Cell, rc::Rc, time::Duration};

use crate::once_timer::OnceTimer;

/// Lets the notice the window shows expire once it has shown for its duration: showing the same
/// notice again keeps its timer, and another notice replaces it.
pub(super) struct Expiry<K> {
    timer: OnceTimer,
    expiring: Cell<Option<K>>,
    expired: Rc<dyn Fn(K)>,
}

impl<K: Copy + PartialEq + 'static> Expiry<K> {
    /// Calls `expired` with the notice's key once it expires.
    pub(super) fn new(expired: impl Fn(K) + 'static) -> Self {
        Self {
            timer: OnceTimer::default(),
            expiring: Cell::new(None),
            expired: Rc::new(expired),
        }
    }

    /// Lets the notice `key` names expire after `duration`, unless it already expires.
    pub(super) fn expire_after(&self, key: K, duration: Duration) {
        if self.expiring.replace(Some(key)) == Some(key) {
            return;
        }
        let expired = Rc::clone(&self.expired);
        self.timer.start(duration, move || expired(key));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gtk4::glib;

    use super::*;

    const ITERATIONS_MAX: usize = 1000;
    const DURATION_TEST: Duration = Duration::from_millis(2);

    /// Runs the main loop until `done`, within a bound so a timer that never fires fails the test.
    fn run_until(context: &glib::MainContext, done: impl Fn() -> bool) {
        for _ in 0..ITERATIONS_MAX {
            if done() {
                return;
            }
            context.iteration(true);
        }
        assert!(done(), "the main loop ran out of iterations");
    }

    /// Runs the main loop for `duration`.
    fn run_for(context: &glib::MainContext, duration: Duration) {
        let elapsed = Rc::new(Cell::new(false));
        let set = Rc::clone(&elapsed);
        glib::timeout_add_local_once(duration, move || set.set(true));
        run_until(context, || elapsed.get());
    }

    fn expiry() -> (Expiry<u8>, Rc<RefCell<Vec<u8>>>) {
        let expired: Rc<RefCell<Vec<u8>>> = Rc::default();
        let recorded = Rc::clone(&expired);
        (
            Expiry::new(move |key| recorded.borrow_mut().push(key)),
            expired,
        )
    }

    #[test]
    fn a_notice_shown_again_keeps_its_timer_and_expires_once() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (expiry, expired) = expiry();
        expiry.expire_after(1, DURATION_TEST);
        expiry.expire_after(1, Duration::from_secs(60));
        run_until(&context, || !expired.borrow().is_empty());
        expiry.expire_after(1, DURATION_TEST);
        run_for(&context, DURATION_TEST * 4);
        assert_eq!(*expired.borrow(), [1]);
    }

    #[test]
    fn another_notice_replaces_the_one_that_was_expiring() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (expiry, expired) = expiry();
        expiry.expire_after(1, DURATION_TEST);
        expiry.expire_after(2, DURATION_TEST * 2);
        run_until(&context, || !expired.borrow().is_empty());
        run_for(&context, DURATION_TEST * 4);
        assert_eq!(*expired.borrow(), [2]);
    }
}
