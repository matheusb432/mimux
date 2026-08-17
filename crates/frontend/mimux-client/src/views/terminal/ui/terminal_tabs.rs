//! Terminal tab-strip presentation and close controls.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        terminal_model::terminal_tabs::{project_matches_session, visible_tabs},
        terminal_state::{TerminalSessions, TerminalSessionsContext, terminal_status_label},
    },
    add_project_action::{AddProjectAction, AddProjectActionPresentation},
    terminal_status::{TerminalSessionStatusGlyph, TerminalSessionStatusGlyphPresentation},
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::{
        api::query::{use_get_profiles, use_list_projects},
        project_appearance::{ProjectAppearanceMark, ProjectAppearanceMarkPresentation},
    },
    shared::ui::{
        lucide_icon::LucideIcon,
        tab_rail::{
            TabRail, TabRailAction, TabRailActionTone, TabRailDismissButton, TabRailItem,
            TabRailItemTrigger, TabRailLabel,
        },
    },
};

/// Renders profile and open terminal tabs with active-session controls.
#[component]
pub(in crate::views::terminal) fn TerminalTabs() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let profiles_resource = use_get_profiles();
    let projects_resource = use_list_projects();
    let visible_terminal_tabs = move || {
        let profiles = profiles_resource.get().and_then(Result::ok);
        let active_profile = profiles
            .as_ref()
            .and_then(mimux_models::Profiles::active_profile);
        let projects = projects_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default();
        let open = terminal_sessions.with(TerminalSessions::names);
        visible_tabs(
            active_profile.map(mimux_models::Profile::projects),
            &projects,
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
            <For each=visible_terminal_tabs key=|tab| tab.name.clone() let:tab>
                <TerminalTab name=tab.name />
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

fn use_terminal_tab(name: SessionName) -> TerminalTabBindings {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let open_name = name.clone();
    let active_name = name;
    TerminalTabBindings {
        is_open: Memo::new(move |_| {
            terminal_sessions.with(|sessions| sessions.find(&open_name).is_some())
        }),
        is_active: Memo::new(move |_| {
            terminal_sessions_ctx
                .active_terminal
                .with(|active| active.as_ref() == Some(&active_name))
        }),
    }
}

#[component]
fn TerminalTab(name: SessionName) -> impl IntoView {
    let bindings = use_terminal_tab(name.clone());
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let tab_name = name;
    let terminal_to_close = tab_name.clone();

    view! {
        <TabRailItem
            test_id=test_ids::TERMINAL_TAB_ITEM.value()
            data_name=tab_name.to_string()
            active=is_active
            available=is_open
        >
            <TerminalTabTrigger name=tab_name.clone() />
            <TerminalTabClose name=terminal_to_close />
        </TabRailItem>
    }
}

#[component]
fn TerminalTabAppearance(name: SessionName) -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let projects_resource = use_list_projects();

    view! {
        {move || {
            profiles_resource
                .get()
                .and_then(Result::ok)
                .and_then(|profiles| {
                    let projects = projects_resource.get().and_then(Result::ok)?;
                    let profile = profiles.active_profile()?;
                    profile
                        .projects()
                        .iter()
                        .find(|project| { project_matches_session(project, &projects, &name) })
                        .map(|project| project.appearance().clone())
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
                                appearance=appearance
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
fn TerminalTabTrigger(name: SessionName) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let bindings = use_terminal_tab(name.clone());
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let terminal_to_open = name.clone();
    let label_name = name.clone();
    let status_name = name.clone();
    let accessible_name = name.clone();
    let accessible_status_name = name.clone();
    let label = move || {
        terminal_sessions
            .with(|sessions| {
                sessions
                    .find(&label_name)
                    .map(|session| session.name.to_string())
            })
            .unwrap_or_else(|| label_name.to_string())
    };
    let aria_label = Signal::derive(move || {
        let status = if is_open.get() {
            terminal_sessions
                .with(|sessions| {
                    sessions
                        .find(&accessible_status_name)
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
            aria_label=aria_label
            on_click=Callback::new(move |()| {
                app_navigation.terminal.terminal(terminal_to_open.clone());
            })
        >
            <TerminalTabAppearance name=name />
            <TabRailLabel>{label}</TabRailLabel>
            {move || {
                if !is_active.get() {
                    ().into_any()
                } else if is_open.get() {
                    view! {
                        <TerminalSessionStatusGlyph
                            name=status_name.clone()
                            size=14
                            presentation=TerminalSessionStatusGlyphPresentation::HideConnected
                        />
                    }
                        .into_any()
                } else {
                    view! {
                        <span
                            class="inline-flex shrink-0 text-faint"
                            aria-hidden="true"
                            title=t_string!(i18n, terminal_status.ready)
                        >
                            <LucideIcon icon=icondata::LuCircleDashed size=14 />
                        </span>
                    }
                        .into_any()
                }
            }}
        </TabRailItemTrigger>
    }
}

#[component]
fn TerminalTabClose(name: SessionName) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let bindings = use_terminal_tab(name.clone());
    let is_open = bindings.is_open;
    let is_active = bindings.is_active;
    let close_terminal_tab = Callback::new(move |terminal_to_close: SessionName| {
        let closed_active_terminal = terminal_sessions_ctx
            .active_terminal
            .with_untracked(|active| active.as_ref() == Some(&terminal_to_close));
        // Defer mutation until the handler unwinds; synchronous navigation disposes this reactive
        // scope reentrantly.
        spawn_local(async move {
            let next = terminal_sessions
                .try_update(|sessions| sessions.close(&terminal_to_close))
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
            let name = name.clone();
            if !is_active.get() || !is_open.get() {
                return ().into_any();
            }
            view! {
                <TabRailDismissButton
                    aria_label=t_string!(i18n, terminal.close_tab)
                    on_click=Callback::new(move |()| close_terminal_tab.run(name.clone()))
                >
                    <LucideIcon icon=icondata::LuX size=15 />
                </TabRailDismissButton>
            }
                .into_any()
        }}
    }
    .into_any()
}
