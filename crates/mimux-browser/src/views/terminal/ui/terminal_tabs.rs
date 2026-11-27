//! Terminal tab-strip presentation and project-local session selection.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{
    HostSession, ProjectId,
    agents::SessionMark,
    apps::items::AppIcon,
    project::terminal_tab_title::ProjectTerminalTabTitle,
    terminal::{AttachedTerminal, SessionCompanion},
};
use mimux_ui_contracts::test_ids;

use crate::views::connections::{
    connection_status::ConnectionStatusTone, connection_status_indicator::ShownConnectionTone,
};

mod drawer;
pub(crate) mod drawer_modes;

use super::{
    super::{
        available_terminal_sessions::AvailableTerminalSessionsContext,
        close_session_tab::use_close_session_tab,
        profile_terminal_tabs::ProfileTerminalTabsContext,
        terminal_activity::TerminalActivityContext,
        terminal_model::terminal_tabs::{
            SCRATCH_MARK_GLYPH, VisibleTerminalTab, attached_terminal_identity, cycle_tab_session,
            terminal_tab_accessible_name, visible_tabs,
        },
        terminal_state::{TerminalSessions, TerminalSessionsContext, terminal_status_label},
    },
    terminal_tab_status::{
        TabHealth, TerminalSessionSegments, TerminalTabNotice, TerminalTabStatus, TerminalTabTint,
        mark_label, session_health, session_mark,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        text_presentation::request_text_presentation,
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
        apps::{api::list_apps::use_listed_apps, app_mark::AppMark},
        details::app_items_feed::AppItemsContext,
        profiles::api::query::use_get_active_profile,
        projects::{
            active_projects,
            api::query::use_list_projects,
            project_terminal_tab_title::ProjectTerminalTabTitleContent,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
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
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    Memo::new(move |_| {
        let active_profile = active_profile_resource.get().and_then(Result::ok).flatten();
        let projects = active_projects(
            projects_resource
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        // Sessions of a host that is not answering keep their place, shown as unavailable.
        let mut available_session_names = available_terminal_sessions.session_names_or_empty();
        available_session_names.extend(available_terminal_sessions.unavailable_sessions());
        let open = terminal_sessions.with(TerminalSessions::names);
        visible_tabs(
            active_profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs.tabs().as_ref(),
            Some(&profile_tabs.project_selections()),
            &projects,
            &available_session_names,
            &open,
            &gateway.machine(),
        )
    })
}

/// Renders project tabs and groups their available terminal sessions.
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
    let app_items = expect_context::<AppItemsContext>();
    let needs_you = Memo::new(move |_| agents.needs_owner() || app_items.needs_you());
    // Terminal screens have no app bar, so the rail's Home marks a status that asks for attention;
    // Home's app bar shows it whole.
    let connection_mark = use_context::<ShownConnectionTone>();
    let connection_tone = move || {
        connection_mark
            .and_then(|mark| mark.0.get())
            .map_or("none", |tone| match tone {
                ConnectionStatusTone::Warning => "warning",
                ConnectionStatusTone::Danger => "danger",
                ConnectionStatusTone::Progress | ConnectionStatusTone::Info => "none",
            })
    };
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
                                data-hidden=move || (!needs_you.get()).to_string()
                            ></span>
                            <span
                                class="terminal-home-connection-mark"
                                aria-hidden="true"
                                data-tone=connection_tone
                            ></span>
                        </span>
                    </TabRailAction>
                }
            })
            trailing=ViewFn::from(move || view! { <ProjectSettingsAction active_tab /> })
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

