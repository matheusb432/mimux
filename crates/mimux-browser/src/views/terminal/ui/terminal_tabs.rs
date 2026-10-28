//! Terminal tab-strip presentation and project-local session selection.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{terminal_rejection_message, use_i18n};
use mimux_models::{
    HostSession, ProfileId, ProjectId, project::terminal_tab_title::ProjectTerminalTabTitle,
};
use mimux_ui_contracts::test_ids;

mod drawer;

use super::{
    super::{
        available_terminal_sessions::AvailableTerminalSessionsContext,
        profile_terminal_tabs::{ProfileTerminalTabsContext, persist_closed_terminals},
        terminal_activity::TerminalActivityContext,
        terminal_model::terminal_tabs::{
            VisibleTerminalTab, cycle_tab_session, terminal_tab_accessible_name, visible_tabs,
        },
        terminal_state::{
            SessionGeneration, TerminalSessions, TerminalSessionsContext, terminal_status_label,
        },
    },
    terminal_tab_status::{
        TabHealth, TerminalSessionSegments, TerminalTabNotice, TerminalTabStatus, session_health,
    },
};
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::{
        error::log_error,
        toast::toast_context::ToastContext,
        ui::{
            disclosure::Disclosure,
            lucide_icon::LucideIcon,
            tab_rail::{
                TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
                TabRailItemTrigger, TabRailLabel, TabRailPresentation, drawer::TabRailDrawer,
            },
        },
    },
    views::{
        agents::agents_feed::AgentsContext,
        profiles::api::query::use_get_active_profile,
        projects::{
            active_projects, api::query::use_list_projects,
            project_terminal_tab_title::ProjectTerminalTabTitleContent,
        },
        settings::system_settings::SystemSettingsContext,
    },
};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct WorkspaceDrawer(pub(in crate::views::terminal) Disclosure);

