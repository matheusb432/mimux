use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, get_profiles_error_message, list_projects_error_message, use_i18n};
use mimux_ui_contracts::test_ids;

use super::{
    terminal_model::terminal_tabs::{project_matches_session, visible_tabs},
    terminal_state::{TerminalSessions, TerminalSessionsContext, terminal_status_label},
    ui::{
        add_project_action::{AddProjectAction, AddProjectActionPresentation},
        terminal_status::TerminalSessionStatusGlyph,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::{
        api::query::{
            GetProfilesRequestError, ListProjectsRequestError, invalidate_profile_queries,
            use_get_profiles, use_list_projects,
        },
        project_appearance::ProjectAppearanceMark,
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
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
        let open_tabs = terminal_sessions.with(TerminalSessions::names);
        visible_tabs(
            active_profile.map(mimux_models::Profile::projects),
            &projects,
            &open_tabs,
        )
    };
    view! {
        <Screen>
            <AppBar title=t_string!(i18n, terminal.title)>
                <div class="ml-auto flex items-center gap-1">
                    <AddProjectAction presentation=AddProjectActionPresentation::Header />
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
                    let profile_error = profiles_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| get_profiles_request_error_message(i18n.get_locale(), &error));
                    let project_error = projects_resource
                        .get()
                        .and_then(Result::err)
                        .map(|error| list_projects_request_error_message(
                            i18n.get_locale(),
                            &error,
                        ));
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
                    let profiles = profiles_resource.get();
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
                                                            app_navigation.terminal.terminal(target.clone());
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
                                                                    move || id.to_string()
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

fn get_profiles_request_error_message(locale: Locale, error: &GetProfilesRequestError) -> String {
    log_request_error("loading profiles for terminal picker failed", error);
    match error {
        EndpointApiError::Api { error, .. } => get_profiles_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn list_projects_request_error_message(locale: Locale, error: &ListProjectsRequestError) -> String {
    log_request_error("loading projects for terminal picker failed", error);
    match error {
        EndpointApiError::Api { error, .. } => list_projects_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request).to_owned()
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        ClientApiError::Transport => td_string!(locale, errors.client.transport).to_owned(),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
    }
}
