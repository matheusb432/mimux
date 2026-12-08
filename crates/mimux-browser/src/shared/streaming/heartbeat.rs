//! Follows the heartbeat of the open stream session on a stream of its own, as
//! [`ConnectionHeartbeat`] decides, and retires the session once it stops answering, which ends
//! every stream on it and has the gateway monitor check the box at once.

use std::cell::{Cell, RefCell};

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{Either, select},
};
use mimux_transport::{
    client::ConnectionDeadline,
    heartbeat::{ConnectionHeartbeat, HeartbeatEffect, HeartbeatNonce},
    round_trip::RoundTripEstimate,
};
use mimux_wire::pb;
use prost::Message as _;

use super::{BrowserStream, SessionGeneration, StreamSender, StreamSession, forget_session};
use crate::shared::foreground::now_ms;

/// What the page reported about its visibility, which the heartbeat of the open session follows.
#[derive(Clone, Copy)]
struct PageVisibility {
    visible: bool,
    /// Counts the page's returns, so a hide and return between two reads still asks at once.
    returns: u64,
}

thread_local! {
    static PAGE: Cell<Option<PageVisibility>> = const { Cell::new(None) };
    /// Wakes the heartbeat of the open session after the page reported a change.
    static WAKE: RefCell<Option<futures_channel::mpsc::Sender<()>>> = const { RefCell::new(None) };
    /// What earlier sessions measured, since a session follows another over the same link.
    static ROUND_TRIP: Cell<RoundTripEstimate> = Cell::new(RoundTripEstimate::default());
}

fn page() -> PageVisibility {
    PAGE.get().unwrap_or_else(|| PageVisibility {
        visible: web_sys::window()
            .and_then(|window| window.document())
            .is_some_and(|document| !document.hidden()),
        returns: 0,
    })
}

fn report(change: impl FnOnce(PageVisibility) -> PageVisibility) {
    PAGE.set(Some(change(page())));
    WAKE.with(|wake| {
        if let Some(wake) = wake.borrow_mut().as_mut() {
            // A full channel already holds a wake, which reads the latest visibility.
            let _ = wake.try_send(());
        }
    });
}

pub(super) fn page_hidden() {
    report(|page| PageVisibility {
        visible: false,
        ..page
    });
}

pub(super) fn page_shown() {
    report(|page| PageVisibility {
        visible: true,
        returns: page.returns.wrapping_add(1),
    });
}

/// Follows `session`'s heartbeat until the session closes or stops answering.
pub(super) async fn follow(session: StreamSession) {
    let generation = session.generation;
    let Ok(stream) = BrowserStream::open_on(
        &session,
        pb::stream_open::Request::ConnectionHeartbeat(pb::ConnectionHeartbeatRequest {}),
    )
    .await
    else {
        return;
    };
    let (wake, mut woken) = futures_channel::mpsc::channel(1);
    WAKE.with(|slot| *slot.borrow_mut() = Some(wake));
    let mut seen = page();
    let mut heartbeat = ConnectionHeartbeat::new(seen.visible, now_ms(), ROUND_TRIP.get());
    let sender = stream.sender.clone();
    // A pending read keeps its chunk across loop turns, so an echo is never dropped.
    let echoes = futures_util::stream::unfold(stream, |mut stream| async move {
        let next = stream.next().await;
        Some((next, stream))
    });
    let mut echoes = std::pin::pin!(echoes);
    loop {
        let Some(deadline) = apply_effects(&mut heartbeat, &sender, generation) else {
            return;
        };
        let timer = match deadline {
            ConnectionDeadline::At(at) => gloo_timers::future::TimeoutFuture::new(
                u32::try_from(at.saturating_sub(now_ms())).unwrap_or(u32::MAX),
            )
            .left_future(),
            ConnectionDeadline::Inactive => std::future::pending().right_future(),
        };
        let event = select(echoes.next(), select(timer, woken.next())).await;
        match event {
            Either::Left((Some(Ok(Some(frame))), _)) => {
                let Ok(echo) = pb::ConnectionHeartbeat::decode(frame) else {
                    return;
                };
                heartbeat.echo_received(HeartbeatNonce::from_wire(echo.nonce), now_ms());
            }
            // A newer session's heartbeat took the wake, so this session is no longer the open one.
            Either::Left(_) | Either::Right((Either::Right((None, _)), _)) => return,
            Either::Right((Either::Left(((), _)), _)) => heartbeat.tick(now_ms()),
            Either::Right((Either::Right((Some(()), _)), _)) => {
                let current = page();
                if current.returns != seen.returns {
                    heartbeat.page_shown(now_ms());
                } else if !current.visible {
                    heartbeat.page_hidden();
                }
                seen = current;
            }
        }
        ROUND_TRIP.set(heartbeat.round_trip());
    }
}

/// Sends the pings `heartbeat` asks for and returns its next deadline, or `None` once the session
/// stopped answering or its stream closed.
fn apply_effects(
    heartbeat: &mut ConnectionHeartbeat,
    sender: &StreamSender,
    generation: SessionGeneration,
) -> Option<ConnectionDeadline> {
    loop {
        match heartbeat.poll_effect() {
            HeartbeatEffect::SendPing(nonce) => {
                let ping = pb::ConnectionHeartbeat {
                    nonce: nonce.to_wire(),
                };
                sender.send(&ping.encode_to_vec()).ok()?;
            }
            HeartbeatEffect::Lost => {
                stopped_answering(generation);
                return None;
            }
            HeartbeatEffect::Deadline(deadline) => return Some(deadline),
        }
    }
}

fn stopped_answering(generation: SessionGeneration) {
    web_sys::console::warn_1(
        &"The stream connection stopped answering its heartbeat, so it is replaced.".into(),
    );
    crate::shared::client_events::record_session_unresponsive(
        generation,
        mimux_models::connections::client_event::SessionUnresponsiveCause::Heartbeat,
    );
    forget_session(generation);
}
