//! Lists the boxes this app can call, each serving the same workspace, with what the app last
//! learned about whether each answers.

use leptos::prelude::*;

use super::{
    authentication_gate::ConnectionSession,
    gateway::Gateway,
    gateway_monitor::GatewayReachabilityStatus,
    wake_relay::HomePhoneLink,
    workspace_boxes_list::{WorkspaceBoxList, WorkspaceBoxRow},
};
use crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext;

/// Lists the known boxes, checking every one when it opens and on request, moves the app to one
/// the user picks, and opens the computer list for the server's hosts and the phone's computers.
#[component]
pub(super) fn WorkspaceBoxesCard() -> impl IntoView {
    let gateway = expect_context::<Gateway>();
    let session = expect_context::<ConnectionSession>();
    let reachability = expect_context::<GatewayReachabilityStatus>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let show_computers = Signal::derive(move || {
        gateway.wake_relay().is_some()
            || (session.state.get() == super::connection_status::AuthenticationState::Paired
                && !available.remote_hosts().is_empty())
    });
    reachability.check_every_box();
    let rows = Signal::derive(move || {
        let in_use = gateway.origin();
        reachability.boxes.with(|boxes| {
            gateway
                .boxes()
                .iter()
                .map(|known| WorkspaceBoxRow {
                    reachability: boxes.get(&known.origin).copied().unwrap_or_default(),
                    in_use: known.origin == in_use,
                    known: known.clone(),
                })
                .collect::<Vec<_>>()
        })
    });
    view! {
        <WorkspaceBoxList
            rows
            version_mismatch=session.version_mismatch
            on_check=Callback::new(move |()| reachability.check_every_box())
            on_use=Callback::new(move |origin| reachability.use_box(origin))
        >
            <HomePhoneLink shown=show_computers />
        </WorkspaceBoxList>
    }
}
