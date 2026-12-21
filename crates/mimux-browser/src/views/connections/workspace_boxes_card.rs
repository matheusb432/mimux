//! Lists the boxes this app can call, each serving the same workspace, with what the app last
//! learned about whether each answers.

use leptos::prelude::*;

use super::{
    authentication_gate::ConnectionSession,
    connection_status::AuthenticationState,
    gateway::Gateway,
    gateway_monitor::GatewayReachabilityStatus,
    wake_relay::HomePhoneLink,
    workspace_boxes_list::{WorkspaceBoxList, WorkspaceBoxRow},
};
use crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext;

/// Whether listing the known boxes helps: an unpaired device has a computer to pair with first, and
/// a single box offers nothing to move to unless the computer list opens from it.
const fn lists_boxes(
    authentication: AuthenticationState,
    boxes_count: usize,
    computer_list_offered: bool,
) -> bool {
    !matches!(authentication, AuthenticationState::Unpaired)
        && (boxes_count > 1 || computer_list_offered)
}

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
            || (session.state.get() == AuthenticationState::Paired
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
    let shown = Memo::new(move |_| {
        lists_boxes(
            session.state.get(),
            rows.with(Vec::len),
            show_computers.get(),
        )
    });
    view! {
        <Show when=move || shown.get()>
            <WorkspaceBoxList
                rows
                version_mismatch=session.version_mismatch
                on_check=Callback::new(move |()| reachability.check_every_box())
                on_use=Callback::new(move |origin| reachability.use_box(origin))
            >
                <HomePhoneLink shown=show_computers />
            </WorkspaceBoxList>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::{AuthenticationState, lists_boxes};

    #[test]
    fn the_computers_wait_for_a_pairing_and_somewhere_to_move() {
        use AuthenticationState::{Disconnected, Paired, Unpaired};

        assert!(!lists_boxes(Unpaired, 2, true));
        assert!(!lists_boxes(Paired, 1, false));
        assert!(lists_boxes(Paired, 2, false));
        assert!(lists_boxes(Disconnected, 2, false));
        assert!(lists_boxes(Disconnected, 1, true));
    }
}
