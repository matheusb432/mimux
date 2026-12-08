//! Follows one feed's stream while the page is visible: each change of the page's visibility,
//! foreground generation, or the feed's selection replaces the stream, which reopens with backoff
//! and stops when its owner unmounts.

use std::{error::Error, fmt, rc::Rc};

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::GatewayMachine;
use mimux_wire::pb::stream_open;
use tonic::{Code, Status};

use super::{FeedUpdate, StreamOpener, Updates, reconnect_backoff::ReconnectBackoff};
use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration, now_ms},
    grpc::RequestError,
    wire_contract::use_wire_contract_check,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;

/// One feed's handling of its stream, which [`follow_while_visible`] opens, reopens, and stops.
pub(crate) trait VisibleFeed: 'static {
    type Message: prost::Message + Default + 'static;
    /// Names the stream in warnings, such as `"agents"`.
    const NAME: &'static str;
    /// The longest wait before reopening the stream.
    const RECONNECT_DELAY_MAX_MS: u32;

    /// The request each opening sends, which may name what the feed holds.
    fn request(&mut self, client: &MimuxClient) -> stream_open::Request;

    /// Called once each stream opens, with the box that answered it.
    fn opened(&mut self, _gateway: &GatewayMachine) {}

    /// Applies one update from `gateway`; an error ends the stream and asks whether the server's
    /// wire contract changed.
    fn receive(
        &mut self,
        gateway: &GatewayMachine,
        update: FeedUpdate<Self::Message>,
    ) -> Result<(), UndecodableUpdate>;

    /// Called after each attempt, before the backoff delay.
    fn attempt_ended(&mut self, _end: StreamAttemptEnd) {}
}

/// How one attempt to follow the stream ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StreamAttemptEnd {
    OpeningFailed,
    /// The stream opened and then ended, failed, or carried an update the page cannot decode.
    Closed,
}

/// An update this page cannot decode, as from a server on another wire contract.
#[derive(Debug)]
pub(crate) struct UndecodableUpdate(Box<dyn Error + Send + Sync>);

impl UndecodableUpdate {
    pub(crate) fn new(error: impl Error + Send + Sync + 'static) -> Self {
        Self(Box::new(error))
    }
}

impl fmt::Display for UndecodableUpdate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Error for UndecodableUpdate {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.0.source()
    }
}

/// What changed when the stream is replaced, for the feed to adjust what it shows.
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct FollowChange<'a, K> {
    pub(crate) selection: &'a K,
    /// Whether the page is visible, so a new stream follows.
    pub(crate) visible: bool,
    /// Whether this is the feed's first stream since it mounted.
    pub(crate) first: bool,
    /// Whether the page's visibility or foreground generation changed, or this is the first run.
    pub(crate) foreground_changed: bool,
}

/// Follows the feed `start` builds while the calling owner lives and the page is visible.
pub(crate) fn follow_while_visible<F: VisibleFeed>(start: impl Fn() -> F + 'static) {
    follow_while_visible_with(|| (), |_| {}, move |()| start());
}

/// Follows the feed `start` builds for the tracked `selection`, replacing its stream whenever the
/// selection, the page's visibility, or its foreground generation changes; `changed` runs on
/// each change, after the earlier stream stops and before the next starts.
pub(crate) fn follow_while_visible_with<K, F>(
    selection: impl Fn() -> K + 'static,
    changed: impl Fn(FollowChange<'_, K>) + 'static,
    start: impl Fn(&K) -> F + 'static,
) where
    K: PartialEq + 'static,
    F: VisibleFeed,
{
    let client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let request_wire_contract_check = use_wire_contract_check();
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<(Option<ForegroundGeneration>, K)>| {
        let current = (
            foreground.is_visible().then(|| foreground.generation()),
            selection(),
        );
        let Some(change) = follow_change(previous.as_ref(), &current) else {
            return current;
        };
        abort_stream(abort_handle);
        let visible = change.visible;
        changed(change);
        if visible {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let follow = follow(
                client.clone(),
                start(&current.1),
                Rc::clone(&request_wire_contract_check),
            );
            spawn_local(async move {
                let _ = Abortable::new(follow, registration).await;
            });
        }
        current
    });
    on_cleanup(move || abort_stream(abort_handle));
}

