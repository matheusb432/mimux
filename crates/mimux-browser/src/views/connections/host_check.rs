//! Availability checks for a workspace computer, a terminal or a remote SSH host.

use std::time::Duration;

use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::{MimuxClient, request};
use mimux_i18n::use_i18n;
use mimux_models::{RemoteHost, RemoteHostListing};
use mimux_wire::pb::RefreshRemoteHostsRequest;

use crate::{
    shared::{
        error::log_error,
        grpc::RequestError,
        ui::button::{Button, ButtonSize, ButtonVariant},
    },
    views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
};

// RefreshRemoteHosts acknowledges the request. Allow a listing attempt before reading the feed.
const HOST_CHECK_WAIT: Duration = Duration::from_secs(10);

#[component]
pub(crate) fn CheckAgain(
    checking: Signal<bool>,
    test_id: &'static str,
    on_click: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Button
            variant=ButtonVariant::Secondary
            size=ButtonSize::Compact
            test_id
            loading=checking
            on_click
        >
            {move || t_string!(i18n, connections.check_again)}
        </Button>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckState {
    Idle,
    Checking,
    ReadListing,
    Failed,
}

/// Mount for the lifetime of one host row or open sheet. Closing it retires the pending result.
#[component]
pub(crate) fn RemoteHostCheck(host: RemoteHost, test_id: &'static str) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let state = RwSignal::new(CheckState::Idle);
    let checking = Signal::derive(move || state.get() == CheckState::Checking);
    let status = move || {
        let locale = i18n.get_locale();
        let name: &str = host.as_ref();
        match state.get() {
            CheckState::Idle => None,
            CheckState::Checking => Some(td_string!(locale, host_away.checking).to_owned()),
            CheckState::Failed => Some(td_string!(locale, host_away.check_failed, host = name)),
            CheckState::ReadListing => {
                let listed = available
                    .remote_hosts()
                    .into_iter()
                    .find(|listed| listed.host == host)?;
                Some(match listed.listing {
                    RemoteHostListing::Running(_) => {
                        td_string!(locale, host_away.check_available, host = name)
                    }
                    RemoteHostListing::Unreachable { .. } => {
                        td_string!(locale, host_away.check_still_away, host = name)
                    }
                    RemoteHostListing::Pending => {
                        td_string!(locale, host_away.check_failed, host = name)
                    }
                })
            }
        }
    };
    let check = Callback::new(move |()| {
        if checking.get_untracked() {
            return;
        }
        state.set(CheckState::Checking);
        let client = client.clone();
        spawn_local(async move {
            if let Err(error) = client
                .terminal_sessions()
                .refresh_remote_hosts(request(RefreshRemoteHostsRequest {}))
                .await
            {
                log_error("checking remote hosts failed", RequestError::from(error));
                state.try_set(CheckState::Failed);
                return;
            }
            TimeoutFuture::new(u32::try_from(HOST_CHECK_WAIT.as_millis()).unwrap_or(u32::MAX))
                .await;
            state.try_set(CheckState::ReadListing);
        });
    });
    view! {
        <div class="remote-host-check">
            <p class="remote-host-check-status" role="status">
                {status}
            </p>
            <CheckAgain checking test_id on_click=check />
        </div>
    }
}
