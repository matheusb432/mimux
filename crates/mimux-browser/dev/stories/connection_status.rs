//! The connection status mark in an invented Home's app bar, in every state, its details with a
//! retry's pending and settled outcomes, and the computers Connections lists.

use holt_book::{story, variant};
use leptos::prelude::*;
use mimux_models::{MachineName, connections::ConnectionOrigin};

use crate::{
    preview::ComponentPreview,
    shared::{
        toast::toast_context::{ToastLayer, provide_toasts},
        ui::{
            app_bar::{AppBar, AppBarStatus},
            dialog::DialogNotificationProvider,
            header_icon_button::HeaderIconButton,
            icon_tile::{IconTile, IconTileSize, IconTileTone},
            lucide_icon::LucideIcon,
            screen_body::{ScreenBody, ScreenBodyPresentation},
        },
    },
    views::{
        connections::{
            connection_status::{ConnectionStatus, RetryOutcome},
            connection_status_mark::{
                ConnectionStatusActions, ConnectionStatusDetails, ConnectionStatusMark,
            },
            workspace_boxes::{BoxReachability, WorkspaceBox},
            workspace_boxes_list::{WorkspaceBoxList, WorkspaceBoxRow},
        },
        details::details_project::DetailsProject,
    },
};

/// A phone-sized screen, as `#app` holds it in the application.
pub(super) const PHONE_FRAME_STYLE: &str = "position: relative; display: flex; flex-direction: column; width: 100%; max-width: 24.375rem; height: 40rem; overflow: hidden; border: 1px solid var(--line); border-radius: 1rem; background: var(--bg2);";

const PROJECTS: [&str; 5] = ["Atlas", "Harbor", "Lumen", "Quarry", "Tidewater"];

/// Home as the snapshot left it: its app bar, whose status the application provides, and the
/// profile's idle projects.
#[component]
pub(super) fn InventedHome(#[prop(into)] title: String) -> impl IntoView {
    view! {
        <AppBar title=title.clone() title_visually_hidden=true>
            <div class="terminal-picker-heading">
                <span class="ui-page-title-text">{title}</span>
            </div>
            <div class="terminal-picker-actions">
                <HeaderIconButton aria_label="Projects" on_click=Callback::new(|()| {})>
                    <LucideIcon icon=icondata::LuListTree size=20 />
                </HeaderIconButton>
                <HeaderIconButton aria_label="Settings" on_click=Callback::new(|()| {})>
                    <LucideIcon icon=icondata::LuSettings size=20 />
                </HeaderIconButton>
            </div>
        </AppBar>
        <ScreenBody presentation=ScreenBodyPresentation::Picker>
            <div class="details-list">
                {PROJECTS
                    .into_iter()
                    .map(|name| {
                        view! {
                            <DetailsProject
                                mark=ViewFn::from(|| {
                                    view! {
                                        <IconTile
                                            size=IconTileSize::Standard
                                            tone=IconTileTone::Accent
                                        >
                                            <LucideIcon icon=icondata::LuFolderGit2 size=20 />
                                        </IconTile>
                                    }
                                })
                                name=name.to_owned()
                                summary=Vec::new()
                                needs_you=0
                                has_entries=false
                                on_open=Some(Callback::new(|()| {}))
                            >
                                ""
                            </DetailsProject>
                        }
                    })
                    .collect_view()}
            </div>
        </ScreenBody>
    }
}

/// Puts `status` in the app bars below, as the application does.
pub(super) fn provide_status(
    status: Signal<ConnectionStatus>,
    saved: Signal<bool>,
    on_open: Callback<()>,
) {
    provide_context(AppBarStatus(ViewFn::from(move || {
        view! { <ConnectionStatusMark status showing_saved_data=saved on_open /> }
    })));
}

fn computer(name: &str) -> String {
    name.to_owned()
}

#[component]
fn StatusScreen(
    status: ConnectionStatus,
    #[prop(optional)] saved: bool,
    #[prop(optional)] retry: Option<RetryOutcome>,
    #[prop(optional, into)] error: Option<String>,
) -> impl IntoView {
    provide_toasts();
    let open = RwSignal::new(retry.is_some());
    let status = Signal::stored(status);
    let saved = Signal::stored(saved);
    let retry = RwSignal::new(retry.unwrap_or_default());
    let actions = ConnectionStatusActions {
        retry: Callback::new(move |()| retry.update(|retry| *retry = retry.start())),
        connections: Callback::new(move |()| open.set(false)),
        dismiss: Callback::new(move |()| open.set(false)),
    };
    provide_status(status, saved, Callback::new(move |()| open.set(true)));
    view! {
        <ComponentPreview>
            <DialogNotificationProvider content=ViewFn::from(|| view! { <ToastLayer /> })>
                <div style=PHONE_FRAME_STYLE>
                    <InventedHome title="studio" />
                </div>
                <ConnectionStatusDetails
                    open
                    status
                    showing_saved_data=saved
                    retry
                    error=Signal::stored(error)
                    actions
                />
            </DialogNotificationProvider>
        </ComponentPreview>
    }
}