/// The change from `previous` to `current`, each a foreground generation while the page is
/// visible and a selection; `None` while neither changed.
fn follow_change<'a, G: PartialEq, K: PartialEq>(
    previous: Option<&(Option<G>, K)>,
    current: &'a (Option<G>, K),
) -> Option<FollowChange<'a, K>> {
    if previous.is_some_and(|previous| previous == current) {
        return None;
    }
    Some(FollowChange {
        selection: &current.1,
        visible: current.0.is_some(),
        first: previous.is_none(),
        foreground_changed: previous.is_none_or(|previous| previous.0 != current.0),
    })
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

/// A stream fails with data loss when its frames or updates do not decode, which a server on
/// another wire contract causes.
fn signals_wire_contract_change(error: &Status) -> bool {
    error.code() == Code::DataLoss
}

/// Calls `request_wire_contract_check` when `error`, a stream's opening or reading error, says
/// the server may run another wire contract.
pub(crate) fn check_wire_contract_after(error: &Status, request_wire_contract_check: &dyn Fn()) {
    if signals_wire_contract_change(error) {
        request_wire_contract_check();
    }
}

async fn follow<F: VisibleFeed>(
    client: MimuxClient,
    mut feed: F,
    request_wire_contract_check: Rc<dyn Fn()>,
) {
    let mut backoff =
        ReconnectBackoff::new(STREAM_RECONNECT_DELAY_INITIAL_MS, F::RECONNECT_DELAY_MAX_MS);
    let opener = StreamOpener::new();
    loop {
        let request = feed.request(&client);
        let open_ms = match Updates::<F::Message>::open(client.clone(), opener, request).await {
            Ok(updates) => {
                let opened_at = now_ms();
                follow_updates(&mut feed, updates, request_wire_contract_check.as_ref()).await;
                feed.attempt_ended(StreamAttemptEnd::Closed);
                Some(now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                check_wire_contract_after(&error, request_wire_contract_check.as_ref());
                log_warning(
                    format!("opening {} stream failed", F::NAME),
                    RequestError::from(error),
                );
                feed.attempt_ended(StreamAttemptEnd::OpeningFailed);
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn follow_updates<F: VisibleFeed>(
    feed: &mut F,
    mut updates: Updates<F::Message>,
    request_wire_contract_check: &dyn Fn(),
) {
    let gateway = updates.gateway().clone();
    feed.opened(&gateway);
    loop {
        match updates.update().await {
            Ok(Some(update)) => {
                if let Err(error) = feed.receive(&gateway, update) {
                    request_wire_contract_check();
                    log_warning(format!("decoding {} failed", F::NAME), error);
                    return;
                }
            }
            Ok(None) => return,
            Err(error) => {
                check_wire_contract_after(&error, request_wire_contract_check);
                log_warning(
                    format!("{} stream failed", F::NAME),
                    RequestError::from(error),
                );
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_foreground_or_selection_replaces_the_stream() {
        let shown = (Some(1), "summary");
        assert_eq!(follow_change(Some(&shown), &shown), None);
        assert_eq!(
            follow_change(None, &shown),
            Some(FollowChange {
                selection: &"summary",
                visible: true,
                first: true,
                foreground_changed: true,
            })
        );
        let details = (Some(1), "details");
        assert_eq!(
            follow_change(Some(&shown), &details),
            Some(FollowChange {
                selection: &"details",
                visible: true,
                first: false,
                foreground_changed: false,
            })
        );
        let hidden = (None, "summary");
        assert_eq!(
            follow_change(Some(&shown), &hidden),
            Some(FollowChange {
                selection: &"summary",
                visible: false,
                first: false,
                foreground_changed: true,
            })
        );
        let reconnected = (Some(2), "summary");
        assert_eq!(
            follow_change(Some(&shown), &reconnected).map(|change| change.foreground_changed),
            Some(true)
        );
    }

    #[test]
    fn only_data_loss_asks_whether_the_wire_contract_changed() {
        assert!(signals_wire_contract_change(&Status::data_loss(
            "Invalid stream update."
        )));
        for status in [
            Status::unavailable("The WebTransport connection failed."),
            Status::deadline_exceeded("The WebTransport connection timed out."),
            Status::resource_exhausted("The stream receive buffer is full."),
        ] {
            assert!(!signals_wire_contract_change(&status));
        }
    }
}
