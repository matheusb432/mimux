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

/// Lists the known boxes, checking every one when it opens and on request, moves the app to one
/// the user picks, and opens the home phone screen whenever the app keeps a wake relay.
#[component]
pub(super) fn WorkspaceBoxesCard() -> impl IntoView {
    let gateway = expect_context::<Gateway>();
    let session = expect_context::<ConnectionSession>();
    let reachability = expect_context::<GatewayReachabilityStatus>();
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
            <HomePhoneLink shown=Signal::derive(move || gateway.wake_relay().is_some()) />
        </WorkspaceBoxList>
    }
}