/// Opens the active context's project settings, or leaves them while they show.
#[component]
fn ProjectSettingsAction(active_tab: Memo<Option<VisibleTerminalTab>>) -> impl IntoView {
    let i18n = use_i18n();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let in_project =
        move || active_tab.with(|tab| tab.as_ref().is_some_and(|tab| tab.project_id.is_some()));
    let shown = Signal::derive(move || workspace.section.get() == ProjectSection::Settings);
    view! {
        <Show when=in_project>
            <TabRailAction
                aria_label=t_string!(i18n, workspace.project_settings)
                test_id=test_ids::WORKSPACE_PROJECT_SETTINGS.value()
                tour_anchor=super::super::workspace_tour::PROJECT_SETTINGS_ANCHOR
                pressed=shown
                on_click=Callback::new(move |()| {
                    if shown.get_untracked() {
                        workspace.leave_settings.run(());
                    } else {
                        workspace.open_settings.run(());
                    }
                })
            >
                <LucideIcon icon=icondata::LuSettings size=18 />
            </TabRailAction>
        </Show>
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
    let agents = expect_context::<AgentsContext>();
    let preview_target = tab.activation_name.to_string();
    let mark_names = tab.session_names.clone();
    let health = Signal::derive(move || {
        terminal.active_terminal.with(|active| {
            active
                .as_ref()
                .filter(|name| status_names.contains(name))
                .map_or_else(
                    || {
                        status_names
                            .iter()
                            .map(|name| session_health(terminal, name))
                            .max()
                            .unwrap_or_default()
                    },
                    |name| session_health(terminal, name),
                )
        })
    });
    // Every session of the tab counts, so a request in one shows while another one is open.
    let mark = Signal::derive(move || {
        mark_names
            .iter()
            .filter_map(|name| session_mark(agents, activity, name))
            .max()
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
            <TerminalTabTint mark />
            <TerminalTabStatus health />
            <TerminalTabTrigger tab=tab.clone() bindings health mark trigger_ref />
            <TerminalSessionSegments names=tab.session_names.clone() active=is_active />
            <TerminalTabClose session_names=tab.session_names />
        </TabRailItem>
    }
}

/// Labels a tab by its selected session, shaped by the shared title mode.
#[component]
fn TerminalTabTitle(
    project_id: Option<ProjectId>,
    session_name: HostSession,
    app_shown: Signal<bool>,
) -> impl IntoView {
    let projects_resource = use_list_projects();
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    let title_session = session_name.clone();
    let terminal_title = Memo::new(move |_| activity.title(&title_session));

    let scratch_session = session_name.clone();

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
                        let gateway = expect_context::<
                            crate::views::connections::gateway::Gateway,
                        >();
                        let label = move || {
                            terminal_title
                                .with(|title| {
                                    request_text_presentation(
                                        &title_mode
                                            .get()
                                            .label(
                                                &gateway.session_label(&session_name),
                                                title.as_ref(),
                                            ),
                                    )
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
                                icon_replaced=app_shown
                            />
                        }
                            .into_any()
                    },
                )
        }}
        <TerminalTabCompanionMark session_name=scratch_session />
    }
}

/// Marks a tab whose stream shows one of its session's companions with the companion's word,
/// after a pencil for the scratch; the tab's accessible name carries the same word.
#[component]
fn TerminalTabCompanionMark(session_name: HostSession) -> impl IntoView {
    let terminal = expect_context::<TerminalSessionsContext>();
    let shown_companion = Memo::new(move |_| {
        terminal
            .sessions
            .with(|sessions| sessions.shown_companion(&session_name))
    });

    move || {
        shown_companion.get().map(|companion| {
            view! {
                <span class="terminal-tab-scratch" aria-hidden="true">
                    {(companion == SessionCompanion::Scratch)
                        .then(|| {
                            view! {
                                <span class="terminal-tab-scratch-glyph">
                                    {request_text_presentation(SCRATCH_MARK_GLYPH)}
                                </span>
                            }
                        })}
                    {companion.as_str()}
                </span>
            }
        })
    }
}

