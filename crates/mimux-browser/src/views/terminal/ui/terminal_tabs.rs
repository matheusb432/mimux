//! Terminal tab-strip presentation and project-local session selection.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{ProjectId, SessionName};
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        project_mux_sessions::ProjectMuxSessionsContext,
        terminal_model::terminal_tabs::{VisibleTerminalTab, visible_tabs},
        terminal_state::{TerminalSessions, TerminalSessionsContext, terminal_status_label},
    },
    add_project_action::{AddProjectAction, AddProjectActionPresentation},
    terminal_status::{TerminalSessionStatusGlyph, TerminalSessionStatusGlyphPresentation},
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        profiles::{
            api::query::use_get_profiles,
            project_appearance::{ProjectAppearanceMark, ProjectAppearanceMarkPresentation},
        },
        projects::{api::query::use_list_projects, enabled_projects},
    },
    shared::ui::{
        lucide_icon::LucideIcon,
        tab_rail::{
            TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
            TabRailItemTrigger, TabRailLabel,
        },
        tab_rail_multi_option::TabRailMultiOption,
    },
};

/// Renders one tab per profile project and groups its existing multiplexer sessions.
#[component]
pub(in crate::views::terminal) fn TerminalTabs() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let project_mux_sessions = expect_context::<ProjectMuxSessionsContext>();
    let profiles_resource = use_get_profiles();
    let projects_resource = use_list_projects();
    let visible_terminal_tabs = move || {
        let profiles = profiles_resource.get().and_then(Result::ok);
        let active_profile = profiles
            .as_ref()
            .and_then(mimux_models::Profiles::active_profile);
        let projects = enabled_projects(
            projects_resource
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        let project_sessions = project_mux_sessions
            .groups()
            .and_then(Result::ok)
            .unwrap_or_default();
        let open = terminal_sessions.with(TerminalSessions::names);
        visible_tabs(
            active_profile.map(mimux_models::Profile::projects),
            &projects,
            &project_sessions,
            &open,
        )
    };
    let open_picker = Callback::new(move |()| app_navigation.terminal.picker());

    view! {
        <TabRail
            test_id=test_ids::TERMINAL_TABS.value()
            aria_label=t_string!(i18n, terminal.open_tabs)
            fixed_start_el=move || {
                view! {
                    <TabRailAction
                        tone=TabRailActionTone::Accent
                        aria_label=t_string!(i18n, terminal.sessions)
                        test_id=test_ids::TERMINAL_PICKER_NAVIGATION.value()
                        on_click=open_picker
                    >
                        <LucideIcon icon=icondata::LuArrowLeft size=18 />
                    </TabRailAction>
                }
            }
        >
            <For each=visible_terminal_tabs key=VisibleTerminalTab::clone let:tab>
                <TerminalTab tab />
            </For>
            <AddProjectAction presentation=AddProjectActionPresentation::TabRail />
        </TabRail>
    }
}

#[derive(Clone, Copy)]
struct TerminalTabBindings {
    is_open: Memo<bool>,
    is_active: Memo<bool>,
}

fn use_terminal_tab(session_names: &[SessionName]) -> TerminalTabBindings {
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
    let show_project_session_selector = tab.project_id.is_some() && tab.session_names.len() > 1;
    let tab_name = tab.name.clone();
    let trigger_tab = tab.clone();
    let selector_tab = tab.clone();
    let close_session_names = tab.session_names.clone();

    view! {
        <TabRailItem
            test_id=test_ids::TERMINAL_TAB_ITEM.value()
            data_name=tab_name.to_string()
            active=is_active
            available=is_open
        >
            <Show
                when=move || is_active.get() && show_project_session_selector
                fallback=move || view! { <TerminalTabTrigger tab=trigger_tab.clone() bindings /> }
            >

                <ProjectSessionSelector tab=selector_tab.clone() />
            </Show>
            <TerminalTabClose session_names=close_session_names />
        </TabRailItem>
    }
}

#[component]
fn TerminalTabAppearance(project_id: Option<ProjectId>) -> impl IntoView {
    let profiles_resource = use_get_profiles();

    view! {
        {move || {
            profiles_resource
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let profile = profiles.active_profile()?;
                    project_id
                        .as_ref()
                        .and_then(|project_id| profile.project_appearance(project_id))
                        .cloned()
                })
                .map_or_else(
                    || {
                        view! {
                            <span
                                class="grid shrink-0 place-items-center text-accent"
                                aria-hidden="true"
                            >
                                <LucideIcon icon=icondata::LuSquareTerminal size=16 />
                            </span>
                        }
                            .into_any()
                    },
                    |appearance| {
                        view! {
                            <ProjectAppearanceMark
                                appearance
                                size=15
                                presentation=ProjectAppearanceMarkPresentation::Bare
                            />
                        }
                            .into_any()
                    },
                )
        }}
    }
}