pub(in crate::views::terminal) fn use_visible_terminal_tabs() -> Memo<Vec<VisibleTerminalTab>> {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let active_profile_resource = use_get_active_profile();
    let projects_resource = use_list_projects();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    Memo::new(move |_| {
        let active_profile = active_profile_resource.get().and_then(Result::ok).flatten();
        let projects = active_projects(
            projects_resource
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        let available_session_names = available_terminal_sessions.session_names_or_empty();
        let open = terminal_sessions.with(TerminalSessions::names);
        visible_tabs(
            active_profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs.tabs().as_ref(),
            Some(&profile_tabs.project_selections()),
            &projects,
            &available_session_names,
            &open,
        )
    })
}

/// Renders one tab per profile project and groups its available terminal sessions.
#[component]
pub(in crate::views::terminal) fn TerminalTabs(
    visible_terminal_tabs: Memo<Vec<VisibleTerminalTab>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal = expect_context::<TerminalSessionsContext>();
    let active_tab = Memo::new(move |_| {
        let active = terminal.active_terminal.get()?;
        visible_terminal_tabs.with(|tabs| tabs.iter().find(|tab| tab.contains(&active)).cloned())
    });
    let controls = expect_context::<WorkspaceDrawer>().0;
    let agents = expect_context::<AgentsContext>();
    Effect::new(move |_| {
        terminal.active_terminal.track();
        controls.close();
    });

    view! {
        <TabRail
            test_id=test_ids::TERMINAL_TABS.value()
            aria_label=t_string!(i18n, terminal.open_tabs)
            tour_anchor=super::super::workspace_tour::TABS_ANCHOR
            presentation=TabRailPresentation::Centered
            leading=ViewFn::from(move || {
                view! {
                    <TabRailAction
                        tone=TabRailActionTone::Accent
                        aria_label=t_string!(i18n, workspace.overview)
                        test_id=test_ids::TERMINAL_PICKER_NAVIGATION.value()
                        on_click=Callback::new(move |()| app_navigation.terminal.picker())
                    >
                        <span class="terminal-home-icon">
                            <LucideIcon icon=icondata::LuHouse size=18 />
                            <span
                                class="terminal-home-agents-dot"
                                aria-hidden="true"
                                data-hidden=move || (!agents.needs_owner()).to_string()
                            ></span>
                        </span>
                    </TabRailAction>
                }
            })
            on_centered_change=Callback::new(move |index: usize| {
                if let Some(tab) = visible_terminal_tabs
                    .with_untracked(|tabs| tabs.get(index).cloned())
                    && !terminal
                        .active_terminal
                        .with_untracked(|active| {
                            active.as_ref().is_some_and(|active| tab.contains(active))
                        })
                {
                    app_navigation.terminal.terminal(tab.activation_name);
                }
            })
        >
            <For each=move || visible_terminal_tabs.get() key=VisibleTerminalTab::clone let:tab>
                <TerminalTab tab />
            </For>
            <TabRailDrawer
                slot:drawer
                disclosure=controls
                tour_anchor=super::super::workspace_tour::DRAWER_ANCHOR
                label=Signal::derive(move || {
                    t_string!(i18n, terminal.workspace_controls).to_owned()
                })
            >
                <drawer::TerminalDrawer active_tab controls />
            </TabRailDrawer>
        </TabRail>
    }
}

#[derive(Clone, Copy)]
struct TerminalTabBindings {
    is_open: Memo<bool>,
    is_active: Memo<bool>,
}

fn use_terminal_tab(session_names: &[HostSession]) -> TerminalTabBindings {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let open_names = session_names.to_vec();
    let active_names = session_names.to_vec();
    TerminalTabBindings {
        is_open: Memo::new(move |_| {
            terminal_sessions.with(|sessions| {
                open_names
                    .iter()
                    .any(|session_name| sessions.find(session_name).is_some())
            })
        }),
        is_active: Memo::new(move |_| {
            terminal_sessions_ctx.active_terminal.with(|active| {
                active
                    .as_ref()
                    .is_some_and(|session_name| active_names.contains(session_name))
            })
        }),
    }
}

#[component]
fn TerminalTab(tab: VisibleTerminalTab) -> impl IntoView {
    let bindings = use_terminal_tab(&tab.session_names);
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let tab_ref = NodeRef::new();
    let trigger_ref = NodeRef::new();
    let status_names = tab.session_names.clone();
    let terminal = expect_context::<TerminalSessionsContext>();
    let activity = expect_context::<TerminalActivityContext>();
    let preview_target = tab.activation_name.to_string();
    let health = Signal::derive(move || {
        terminal.active_terminal.with(|active| {
            active
                .as_ref()
                .filter(|name| status_names.contains(name))
                .map_or_else(
                    || {
                        status_names
                            .iter()
                            .map(|name| session_health(terminal, activity, name))
                            .max()
                            .unwrap_or_default()
                    },
                    |name| session_health(terminal, activity, name),
                )
        })
    });

    view! {
        <TabRailItem
            node_ref=tab_ref
            test_id=test_ids::TERMINAL_TAB_ITEM.value()
            data_name=tab.name.to_string()
            active=is_active
            available=is_open
            custom_indicator=true
            preview_target
        >
            <TerminalTabStatus health />
            <TerminalTabTrigger tab=tab.clone() bindings health trigger_ref />
            <TerminalSessionSegments names=tab.session_names.clone() active=is_active />
            <TerminalTabClose session_names=tab.session_names />
        </TabRailItem>
    }
}

/// Labels a tab by its selected session, shaped by the shared title mode.
#[component]
fn TerminalTabTitle(project_id: Option<ProjectId>, session_name: HostSession) -> impl IntoView {
    let projects_resource = use_list_projects();
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    let title_session = session_name.clone();
    let terminal_title = Memo::new(move |_| activity.title(&title_session));

    view! {
        {move || {
            projects_resource
                .get()
                .and_then(Result::ok)
                .and_then(|projects| {
                    projects.into_iter().find(|project| Some(project.id()) == project_id.as_ref())
                })
                .map_or_else(
                    || {
                        let session_name = session_name.clone();
                        let label = move || {
                            terminal_title
                                .with(|title| {
                                    title_mode
                                        .get()
                                        .label(&session_name.to_string(), title.as_ref())
                                })
                        };
                        view! {
                            <span class="terminal-tabs-toggle-icon" aria-hidden="true">
                                <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                            </span>
                            <TabRailLabel>{label}</TabRailLabel>
                        }
                            .into_any()
                    },
                    |project| {
                        view! {
                            <ProjectTerminalTabTitleContent
                                appearance=project.appearance().clone()
                                project_name=project.display_name().clone()
                                session_name=session_name.clone()
                                title_mode
                                terminal_title
                            />
                        }
                            .into_any()
                    },
                )
        }}
    }
}

fn use_terminal_tab_accessible_name(
    accessible_project_id: Option<ProjectId>,
    accessible_name: HostSession,
) -> Signal<String> {
    let projects_resource = use_list_projects();
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    Signal::derive(move || {
        let identity = projects_resource
            .with(|result| {
                let projects = result.as_ref()?.as_ref().ok()?;
                let project = projects
                    .iter()
                    .find(|project| Some(project.id()) == accessible_project_id.as_ref())?;
                matches!(
                    project.appearance().terminal_tab_title(),
                    ProjectTerminalTabTitle::IconProjectName
                        | ProjectTerminalTabTitle::ProjectName
                        | ProjectTerminalTabTitle::Icon
                )
                .then(|| format!("{} ({accessible_name})", project.display_name()))
            })
            .unwrap_or_else(|| accessible_name.to_string());
        terminal_tab_accessible_name(
            title_mode.get(),
            &identity,
            activity.title(&accessible_name).as_ref(),
        )
    })
}

#[component]
fn TerminalTabTrigger(
    tab: VisibleTerminalTab,
    bindings: TerminalTabBindings,
    health: Signal<TabHealth>,
    trigger_ref: NodeRef<leptos::html::Button>,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let activity = expect_context::<TerminalActivityContext>();
    let activation_tab = tab.clone();
    let status_names = tab.session_names.clone();
    let accessible_name =
        use_terminal_tab_accessible_name(tab.project_id.clone(), tab.activation_name.clone());
    let accessible_fallback = tab.activation_name.clone();
    let aria_label = Signal::derive(move || {
        let selected = terminal_sessions_ctx
            .active_terminal
            .get()
            .filter(|name| status_names.contains(name));
        let status = if health.get() == TabHealth::Attention {
            t_string!(i18n, terminal_activity.attention).to_owned()
        } else if is_open.get() {
            let status_name = selected
                .clone()
                .or_else(|| {
                    status_names
                        .iter()
                        .max_by_key(|name| session_health(terminal_sessions_ctx, activity, name))
                        .cloned()
                })
                .unwrap_or_else(|| accessible_fallback.clone());
            terminal_sessions
                .with(|sessions| {
                    sessions
                        .find(&status_name)
                        .map(|session| terminal_status_label(i18n.get_locale(), session.status()))
                })
                .unwrap_or_else(|| t_string!(i18n, terminal_status.ready).to_owned())
        } else {
            t_string!(i18n, terminal_status.ready).to_owned()
        };
        let name = accessible_name.get();
        let label = td_string!(
            i18n.get_locale(),
            terminal.open_tab,
            name = name.as_str(),
            status = status.as_str()
        );
        selected.filter(|_| status_names.len() > 1).map_or_else(
            || label.clone(),
            |selected| {
                let position = status_names
                    .iter()
                    .position(|name| name == &selected)
                    .unwrap_or_default()
                    + 1;
                let session = td_string!(
                    i18n.get_locale(),
                    terminal.session_option,
                    name = selected.to_string(),
                    position = position,
                    count = status_names.len()
                );
                format!("{label}. {session}")
            },
        )
    });

    view! {
        <TabRailItemTrigger
            node_ref=trigger_ref
            active=is_active
            available=is_open
            aria_label
            on_click=Callback::new(move |()| {
                let target = terminal_sessions_ctx
                    .active_terminal
                    .with_untracked(|active| cycle_tab_session(&activation_tab, active.as_ref()));
                app_navigation.terminal.terminal(target);
            })
        >
            <TerminalTabTitle project_id=tab.project_id session_name=tab.activation_name />
            <TerminalTabNotice health />
        </TabRailItemTrigger>
    }
}

#[component]
fn TerminalTabClose(session_names: Vec<HostSession>) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let grpc_client = expect_context::<MimuxClient>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let toasts = expect_context::<ToastContext>();
    let bindings = use_terminal_tab(&session_names);
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let visible = Signal::derive(move || is_active.get() && is_open.get());
    let close_terminal_tab = Callback::new(move |terminal_names: Vec<HostSession>| {
        let active = terminal_sessions_ctx.active_terminal.get_untracked();
        let closed_active_terminal = active
            .as_ref()
            .is_some_and(|active| terminal_names.contains(active));
        let profile_id = terminal_sessions.with_untracked(|sessions| {
            terminal_names
                .iter()
                .find_map(|name| sessions.find(name).and_then(|session| session.profile_id))
        });
        let ownership = terminal_sessions.with_untracked(|sessions| {
            terminal_names
                .iter()
                .filter_map(|name| {
                    sessions
                        .find(name)
                        .map(|session| (name.clone(), session.profile_id, session.generation))
                })
                .collect()
        });
        let project_replacement = active
            .as_ref()
            .and_then(|active| profile_tabs.replacement_after_close(active, &terminal_names));
        let grpc_client = grpc_client.clone();
        let locale = i18n.get_locale_untracked();
        // Defer mutation until the handler unwinds; synchronous navigation disposes this reactive
        // scope reentrantly.
        spawn_local(close_terminal_tab(CloseTerminalTabRequest {
            grpc_client,
            profile_id,
            terminal_names,
            ownership,
            closed_active_terminal,
            project_replacement,
            terminal_sessions,
            active_terminal: terminal_sessions_ctx.active_terminal,
            closed_active_name: active,
            app_navigation,
            toasts,
            locale,
        }));
    });

    view! {
        <TabRailDismissButton
            visible
            aria_label=t_string!(i18n, terminal.close_tab)
            on_click=Callback::new(move |()| {
                close_terminal_tab.run(session_names.clone());
            })
        >
            <LucideIcon icon=icondata::LuX size=15 />
        </TabRailDismissButton>
    }
}