fn use_terminal_tab_accessible_name(
    accessible_project_id: Option<ProjectId>,
    accessible_name: HostSession,
) -> Signal<String> {
    let projects_resource = use_list_projects();
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let terminal = expect_context::<TerminalSessionsContext>();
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
            .unwrap_or_else(|| gateway.session_label(&accessible_name));
        let attached = terminal.sessions.with(|sessions| {
            sessions
                .find(&accessible_name)
                .map_or_else(AttachedTerminal::default, |session| session.attached)
        });
        let identity = attached_terminal_identity(identity, attached);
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
    mark: Signal<Option<SessionMark>>,
    trigger_ref: NodeRef<leptos::html::Button>,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let activation_tab = tab.clone();
    let status_names = tab.session_names.clone();
    let accessible_name =
        use_terminal_tab_accessible_name(tab.project_id.clone(), tab.activation_name.clone());
    let accessible_fallback = tab.activation_name.clone();
    let shown_app = use_shown_app_icon(tab.session_names.clone(), tab.activation_name.clone());
    let aria_label = Signal::derive(move || {
        let selected = terminal_sessions_ctx
            .active_terminal
            .get()
            .filter(|name| status_names.contains(name));
        let status = if let Some(mark) = mark.get() {
            mark_label(i18n.get_locale(), mark)
        } else if is_open.get() {
            let status_name = selected
                .clone()
                .or_else(|| {
                    status_names
                        .iter()
                        .max_by_key(|name| session_health(terminal_sessions_ctx, name))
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
            <TerminalTabAppMark shown_app />
            <TerminalTabTitle
                project_id=tab.project_id
                session_name=tab.activation_name
                app_shown=Signal::derive(move || shown_app.with(Option::is_some))
            />
            <TerminalTabNotice health mark />
        </TabRailItemTrigger>
    }
}

/// The mark of an app a tab's shown context has open: its icon, or none for the generic mark.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShownAppMark(Option<AppIcon>);

/// The mark of the app the tab's shown context has open, if it shows one.
fn use_shown_app_icon(
    session_names: Vec<HostSession>,
    activation_name: HostSession,
) -> Memo<Option<ShownAppMark>> {
    let terminal = expect_context::<TerminalSessionsContext>();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let apps = use_listed_apps();
    Memo::new(move |_| {
        let shown = terminal
            .active_terminal
            .get()
            .filter(|active| session_names.contains(active))
            .unwrap_or_else(|| activation_name.clone());
        let section = workspace.section_for.run(shown);
        let app = section.app()?;
        Some(ShownAppMark(apps.with(|apps| {
            apps.iter()
                .find(|listed| &listed.id == app)
                .and_then(|listed| listed.icon.clone())
        })))
    })
}

/// Shows the mark of the app the tab's shown context has open in place of the project's icon, so
/// the rail says where an app is.
#[component]
fn TerminalTabAppMark(shown_app: Memo<Option<ShownAppMark>>) -> impl IntoView {
    view! {
        <Show when=move || shown_app.with(Option::is_some)>
            <span class="terminal-tab-app-mark">
                <AppMark
                    icon=Signal::derive(move || shown_app.get().and_then(|mark| mark.0))
                    size=15
                />
            </span>
        </Show>
    }
}

/// Closes the tab of the session the project shows; the project's other sessions keep theirs.
#[component]
fn TerminalTabClose(session_names: Vec<HostSession>) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let close_session_tab = use_close_session_tab();
    let shown_names = session_names.clone();
    let bindings = use_terminal_tab(&session_names);
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let visible = Signal::derive(move || is_active.get() && is_open.get());

    view! {
        <TabRailDismissButton
            visible
            aria_label=t_string!(i18n, terminal.close_tab)
            on_click=Callback::new(move |()| {
                let Some(shown) = terminal_sessions_ctx
                    .active_terminal
                    .get_untracked()
                    .filter(|active| shown_names.contains(active)) else {
                    return;
                };
                let closing = close_session_tab.close(shown);
                spawn_local(async move {
                    closing.await;
                });
            })
        >
            <LucideIcon icon=icondata::LuX size=15 />
        </TabRailDismissButton>
    }
}
