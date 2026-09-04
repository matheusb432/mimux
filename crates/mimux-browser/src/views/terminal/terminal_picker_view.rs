use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{list_profiles_error_message, list_projects_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_model::terminal_tabs::visible_tabs,
    terminal_state::{TerminalSessions, TerminalSessionsContext, terminal_status_label},
    ui::{
        add_project_action::{AddProjectAction, AddProjectActionPresentation},
        profile_switcher::ProfileSwitcher,
        terminal_status::TerminalSessionStatusGlyph,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        profiles::api::query::{invalidate_profile_queries, use_get_active_profile},
        projects::{
            api::query::{invalidate_project_queries, use_list_projects},
            enabled_projects,
        },
    },
    shared::{
        grpc::report_request_error,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize, ButtonVariant},
            chevron::Chevron,
            eyebrow::Eyebrow,
            header_icon_button::HeaderIconButton,
            icon_tile::IconTile,
            list_item_text::{ListItemText, ListItemTextPresentation},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::project_appearance::ProjectAppearanceMark,
};

/// Lists profile sessions and open direct-session tabs.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the picker keeps its one list-row rendering boundary next to the reactive resources it reads"
)]
pub(crate) fn TerminalPickerView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let active_profile_resource = use_get_active_profile();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let projects_resource = use_list_projects();
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();

    let visible = move || {
        let active_profile = active_profile_resource.get().and_then(Result::ok).flatten();
        let projects = enabled_projects(
            projects_resource
                .get()
                .and_then(Result::ok)
                .unwrap_or_default(),
        );
        let open_tabs = terminal_sessions.with(TerminalSessions::names);
        let available_session_names = available_terminal_sessions
            .session_names()
            .and_then(Result::ok)
            .unwrap_or_default();
        visible_tabs(
            active_profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs.tabs().as_ref(),
            Some(&profile_tabs.project_selections()),
            &projects,
            &available_session_names,
            &open_tabs,
        )
    };
    view! {
        <Screen>
            <AppBar title=t_string!(i18n, terminal.title)>
                <div class="ml-auto flex items-center gap-1">
                    <AddProjectAction presentation=AddProjectActionPresentation::Header />
                    <ProfileSwitcher />
                    <HeaderIconButton
                        aria_label=t_string!(i18n, common.settings)
                        on_click=Callback::new(move |()| app_navigation.terminal.settings())
                    >
                        <LucideIcon icon=icondata::LuSettings size=21 />
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Eyebrow>{move || t_string!(i18n, terminal.projects)}</Eyebrow>
                {move || {
                    let profile_error = active_profile_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| {
                            report_request_error(
                                "loading profiles for terminal picker failed",
                                i18n.get_locale(),
                                &error,
                                list_profiles_error_message,
                            )
                        });
                    let project_error = projects_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| {
                            report_request_error(
                                "loading projects for terminal picker failed",
                                i18n.get_locale(),
                                &error,
                                list_projects_error_message,
                            )
                        });
                    profile_error
                        .or(project_error)
                        .map(|message| {
                            let action: Children = Box::new(move || {
                                view! {
                                    <Button
                                        size=ButtonSize::Compact
                                        variant=ButtonVariant::AccentSubtle
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_queries();
                                            invalidate_project_queries();
                                        })
                                    >
                                        {move || t_string!(i18n, common.retry)}
                                    </Button>
                                }
                                    .into_any()
                            });
                            view! {
                                <StatusState
                                    message
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            }
                        })
                }}
                {move || {
                    let tabs = visible();
                    let profiles = active_profile_resource.get();
                    let projects = projects_resource.get();
                    match (profiles, projects) {
                        (None, _) | (_, None) if tabs.is_empty() => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, terminal.loading_sessions)
                                    variant=StatusStateVariant::Loading
                                />
                            }
                                .into_any()
                        }
                        (Some(Err(_)), _) | (_, Some(Err(_))) if tabs.is_empty() => ().into_any(),
                        _ => {
                            if tabs.is_empty() {
                                view! {
                                    <StatusState
                                        message=t_string!(i18n, terminal.empty_sessions)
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
                                                let target = tab.activation_name.clone();
                                                let id = tab.name.clone();
                                                let project_id = tab.project_id.clone();
                                                let appearance_project_id = project_id.clone();
                                                let path_project_id = project_id.clone();
                                                let status_name = tab.activation_name.clone();
                                                let glyph_name = tab.activation_name.clone();
                                                let tab_name_attribute = id.clone();
                                                view! {
                                                    <ListRow
                                                        test_id=test_ids::SESSION_BUTTON.value()
                                                        data_tab_name=tab_name_attribute.to_string()
                                                        on_click=Callback::new(move |()| {
                                                            app_navigation.terminal.terminal(target.clone());
                                                        })
                                                    >
                                                        {move || {
                                                            projects_resource
                                                                .get()
                                                                .and_then(Result::ok)
                                                                .and_then(|projects| {
                                                                    appearance_project_id
                                                                        .as_ref()
                                                                        .and_then(|project_id| {
                                                                            projects
                                                                                .iter()
                                                                                .find(|project| project.id() == project_id)
                                                                                .map(|project| project.appearance().clone())
                                                                        })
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
                                                                    move || id.to_string()
                                                                }
                                                            </span>
                                                            <span>
                                                                {move || {
                                                                    let path = projects_resource
                                                                        .get()
                                                                        .and_then(Result::ok)
                                                                        .and_then(|projects| {
                                                                            enabled_projects(projects)
                                                                                .iter()
                                                                                .find(|project| {
                                                                                    path_project_id
                                                                                        .as_ref()
                                                                                        .is_some_and(|project_id| { project.id() == project_id })
                                                                                })
                                                                                .map(|project| project.path().to_string())
                                                                        });
                                                                    if tab.is_open {
                                                                        let status = terminal_sessions
                                                                            .with(|sessions| {
                                                                                sessions
                                                                                    .find(&status_name)
                                                                                    .map(|session| {
                                                                                        terminal_status_label(i18n.get_locale(), session.status())
                                                                                    })
                                                                            })
                                                                            .unwrap_or_else(|| {
                                                                                t_string!(i18n, terminal_status.connecting).to_owned()
                                                                            });
                                                                        path.map_or(
                                                                            status.clone(),
                                                                            |path| {
                                                                                td_string!(
                                                                                    i18n.get_locale(),
                                                                                    terminal.project_status,
                                                                                    project = path.as_str(),
                                                                                    status = status.as_str()
                                                                                )
                                                                            },
                                                                        )
                                                                    } else {
                                                                        let ready = t_string!(i18n, terminal_status.ready);
                                                                        path.map_or_else(
                                                                            || {
                                                                                td_string!(
                                                                                    i18n.get_locale(),
                                                                                    terminal.project_status,
                                                                                    project = t_string!(i18n, terminal.project),
                                                                                    status = ready
                                                                                )
                                                                            },
                                                                            |path| {
                                                                                td_string!(
                                                                                    i18n.get_locale(),
                                                                                    terminal.project_status,
                                                                                    project = path.as_str(),
                                                                                    status = ready
                                                                                )
                                                                            },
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
                                                                    title=t_string!(i18n, terminal_status.ready)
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