struct CloseTerminalTabRequest {
    grpc_client: MimuxClient,
    profile_id: Option<ProfileId>,
    terminal_names: Vec<HostSession>,
    ownership: Vec<(HostSession, Option<ProfileId>, SessionGeneration)>,
    closed_active_terminal: bool,
    project_replacement: Option<HostSession>,
    terminal_sessions: RwSignal<TerminalSessions>,
    active_terminal: RwSignal<Option<HostSession>>,
    closed_active_name: Option<HostSession>,
    app_navigation: AppNavigation,
    toasts: ToastContext,
    locale: mimux_i18n::Locale,
}

fn terminal_ownership_changed(
    sessions: &TerminalSessions,
    ownership: &[(HostSession, Option<ProfileId>, SessionGeneration)],
) -> bool {
    ownership.iter().any(|(name, profile_id, generation)| {
        sessions.find(name).is_some_and(|session| {
            session.profile_id != *profile_id || session.generation != *generation
        })
    })
}

async fn close_terminal_tab(request: CloseTerminalTabRequest) {
    let persisted = persist_closed_terminals(
        &request.grpc_client,
        request.profile_id,
        &request.terminal_names,
    )
    .await;
    if let Err(error) = persisted {
        log_error("saving closed profile terminal tabs failed", error);
        request.toasts.error(terminal_rejection_message(
            request.locale,
            &mimux_wire::terminal::TerminalRejection::SessionInspectionFailed,
        ));
        return;
    }
    let ownership_changed = request
        .terminal_sessions
        .with_untracked(|sessions| terminal_ownership_changed(sessions, &request.ownership));
    if ownership_changed {
        return;
    }
    let next = request
        .terminal_sessions
        .try_update(|sessions| sessions.close_sessions(&request.terminal_names))
        .flatten();
    if !request.closed_active_terminal {
        return;
    }
    if request.active_terminal.get_untracked() != request.closed_active_name {
        return;
    }
    match request.project_replacement.or(next) {
        Some(name) => request.app_navigation.terminal.terminal(name),
        None => request.app_navigation.terminal.picker(),
    }
}
