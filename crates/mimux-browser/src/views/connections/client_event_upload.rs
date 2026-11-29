//! Sends the page's client events to the box the app calls while it recognizes this device, and
//! records what the page sees from here: hides and returns, moves to another box, boxes that say
//! they go down, and the service worker's fallbacks to its held shell.

use std::{cell::Cell, rc::Rc, time::Duration};

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{AbortHandle, Abortable, select},
};
use leptos::{prelude::*, task::spawn_local};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    MachineName,
    connections::{
        ConnectionOrigin,
        client_event::{ClientEventKind, GatewayMoveCause},
    },
};
use mimux_transport::Millis;
use tonic::Code;

use super::{
    authentication_gate::ConnectionSession, connection_status::AuthenticationState,
    gateway::Gateway, gateway_monitor::GatewayReachabilityStatus,
};
use crate::shared::{
    app_shell, client_events,
    foreground::{ForegroundContext, ForegroundEvent, now_ms},
    streaming::going_down::going_down_notices,
};

/// Lets a burst of events gather into one report.
const UPLOAD_GATHER_MS: Millis = 3_000;
const UPLOAD_RETRY_MS_MIN: u32 = 5_000;
const UPLOAD_RETRY_MS_MAX: u32 = 300_000;

/// Follows what the client event log records from here and sends it while this device is paired,
/// for as long as the calling owner lives.
pub(crate) fn follow_client_events() {
    let session = expect_context::<ConnectionSession>();
    let client = expect_context::<MimuxClient>();
    let gateway = expect_context::<Gateway>();
    let foreground = expect_context::<ForegroundContext>();
    follow_gateway(gateway, use_context::<GatewayReachabilityStatus>());
    let hidden_at = Rc::new(Cell::new(None::<Millis>));
    let visibility = foreground.subscribe(move |event| match event {
        ForegroundEvent::Hidden => {
            hidden_at.set(Some(now_ms()));
            client_events::record(ClientEventKind::PageHidden);
            client_events::persist_now();
            client_events::request_flush();
        }
        ForegroundEvent::Resumed => {
            if let Some(hidden_at) = hidden_at.take() {
                client_events::record(ClientEventKind::PageShown {
                    hidden_for: Duration::from_millis(now_ms().saturating_sub(hidden_at)),
                });
            }
        }
    });
    let paired = Memo::new(move |_| session.state.get() == AuthenticationState::Paired);
    Effect::new(move || {
        if paired.get() {
            client_events::request_flush();
        }
    });
    let mut notices = going_down_notices();
    let (abort, registration) = AbortHandle::new_pair();
    spawn_local(
        Abortable::new(
            async move {
                let _visibility = visibility;
                let record_notices = async {
                    while let Some(notice) = notices.next().await {
                        client_events::record_concerning(
                            notice.gateway.name().cloned(),
                            ClientEventKind::BoxGoingDown { down: notice.down },
                        );
                    }
                };
                let record_fallbacks = async {
                    for (occurred_at, cause) in app_shell::take_shell_fallbacks().await {
                        client_events::record_service_worker_fallback(occurred_at, cause);
                    }
                };
                futures_util::join!(record_notices, record_fallbacks, upload(client, paired));
            },
            registration,
        )
        .map(|_| ()),
    );
    on_cleanup(move || abort.abort());
}

/// Notes the box the app calls for later events, and records each move to another box with its
/// cause: the app left one that stopped answering, or chose another.
fn follow_gateway(gateway: Gateway, reachability: Option<GatewayReachabilityStatus>) {
    Effect::new(
        move |previous: Option<(ConnectionOrigin, Option<MachineName>)>| {
            let origin = gateway.origin();
            let machine = gateway.machine().name().cloned();
            client_events::note_gateway(machine.clone());
            if let Some((previous_origin, previous_machine)) = previous
                && previous_origin != origin
            {
                let left_unanswered = reachability
                    .and_then(|reachability| reachability.left.try_get_untracked())
                    .flatten()
                    .is_some();
                client_events::record(ClientEventKind::GatewayMoved {
                    from: previous_machine,
                    cause: if left_unanswered {
                        GatewayMoveCause::Unreachable
                    } else {
                        GatewayMoveCause::Chosen
                    },
                });
            }
            (origin, machine)
        },
    );
}

/// Sends one report at a time while this device is paired: a few seconds after an event arrives,
/// or at once when asked, and again after growing waits when a report does not arrive. A report
/// the box refuses as invalid is dropped, since sending it again cannot succeed.
async fn upload(client: MimuxClient, paired: Memo<bool>) {
    let mut changes = client_events::changes();
    let mut retry_ms = UPLOAD_RETRY_MS_MIN;
    loop {
        while !(client_events::has_unsent() && paired.try_get_untracked() == Some(true)) {
            if changes.next().await.is_none() {
                return;
            }
        }
        let gather_until = now_ms().saturating_add(UPLOAD_GATHER_MS);
        while !client_events::take_flush_request() {
            let left = gather_until.saturating_sub(now_ms());
            if left == 0 {
                break;
            }
            let wait =
                gloo_timers::future::TimeoutFuture::new(u32::try_from(left).unwrap_or(u32::MAX));
            let _ = select(wait, changes.next()).await;
        }
        let Some(report) = client_events::take_report() else {
            continue;
        };
        match client
            .connections()
            .report_client_events(request(report))
            .await
        {
            Ok(_) => {
                client_events::forget_sent();
                retry_ms = UPLOAD_RETRY_MS_MIN;
            }
            Err(status) if matches!(status.code(), Code::InvalidArgument | Code::OutOfRange) => {
                // The console only: logging through the client event log would report again.
                web_sys::console::warn_1(
                    &format!("the box refused client events: {status}").into(),
                );
                client_events::forget_sent();
            }
            Err(status) => {
                web_sys::console::warn_1(
                    &format!("reporting client events failed: {status}").into(),
                );
                client_events::keep_sent();
                gloo_timers::future::TimeoutFuture::new(retry_ms).await;
                retry_ms = retry_ms.saturating_mul(2).min(UPLOAD_RETRY_MS_MAX);
            }
        }
    }
}
