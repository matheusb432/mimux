//! The boxes this app can call as Connections lists them.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{RemoteHost, connections::ConnectionOrigin};

use super::{
    host_wake_action::HostWakeAction,
    version_notice::{VersionMismatch, VersionRemedy},
    workspace_boxes::{BoxReachability, WorkspaceBox},
};
use crate::shared::ui::{
    button::{Button, ButtonSize, ButtonVariant},
    card::Card,
    eyebrow::Eyebrow,
};

/// One box as Connections lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WorkspaceBoxRow {
    pub(crate) known: WorkspaceBox,
    pub(crate) reachability: BoxReachability,
    /// The app calls this box now.
    pub(crate) in_use: bool,
}

impl WorkspaceBoxRow {
    /// Whether the app can move to this box: it answers and recognizes the app, and the app calls
    /// another.
    pub(crate) fn can_use(&self) -> bool {
        !self.in_use && self.reachability == BoxReachability::Answering
    }
}

/// Lists `rows` with what the app last learned of each, checks them again on request, and moves
/// the app to a box that answers on request.
#[component]
pub(crate) fn WorkspaceBoxList(
    #[prop(into)] rows: Signal<Vec<WorkspaceBoxRow>>,
    /// How the box in use differs from this app, while it runs another version.
    #[prop(into)]
    version_mismatch: Signal<Option<VersionMismatch>>,
    on_check: Callback<()>,
    on_use: Callback<ConnectionOrigin>,
    /// What the list offers below checking the boxes again.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let i18n = use_i18n();
    let checking = Signal::derive(move || {
        rows.with(|rows| {
            rows.iter()
                .any(|row| row.reachability == BoxReachability::Checking)
        })
    });
    view! {
        <Eyebrow>{t_string!(i18n, connections.computers)}</Eyebrow>
        <Card>
            <div class="connection-section" data-testid="workspace-boxes">
                <p class="connection-description">{t_string!(i18n, connections.computers_hint)}</p>
                <For
                    each=move || rows.get()
                    key=|row| row.known.origin.clone()
                    children=move |row| {
                        let origin = row.known.origin.clone();
                        let current = Signal::derive(move || {
                            rows.with(|rows| {
                                rows.iter().find(|row| row.known.origin == origin).cloned()
                            })
                        });
                        view! {
                            <WorkspaceBoxEntry known=row.known current version_mismatch on_use />
                        }
                    }
                />
                <div class="connection-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        loading=checking
                        test_id="check-workspace-boxes"
                        on_click=on_check
                    >
                        {t_string!(i18n, connections.check_computers)}
                    </Button>
                </div>
                {children.map(|children| children())}
            </div>
        </Card>
    }
}

#[component]
fn WorkspaceBoxEntry(
    known: WorkspaceBox,
    current: Signal<Option<WorkspaceBoxRow>>,
    version_mismatch: Signal<Option<VersionMismatch>>,
    on_use: Callback<ConnectionOrigin>,
) -> impl IntoView {
    let i18n = use_i18n();
    let can_use = Signal::derive(move || {
        current.with(|row| row.as_ref().is_some_and(WorkspaceBoxRow::can_use))
    });
    let origin = known.origin.clone();
    let in_use =
        Signal::derive(move || current.with(|row| row.as_ref().is_some_and(|row| row.in_use)));
    let reachability = Signal::derive(move || {
        current.with(|row| row.as_ref().map_or_default(|row| row.reachability))
    });
    let state_label = move || {
        let state = match reachability.get() {
            BoxReachability::Unchecked => t_string!(i18n, connections.computer_unchecked),
            BoxReachability::Checking => t_string!(i18n, connections.computer_checking),
            BoxReachability::Answering => t_string!(i18n, connections.computer_answers),
            BoxReachability::Unpaired => t_string!(i18n, connections.computer_unpaired),
            BoxReachability::Locked => t_string!(i18n, connections.computer_locked),
            BoxReachability::Silent => t_string!(i18n, connections.computer_silent),
        };
        if in_use.get() {
            format!("{} · {state}", t_string!(i18n, connections.computer_in_use))
        } else {
            state.to_owned()
        }
    };
    view! {
        <div
            class="connection-device"
            data-computer=known.origin.as_str().to_owned()
            data-current=move || in_use.get().to_string()
        >
            <div class="connection-device-details">
                <p class="connection-heading">{known.name()}</p>
                <p
                    class="connection-box-state"
                    data-in-use=move || in_use.get().to_string()
                    data-reachability=move || reachability.get().as_str()
                >
                    {state_label}
                </p>
                {move || {
                    let remedy = version_mismatch
                        .with(|mismatch| mismatch.as_ref().map(|mismatch| mismatch.remedy))
                        .filter(|_| in_use.get())?;
                    let summary = match remedy {
                        VersionRemedy::DownloadApp => t_string!(i18n, connections.newer_version),
                        VersionRemedy::UpdateComputer => t_string!(i18n, connections.older_version),
                        VersionRemedy::UpdateBoth => t_string!(i18n, connections.different_version),
                    };
                    Some(view! { <p class="connection-error">{summary}</p> })
                }}
                <p class="connection-description">{known.origin.as_str().to_owned()}</p>
                <HostWakeAction
                    host=Signal::derive({
                        let machine = known.machine.clone();
                        move || {
                            let machine = machine.as_ref().filter(|_| !in_use.get())?;
                            RemoteHost::try_new(machine.to_string()).ok()
                        }
                    })
                    variant=ButtonVariant::Secondary
                />
            </div>
            <Show when=move || can_use.get()>
                <div class="connection-device-actions">
                    <Button
                        variant=ButtonVariant::Secondary
                        size=ButtonSize::Compact
                        test_id="use-workspace-box"
                        on_click={
                            let origin = origin.clone();
                            Callback::new(move |()| on_use.run(origin.clone()))
                        }
                    >
                        {t_string!(i18n, connections.use_computer)}
                    </Button>
                </div>
            </Show>
        </div>
    }
}