#[variant]
fn connecting_from_saved_data() -> AnyView {
    view! {
        <StatusScreen
            status=ConnectionStatus::Connecting {
                gateway: computer("tower"),
            }
            saved=true
        />
    }
    .into_any()
}

#[variant]
fn reconnecting() -> AnyView {
    view! {
        <StatusScreen status=ConnectionStatus::Reconnecting {
            gateway: computer("tower"),
        } />
    }
    .into_any()
}

#[variant]
fn tower_off_using_gus() -> AnyView {
    view! {
        <StatusScreen status=ConnectionStatus::MovedFrom {
            off: computer("tower"),
            using: computer("gus"),
        } />
    }
    .into_any()
}

#[variant]
fn nothing_answers() -> AnyView {
    view! { <StatusScreen status=ConnectionStatus::NothingAnswers saved=true /> }.into_any()
}

#[variant]
fn unpaired() -> AnyView {
    view! { <StatusScreen status=ConnectionStatus::Unpaired /> }.into_any()
}

#[variant]
fn different_version() -> AnyView {
    view! { <StatusScreen status=ConnectionStatus::DifferentVersion /> }.into_any()
}

#[variant]
fn details_tower_off_using_gus() -> AnyView {
    view! {
        <StatusScreen
            status=ConnectionStatus::MovedFrom {
                off: computer("tower"),
                using: computer("gus"),
            }
            retry=RetryOutcome::Idle
        />
    }
    .into_any()
}

#[variant]
fn details_retry_pending() -> AnyView {
    view! {
        <StatusScreen
            status=ConnectionStatus::Reconnecting {
                gateway: computer("tower"),
            }
            saved=true
            retry=RetryOutcome::Pending {
                failed_before: 1,
            }
        />
    }
    .into_any()
}

#[variant]
fn details_retry_failed() -> AnyView {
    view! {
        <StatusScreen
            status=ConnectionStatus::NothingAnswers
            saved=true
            retry=RetryOutcome::Failed {
                attempts: 2,
            }
            error="The request timed out. Try again."
        />
    }
    .into_any()
}

#[variant]
fn details_retry_connected() -> AnyView {
    view! {
        <StatusScreen
            status=ConnectionStatus::Reconnecting {
                gateway: computer("tower"),
            }
            retry=RetryOutcome::Connected
        />
    }
    .into_any()
}

#[story(id = "connection-status", name = "Connection status")]
const CONNECTION_STATUS: () = &[
    connecting_from_saved_data,
    reconnecting,
    tower_off_using_gus,
    nothing_answers,
    unpaired,
    different_version,
    details_tower_off_using_gus,
    details_retry_pending,
    details_retry_failed,
    details_retry_connected,
];

/// A computer on an invented tailnet, in use or not, as the app last learned it.
fn row(
    host: &str,
    machine: Option<&str>,
    reachability: BoxReachability,
    in_use: bool,
) -> Option<WorkspaceBoxRow> {
    Some(WorkspaceBoxRow {
        known: WorkspaceBox {
            origin: ConnectionOrigin::parse(&format!("https://{host}.tailnet-example.ts.net"))
                .ok()?,
            machine: match machine {
                Some(machine) => Some(MachineName::try_new(machine.to_owned()).ok()?),
                None => None,
            },
        },
        reachability,
        in_use,
    })
}

#[component]
fn ComputersCard(
    rows: Vec<Option<WorkspaceBoxRow>>,
    #[prop(optional)] different_version: bool,
) -> impl IntoView {
    let rows = rows.into_iter().flatten().collect::<Vec<_>>();
    view! {
        <ComponentPreview>
            <div style="display: flex; flex-direction: column; gap: 0.5rem; max-width: 24.375rem;">
                <WorkspaceBoxList
                    rows=Signal::stored(rows)
                    different_version=Signal::stored(different_version)
                    on_check=Callback::new(|()| {})
                    on_use=Callback::new(|_| {})
                />
            </div>
        </ComponentPreview>
    }
}

#[variant]
fn computers_both_answer() -> AnyView {
    view! {
        <ComputersCard rows=vec![
            row("desk", Some("tower"), BoxReachability::Answering, true),
            row("laptop", Some("gus"), BoxReachability::Answering, false),
        ] />
    }
    .into_any()
}

#[variant]
fn computers_tower_off() -> AnyView {
    view! {
        <ComputersCard rows=vec![
            row("desk", Some("tower"), BoxReachability::Silent, false),
            row("laptop", Some("gus"), BoxReachability::Answering, true),
        ] />
    }
    .into_any()
}

#[variant]
fn computers_checking() -> AnyView {
    view! {
        <ComputersCard
            rows=vec![
                row("desk", Some("tower"), BoxReachability::Answering, true),
                row("laptop", None, BoxReachability::Checking, false),
                row("spare", Some("rig"), BoxReachability::Unpaired, false),
            ]
            different_version=true
        />
    }
    .into_any()
}

#[story(id = "connections-computers", name = "Connections computers")]
const CONNECTIONS_COMPUTERS: () = &[
    computers_both_answer,
    computers_tower_off,
    computers_checking,
];
