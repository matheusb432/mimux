//! Keeps streams from opening while the access they would ride on is about to be replaced.

use std::cell::RefCell;

use futures_channel::oneshot;
use futures_util::{FutureExt as _, future::Shared};

thread_local! {
    static HELD: RefCell<Option<Shared<oneshot::Receiver<()>>>> = const { RefCell::new(None) };
}

/// Holds every stream not yet open until it is dropped. One owner holds streams at a time.
pub(crate) struct StreamHold {
    /// Wakes the held streams when dropped, after [`Drop`] cleared the hold.
    _release: oneshot::Sender<()>,
}

pub(crate) fn hold_streams() -> StreamHold {
    let (release, held) = oneshot::channel();
    HELD.set(Some(held.shared()));
    StreamHold { _release: release }
}

impl Drop for StreamHold {
    fn drop(&mut self) {
        HELD.set(None);
    }
}

/// Resolves once streams may open; absent while nothing holds them.
pub(crate) fn held_streams_released() -> Option<impl Future<Output = ()> + use<>> {
    let held = HELD.with_borrow(Clone::clone)?;
    Some(held.map(|_| ()))
}

#[cfg(test)]
mod tests {
    use futures_util::FutureExt as _;

    use super::{held_streams_released, hold_streams};

    #[test]
    fn streams_wait_until_their_hold_ends_and_open_at_once_without_one() {
        assert!(held_streams_released().is_none());

        let hold = hold_streams();
        let mut first = held_streams_released().unwrap();
        let mut second = held_streams_released().unwrap();
        assert_eq!((&mut first).now_or_never(), None);

        drop(hold);
        assert_eq!((&mut first).now_or_never(), Some(()));
        assert_eq!((&mut second).now_or_never(), Some(()));
        assert!(held_streams_released().is_none());
    }
}
