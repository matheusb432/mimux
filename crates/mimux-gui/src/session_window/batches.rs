//! The window applies what reaches it through channels, desktop commands and terminal notices, in
//! bounded batches with one redraw each, and yields to the main loop between batches.
//!
//! Tokio's cooperative budget does not bound a future that glib's executor polls, so a receive
//! from a channel that keeps filling stays ready, and without yielding the loop would hold the
//! main loop for as long as the flood lasts: the window would neither draw nor take the key that
//! stops it, such as for a program that rings the bell without end.

use std::{
    ops::ControlFlow,
    panic::{AssertUnwindSafe, catch_unwind},
    time::Duration,
};

use gtk4::glib;

/// What one batch holds at most, so each redraw follows a bounded amount of work.
pub(super) const BATCH_MAX: usize = 32;

/// The longest the loop leaves the main loop to itself between batches.
const BATCH_PAUSE_MAX: Duration = Duration::from_millis(1);

/// Hands each batch `receive` moves into its buffer, at most `BATCH_MAX` items, to `apply`,
/// yielding to the main loop between batches, until `receive` moves nothing or `apply` breaks.
pub(super) async fn follow_in_batches<T>(
    mut receive: impl AsyncFnMut(&mut Vec<T>, usize) -> usize,
    mut apply: impl FnMut(std::vec::Drain<'_, T>) -> ControlFlow<()>,
) {
    let mut batch = Vec::with_capacity(BATCH_MAX);
    while receive(&mut batch, BATCH_MAX).await > 0 {
        if apply(batch.drain(..)).is_break() {
            return;
        }
        yield_to_main_loop().await;
    }
}

/// Lets the main loop first run what waits, such as input and drawing: until an idle-priority
/// source runs, which happens once nothing of higher priority waits, or for [`BATCH_PAUSE_MAX`],
/// since that source starves while redraws run back to back, as they do under an animating shader
/// on a slow renderer.
async fn yield_to_main_loop() {
    let idle = glib::timeout_future_with_priority(glib::Priority::DEFAULT_IDLE, Duration::ZERO);
    let pause = glib::timeout_future(BATCH_PAUSE_MAX);
    futures_util::future::select(idle, pause).await;
}

/// Runs `apply`, reporting a panic rather than letting it end the loop that runs it, and every
/// update the window gets through that loop with it.
pub(super) fn apply_unless_panicking(updates: &str, apply: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(apply)).is_err() {
        eprintln!("applying {updates} panicked; the window keeps following them");
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use tokio::sync::mpsc;

    use super::*;

    const ITERATIONS_MAX: usize = 1000;
    const FLOOD: usize = 1000;

    /// Runs the main loop until `done`, within a bound so a loop that never ends fails the test.
    fn run_until(context: &glib::MainContext, done: impl Fn() -> bool) {
        for _ in 0..ITERATIONS_MAX {
            if done() {
                return;
            }
            context.iteration(true);
        }
        assert!(done(), "the main loop ran out of iterations");
    }

    #[test]
    fn a_flood_reaches_apply_in_order_in_bounded_batches_with_idle_time_between_them() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (sender, mut receiver) = mpsc::channel(FLOOD);
        for item in 0..FLOOD {
            sender.try_send(item).unwrap();
        }
        drop(sender);
        let applied: Rc<RefCell<Vec<usize>>> = Rc::default();
        let batch_sizes: Rc<RefCell<Vec<usize>>> = Rc::default();
        let ended = Rc::new(Cell::new(false));
        context.spawn_local(glib::clone!(
            #[strong]
            applied,
            #[strong]
            batch_sizes,
            #[strong]
            ended,
            async move {
                follow_in_batches(
                    async move |batch, limit| receiver.recv_many(batch, limit).await,
                    |batch| {
                        let mut applied = applied.borrow_mut();
                        let before = applied.len();
                        applied.extend(batch);
                        batch_sizes.borrow_mut().push(applied.len() - before);
                        ControlFlow::Continue(())
                    },
                )
                .await;
                ended.set(true);
            }
        ));
        let applied_when_idle: Rc<Cell<Option<usize>>> = Rc::default();
        glib::idle_add_local_once(glib::clone!(
            #[strong]
            applied,
            #[strong]
            applied_when_idle,
            move || applied_when_idle.set(Some(applied.borrow().len()))
        ));

        run_until(&context, || ended.get());

        assert!(
            applied_when_idle
                .get()
                .is_some_and(|applied| applied < FLOOD),
            "no idle source ran before all {FLOOD} items were applied"
        );
        assert_eq!(*applied.borrow(), (0..FLOOD).collect::<Vec<_>>());
        assert!(batch_sizes.borrow().iter().all(|size| *size <= BATCH_MAX));
    }

    #[test]
    fn breaking_ends_the_loop_and_drops_the_receiver_with_items_still_waiting() {
        let context = glib::MainContext::default();
        let _owner = context.acquire().unwrap();
        let (sender, mut receiver) = mpsc::channel(FLOOD);
        for item in 0..FLOOD {
            sender.try_send(item).unwrap();
        }
        let batches = Rc::new(Cell::new(0));
        let ended = Rc::new(Cell::new(false));
        context.spawn_local(glib::clone!(
            #[strong]
            batches,
            #[strong]
            ended,
            async move {
                follow_in_batches(
                    async move |batch, limit| receiver.recv_many(batch, limit).await,
                    |_| {
                        batches.set(batches.get() + 1);
                        ControlFlow::Break(())
                    },
                )
                .await;
                ended.set(true);
            }
        ));

        run_until(&context, || ended.get());

        assert_eq!(batches.get(), 1);
        assert!(sender.is_closed());
    }
}
