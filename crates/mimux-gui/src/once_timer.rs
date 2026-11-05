//! A one-shot main-loop timer that is safe to restart or cancel at any moment. A bare
//! [`glib::SourceId`] is not: removing a source that already fired makes glib panic.

use std::{cell::Cell, rc::Rc, time::Duration};

use gtk4::glib;

/// Holds at most one pending timer, and cancels it when dropped.
#[derive(Default)]
pub(crate) struct OnceTimer {
    /// Empty once the timer fires, so nothing can remove the spent source.
    pending: Rc<Cell<Option<glib::SourceId>>>,
}

impl OnceTimer {
    /// Runs `fired` after `duration`, replacing any timer still pending.
    pub(crate) fn start(&self, duration: Duration, fired: impl FnOnce() + 'static) {
        self.cancel();
        let pending = Rc::clone(&self.pending);
        self.pending
            .set(Some(glib::timeout_add_local_once(duration, move || {
                pending.set(None);
                fired();
            })));
    }

    pub(crate) fn cancel(&self) {
        if let Some(source) = self.pending.take() {
            source.remove();
        }
    }
}

impl Drop for OnceTimer {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITERATIONS_MAX: usize = 1000;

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

    fn counter() -> (Rc<Cell<u32>>, impl FnOnce() + 'static) {
        let count: Rc<Cell<u32>> = Rc::default();
        let counted = Rc::clone(&count);
        (count, move || counted.set(counted.get() + 1))
    }

    #[test]
    fn a_fired_timer_can_be_cancelled_restarted_and_dropped() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let timer = OnceTimer::default();
        let (first, fired) = counter();
        timer.start(Duration::from_millis(1), fired);
        run_until(&context, || first.get() == 1);

        timer.cancel();
        let (second, fired) = counter();
        timer.start(Duration::from_millis(1), fired);
        run_until(&context, || second.get() == 1);

        drop(timer);
        assert_eq!((first.get(), second.get()), (1, 1));
    }

    #[test]
    fn starting_again_replaces_a_pending_timer() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let timer = OnceTimer::default();
        let (replaced, fired) = counter();
        timer.start(Duration::from_millis(1), fired);
        let (kept, fired) = counter();
        timer.start(Duration::from_millis(5), fired);
        run_until(&context, || kept.get() == 1);
        assert_eq!(replaced.get(), 0);
    }

    #[test]
    fn dropping_a_pending_timer_cancels_it() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let timer = OnceTimer::default();
        let (dropped, fired) = counter();
        timer.start(Duration::from_millis(1), fired);
        drop(timer);
        let later = OnceTimer::default();
        let (kept, fired) = counter();
        later.start(Duration::from_millis(5), fired);
        run_until(&context, || kept.get() == 1);
        assert_eq!(dropped.get(), 0);
    }
}