#[component]
fn TerminalTabTrigger(tab: VisibleTerminalTab, bindings: TerminalTabBindings) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let activation_name = tab.activation_name.clone();
    let activation_names = tab.session_names.clone();
    let status_names = tab.session_names.clone();
    let accessible_name = tab.name.clone();
    let accessible_fallback = tab.activation_name.clone();
    let status_view_names = tab.session_names.clone();
    let status_fallback = tab.activation_name.clone();
    let aria_label = Signal::derive(move || {
        let status = if is_open.get() {
            let status_name = terminal_sessions_ctx
                .active_terminal
                .with(|active| {
                    active
                        .as_ref()
                        .filter(|name| status_names.contains(name))
                        .cloned()
                })
                .unwrap_or_else(|| accessible_fallback.clone());
            terminal_sessions
                .with(|sessions| {
                    sessions
                        .find(&status_name)
                        .map(|session| terminal_status_label(i18n.get_locale(), session.status()))
                })
                .unwrap_or_else(|| t_string!(i18n, terminal_status.connecting).to_owned())
        } else {
            t_string!(i18n, terminal_status.ready).to_owned()
        };
        td_string!(
            i18n.get_locale(),
            terminal.open_tab,
            name = accessible_name.as_ref(),
            status = status.as_str()
        )
    });

    view! {
        <TabRailItemTrigger
            active=is_active
            available=is_open
            aria_label
            on_click=Callback::new(move |()| {
                let target = terminal_sessions_ctx
                    .active_terminal
                    .with_untracked(|active| {
                        active.as_ref().filter(|name| activation_names.contains(name)).cloned()
                    })
                    .unwrap_or_else(|| activation_name.clone());
                app_navigation.terminal.terminal(target);
            })
        >
            <TerminalTabAppearance project_id=tab.project_id />
            <TabRailLabel>{tab.name.to_string()}</TabRailLabel>
            {move || {
                if !is_active.get() {
                    return ().into_any();
                }
                if !is_open.get() {
                    return view! {
                        <span
                            class="inline-flex shrink-0 text-faint"
                            aria-hidden="true"
                            title=t_string!(i18n, terminal_status.ready)
                        >
                            <LucideIcon icon=icondata::LuCircleDashed size=14 />
                        </span>
                    }
                        .into_any();
                }
                let status_name = terminal_sessions_ctx
                    .active_terminal
                    .with(|active| {
                        active.as_ref().filter(|name| status_view_names.contains(name)).cloned()
                    })
                    .unwrap_or_else(|| status_fallback.clone());
                view! {
                    <TerminalSessionStatusGlyph
                        name=status_name
                        size=14
                        presentation=TerminalSessionStatusGlyphPresentation::HideConnected
                    />
                }
                    .into_any()
            }}
        </TabRailItemTrigger>
    }
}

#[component]
fn ProjectSessionSelector(tab: VisibleTerminalTab) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let selected_names = tab.session_names.clone();
    let selected_label_names = tab.session_names.clone();
    let selected_label_fallback = tab.activation_name.clone();
    let option_names = tab.session_names.clone();
    let selected_index = Signal::derive(move || {
        terminal_sessions_ctx
            .active_terminal
            .with(|active| {
                active
                    .as_ref()
                    .and_then(|active| selected_names.iter().position(|name| name == active))
            })
            .unwrap_or_default()
    });
    let selected_label = Signal::derive(move || {
        terminal_sessions_ctx
            .active_terminal
            .with(|active| {
                active
                    .as_ref()
                    .filter(|active| selected_label_names.contains(active))
                    .cloned()
            })
            .unwrap_or_else(|| selected_label_fallback.clone())
            .to_string()
    });
    let options = Signal::derive(move || {
        let count = option_names.len();
        option_names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                td_string!(
                    i18n.get_locale(),
                    terminal.session_option,
                    name = name.as_ref(),
                    position = index + 1,
                    count = count
                )
                .to_owned()
            })
            .collect()
    });
    let project_id = tab.project_id.clone();
    let selectable_names = tab.session_names;
    let project_name = tab.name;
    let aria_label = Signal::derive(move || {
        td_string!(
            i18n.get_locale(),
            terminal.choose_project_session,
            project = project_name.as_ref()
        )
        .to_owned()
    });

    view! {
        <TabRailMultiOption
            options
            selected_index
            selected_label
            aria_label
            test_id=test_ids::PROJECT_SESSION_SELECTOR.value()
            on_select=Callback::new(move |index| {
                if let Some(name) = selectable_names.as_slice().get(index).cloned() {
                    app_navigation.terminal.terminal(name);
                }
            })
        >
            <TerminalTabAppearance project_id />
        </TabRailMultiOption>
    }
}

#[component]
fn TerminalTabClose(session_names: Vec<SessionName>) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let bindings = use_terminal_tab(&session_names);
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let close_terminal_tab = Callback::new(move |terminal_names: Vec<SessionName>| {
        let closed_active_terminal =
            terminal_sessions_ctx
                .active_terminal
                .with_untracked(|active| {
                    active
                        .as_ref()
                        .is_some_and(|active| terminal_names.contains(active))
                });
        // Defer mutation until the handler unwinds; synchronous navigation disposes this reactive
        // scope reentrantly.
        spawn_local(async move {
            let next = terminal_sessions
                .try_update(|sessions| sessions.close_sessions(&terminal_names))
                .flatten();
            if closed_active_terminal {
                match next {
                    Some(name) => app_navigation.terminal.terminal(name),
                    None => app_navigation.terminal.picker(),
                }
            }
        });
    });

    view! {
        {move || {
            let session_names = session_names.clone();
            if !is_active.get() || !is_open.get() {
                return ().into_any();
            }
            view! {
                <TabRailDismissButton
                    aria_label=t_string!(i18n, terminal.close_tab)
                    on_click=Callback::new(move |()| {
                        close_terminal_tab.run(session_names.clone());
                    })
                >
                    <LucideIcon icon=icondata::LuX size=15 />
                </TabRailDismissButton>
            }
                .into_any()
        }}
    }
    .into_any()
}
