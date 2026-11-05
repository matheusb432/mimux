//! Chooses the computer a launching app calls before mounting the application, when several are
//! paired, so an unreachable preferred computer costs one check instead of a manual switch.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    computer_choice::choose_answering_computer,
    computer_failover::LAUNCH_FIRST_COMPUTER_GRACE_MS,
    computers::{ComputerSelection, computer_name},
};
use crate::shared::ui::status_state::StatusState;

/// Avoids flashing launch progress when the first computer answers promptly.
const LAUNCH_STATUS_DELAY_MS: u32 = 400;

/// What the launch check showed about the chosen computer.
#[derive(Clone, Debug, Default)]
pub(crate) struct LaunchReachability {
    /// No paired computer answered, so the app starts disconnected on its first computer.
    pub(super) unanswered: bool,
    /// The chosen computer's answer, which the authentication gate uses as its first check.
    pub(super) authentication: Option<mimux_wire::pb::GetConnectionAuthenticationResponse>,
}

/// Renders `shell` with the computer the app calls, checking the paired computers first when
/// there are several.
#[component]
pub(crate) fn ComputerLaunchGate(
    selection: ComputerSelection,
    shell: Callback<(ComputerSelection, LaunchReachability), AnyView>,
) -> impl IntoView {
    if !selection.chooses_at_launch() {
        return shell.run((selection, LaunchReachability::default()));
    }
    let i18n = use_i18n();
    let chosen = RwSignal::new(None::<(ComputerSelection, LaunchReachability)>);
    let first_silent = RwSignal::new(false);
    let status_visible = RwSignal::new(false);
    let first_name = computer_name(&selection.selected).to_owned();
    spawn_local(async move {
        let candidates = selection.candidates();
        let computer =
            choose_answering_computer(candidates, LAUNCH_FIRST_COMPUTER_GRACE_MS, move || {
                first_silent.try_set(true);
            })
            .await;
        let reachability = LaunchReachability {
            unanswered: !computer.answered,
            authentication: computer.authentication,
        };
        chosen.try_set(Some((
            selection.use_computer(&computer.origin),
            reachability,
        )));
    });
    spawn_local(async move {
        gloo_timers::future::TimeoutFuture::new(LAUNCH_STATUS_DELAY_MS).await;
        status_visible.try_set(true);
    });
    let message = Signal::derive(move || {
        let computer = first_name.as_str();
        if first_silent.get() {
            t_string!(i18n, connections.launch_trying_others, computer = computer)
        } else {
            t_string!(i18n, connections.launch_connecting, computer = computer)
        }
    });
    view! {
        {move || match chosen.get() {
            Some(launch) => shell.run(launch),
            None => {
                view! {
                    <main
                        id="app"
                        data-testid=test_ids::APPLICATION_ROOT.value()
                        data-computer-launch="choosing"
                        aria-busy="true"
                    >
                        <Show when=move || {
                            status_visible.get()
                        }>{move || view! { <StatusState message=message.get() /> }}</Show>
                    </main>
                }
                    .into_any()
            }
        }}
    }
    .into_any()
}
