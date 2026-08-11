use leptos::prelude::*;
use mimux_models::SessionName;
use mimux_ui_contracts::test_ids;

use super::{
    TerminalSessionsContext, TerminalTarget,
    terminal_model::{project_matches_session, visible_tabs},
    ui::TerminalSessionStatusGlyph,
};
use crate::{
    app::use_app_navigation,
    entities::profiles::{
        ProjectAppearanceMark, invalidate_profile_queries, use_get_profiles, use_list_projects,
    },
    shared::ui::{
        AppBar, Button, ButtonSize, ButtonVariant, Chevron, Eyebrow, HeaderIconButton, IconTile,
        ListItemText, ListItemTextPresentation, ListRow, LucideIcon, Screen, ScreenBody,
        ScreenBodyPresentation, StatusState, StatusStateVariant,
    },
};

/// Lists profile and ad-hoc tabs and offers a new home-directory shell.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the picker keeps its one list-row rendering boundary next to the reactive resources it reads"
)]
pub fn TerminalPickerView() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let profiles_resource = use_get_profiles();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let projects_resource = use_list_projects();

    let visible = move || {
        let profiles = profiles_resource.get().and_then(Result::ok);
        let active_profile = profiles
            .as_ref()
            .and_then(mimux_models::Profiles::active_profile);
        let projects = projects_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default();
        let open_tabs = terminal_sessions.with(super::TerminalSessions::names);
        visible_tabs(
            active_profile.map(mimux_models::Profile::projects),
            &projects,
            &open_tabs,
        )
    };
    let label_for = move |id: SessionName| {
        terminal_sessions
            .with(|sessions| sessions.find(&id).map(|session| session.label.clone()))
            .unwrap_or_else(|| id.to_string())
    };
    // Display home until the server reports the shell's first working directory.
    let on_new_shell = move |()| {
        let Some(id) = new_shell_name() else {
            return;
        };
        app_navigation.terminal.terminal(TerminalTarget {
            name: id,
            cwd: None,
        });
    };

    view! {
        <Screen>
            <AppBar title="Terminal">
                <div class="ml-auto flex items-center gap-1">
                    <HeaderIconButton
                        aria_label="New shell"
                        disabled=Signal::derive(move || {
                            terminal_sessions.with(super::TerminalSessions::at_capacity)
                        })
                        on_click=Callback::new(move |()| on_new_shell(()))
                    >
                        <LucideIcon icon=icondata::LuPlus size=22 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label="Settings"
                        on_click=Callback::new(move |()| app_navigation.terminal.settings())
                    >
                        <LucideIcon icon=icondata::LuSettings size=21 />
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Eyebrow>"projects & shells"</Eyebrow>
                {move || {
                    profiles_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| {
                            let action: Children = Box::new(move || {
                                view! {
                                    <Button
                                        size=ButtonSize::Compact
                                        variant=ButtonVariant::AccentSubtle
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_queries();
                                        })
                                    >
                                        "Retry"
                                    </Button>
                                }
                                    .into_any()
                            });
                            view! {
                                <StatusState
                                    message=error.to_string()
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            }
                        })
                }}
                {move || {
                    let tabs = visible();
                    match profiles_resource.get() {
                        None if tabs.is_empty() => {
                            view! {
                                <StatusState
                                    message="Loading terminal sessions"
                                    variant=StatusStateVariant::Loading
                                />
                            }
                                .into_any()
                        }
                        Some(Err(_)) if tabs.is_empty() => ().into_any(),
                        _ => {
                            if tabs.is_empty() {
                                view! {
                                    <StatusState
                                        message="No tabs yet. Open a shell from the header."
                                        variant=StatusStateVariant::Empty
                                    />
                                }
                                    .into_any()
                            } else {
                                view! {
                                    <div class="overflow-hidden border-y border-line">
                                        <For
                                            each=move || tabs.clone()
                                            key=|tab| (tab.name.clone(), tab.is_open)
                                            let:tab
                                        >
                                            {
                                                let target = tab.name.clone();
                                                let id = tab.name.clone();
                                                let appearance_name = id.clone();
                                                let path_name = id.clone();
                                                let status_name = id.clone();
                                                let glyph_name = id.clone();
                                                let tab_name_attribute = id.clone();
                                                view! {
                                                    <ListRow
                                                        test_id=test_ids::SESSION_BUTTON.value()
                                                        data_tab_name=tab_name_attribute.to_string()
                                                        on_click=Callback::new(move |()| {
                                                            app_navigation
                                                                .terminal
                                                                .terminal(TerminalTarget {
                                                                    name: target.clone(),
                                                                    cwd: None,
                                                                });
                                                        })
                                                    >
                                                        {move || {
                                                            profiles_resource
                                                                .get()
                                                                .and_then(Result::ok)
                                                                .and_then(|profiles| {
                                                                    let projects = projects_resource
                                                                        .get()
                                                                        .and_then(Result::ok)?;
                                                                    let profile = profiles.active_profile()?;
                                                                    profile
                                                                        .projects()
                                                                        .iter()
                                                                        .find(|project| {
                                                                            project_matches_session(
                                                                                project,
                                                                                &projects,
                                                                                &appearance_name,
                                                                            )
                                                                        })
                                                                        .map(|project| project.appearance().clone())
                                                                })
                                                                .map_or_else(
                                                                    || {
                                                                        view! {
                                                                            <IconTile>
                                                                                <LucideIcon icon=icondata::LuSquareTerminal size=20 />
                                                                            </IconTile>
                                                                        }
                                                                            .into_any()
                                                                    },
                                                                    |appearance| {
                                                                        view! {
                                                                            <ProjectAppearanceMark appearance=appearance size=20 />
                                                                        }
                                                                            .into_any()
                                                                    },
                                                                )
                                                        }}
                                                        <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                                                            <span>
                                                                {
                                                                    let id = id.clone();
                                                                    move || label_for(id.clone())
                                                                }
                                                            </span>
                                                            <span>
                                                                {move || {
                                                                    let path = projects_resource
                                                                        .get()
                                                                        .and_then(Result::ok)
                                                                        .and_then(|projects| {
                                                                            projects
                                                                                .iter()
                                                                                .find(|project| {
                                                                                    project.mux_session_name().as_ref() == path_name.as_ref()
                                                                                })
                                                                                .map(|project| { project.path().display().to_string() })
                                                                        });
                                                                    if tab.is_open {
                                                                        let status = terminal_sessions
                                                                            .with(|sessions| {
                                                                                sessions
                                                                                    .find(&status_name)
                                                                                    .map(|session| session.status().label)
                                                                            })
                                                                            .unwrap_or_else(|| "Connecting".to_owned());
                                                                        path.map_or(
                                                                            status.clone(),
                                                                            |path| { format!("{path} \u{b7} {status}") },
                                                                        )
                                                                    } else {
                                                                        path.map_or_else(
                                                                            || "Project \u{b7} Ready".to_owned(),
                                                                            |path| { format!("{path} \u{b7} Ready") },
                                                                        )
                                                                    }
                                                                }}
                                                            </span>
                                                        </ListItemText>
                                                        {if tab.is_open {
                                                            view! { <TerminalSessionStatusGlyph name=glyph_name /> }
                                                                .into_any()
                                                        } else {
                                                            view! {
                                                                <span
                                                                    class="inline-flex shrink-0 text-faint"
                                                                    aria-hidden="true"
                                                                    title="Ready"
                                                                >
                                                                    <LucideIcon icon=icondata::LuCircleDashed size=16 />
                                                                </span>
                                                            }
                                                                .into_any()
                                                        }}
                                                        <Chevron />
                                                    </ListRow>
                                                }
                                            }
                                        </For>
                                    </div>
                                }
                                    .into_any()
                            }
                        }
                    }
                }}
            </ScreenBody>
        </Screen>
    }
}

fn new_shell_name() -> Option<SessionName> {
    let raw_name = format!("shell-{:016x}", js_sys::Math::random().to_bits());
    match SessionName::try_new(raw_name) {
        Ok(name) => Some(name),
        Err(error) => {
            web_sys::console::error_1(
                &format!("failed to construct generated shell name: {error}").into(),
            );
            None
        }
    }
}
