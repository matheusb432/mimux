use std::collections::HashMap;

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{list_profiles_error_message, list_projects_error_message, use_i18n};
use mimux_models::{Project, ProjectAppearance, SessionName};
use mimux_ui_contracts::test_ids;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_model::{
        project_sessions::project_for_session,
        terminal_tabs::{VisibleTerminalTab, visible_tabs},
    },
    terminal_state::{TerminalSessions, TerminalSessionsContext},
    ui::{
        manage_projects_action::ManageProjectsAction, profile_switcher::ProfileSwitcher,
        terminal_status::TerminalSessionStatusGlyph,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::RequestError,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize},
            chevron::Chevron,
            header_icon_button::HeaderIconButton,
            list_row::ListRow,
            lucide_icon::LucideIcon,
            page_title::PageTitleHelp,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        profiles::api::query::{invalidate_profile_queries, use_get_active_profile},
        projects::{
            api::query::{invalidate_project_queries, use_list_projects},
            enabled_projects,
            project_appearance::ProjectAppearanceMark,
        },
    },
};

/// The active profile's workspace, with projects as the primary entry points.
#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the profile workspace keeps its resource states and navigation actions in one screen"
)]
pub(crate) fn TerminalPickerView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let profile = use_get_active_profile();
    let projects = use_list_projects();
    let sessions = expect_context::<TerminalSessionsContext>().sessions;
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let project_tabs = Memo::new(move |_| {
        let profile = profile.get().and_then(Result::ok).flatten();
        let projects = enabled_projects(projects.get().and_then(Result::ok).unwrap_or_default());
        visible_tabs(
            profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs.tabs().as_ref(),
            Some(&profile_tabs.project_selections()),
            &projects,
            &available
                .session_names()
                .and_then(Result::ok)
                .unwrap_or_default(),
            &sessions.with(TerminalSessions::names),
        )
        .into_iter()
        .filter(|tab| tab.project_id.is_some())
        .collect::<Vec<_>>()
    });
    let title = Signal::derive(move || {
        profile.get().and_then(Result::ok).flatten().map_or_else(
            || t_string!(i18n, workspace.projects).to_owned(),
            |profile| profile.name().to_string(),
        )
    });
    let loading = move || profile.get().is_none() || projects.get().is_none();
    let error = Memo::new(move |_| {
        use crate::shared::grpc::report_request_error;
        profile
            .get()
            .and_then(Result::err)
            .map(|error| {
                report_request_error(
                    "loading workspace profile",
                    i18n.get_locale(),
                    &error,
                    list_profiles_error_message,
                )
            })
            .or_else(|| {
                projects.get().and_then(Result::err).map(|error| {
                    report_request_error(
                        "loading workspace projects",
                        i18n.get_locale(),
                        &error,
                        list_projects_error_message,
                    )
                })
            })
    });
    view! {
        <Screen>
            <AppBar
                title
                title_help=PageTitleHelp {
                    label: t_string!(i18n, workspace.profile_projects_help).into(),
                    text: t_string!(i18n, workspace.profile_projects_help).into(),
                }
            >
                <div class="ml-auto flex items-center gap-1">
                    <super::ui::terminal_tab_status::TerminalNoticeBadge />
                    <ProfileSwitcher />
                    <ManageProjectsAction />
                    <HeaderIconButton
                        aria_label=t_string!(i18n, workspace.new_project)
                        on_click=Callback::new(move |()| navigation.settings.project_create())
                    >
                        <LucideIcon icon=icondata::LuPlus size=22 />
                    </HeaderIconButton>
                    <HeaderIconButton
                        aria_label=t_string!(i18n, common.settings)
                        on_click=Callback::new(move |()| navigation.terminal.settings())
                    >
                        <LucideIcon icon=icondata::LuSettings size=20 />
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Show when=loading>
                    <StatusState
                        message=t_string!(i18n, terminal.loading_sessions)
                        variant=StatusStateVariant::Loading
                    />
                </Show>
                {move || {
                    error
                        .get()
                        .map(|message| {
                            view! {
                                <StatusState
                                    message
                                    variant=StatusStateVariant::Error
                                    action=Some(
                                        Box::new(move || {
                                            view! {
                                                <Button
                                                    size=ButtonSize::Compact
                                                    on_click=Callback::new(move |()| {
                                                        invalidate_profile_queries();
                                                        invalidate_project_queries();
                                                        available.refetch();
                                                    })
                                                >
                                                    {t_string!(i18n, common.retry)}
                                                </Button>
                                            }
                                                .into_any()
                                        }),
                                    )
                                />
                            }
                        })
                }}
                <Show when=move || {
                    !loading() && error.get().is_none() && project_tabs.get().is_empty()
                }>
                    <StatusState message=t_string!(i18n, workspace.no_projects) />
                </Show>
                <ProfileProjectList
                    tabs=project_tabs
                    projects
                    on_select=Callback::new(move |target| {
                        navigation.terminal.terminal(target);
                    })
                />
                <div class="mt-6 [&>.list-row]:border-b-0">
                    <WorkspaceLink
                        icon=icondata::LuSlidersHorizontal
                        label=t_string!(i18n, workspace.profile_settings).to_owned()
                        on_click=Callback::new(move |()| {
                            if let Some(profile) = profile
                                .get_untracked()
                                .and_then(Result::ok)
                                .flatten()
                            {
                                navigation.settings.profile(profile.id());
                            }
                        })
                    />
                    <WorkspaceLink
                        icon=icondata::LuFolderOpen
                        label=t_string!(i18n, workspace.browse_files).to_owned()
                        test_id=test_ids::FILES_TAB_BUTTON.value()
                        on_click=Callback::new(move |()| navigation.files.browse())
                    />
                    <WorkspaceLink
                        icon=icondata::LuSquareTerminal
                        label=t_string!(i18n, workspace.other_sessions).to_owned()
                        on_click=Callback::new(move |()| navigation.terminal.other_sessions())
                    />
                    <WorkspaceLink
                        icon=icondata::LuLayers
                        label=t_string!(i18n, workspace.profiles).to_owned()
                        test_id=test_ids::PROFILES_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| navigation.settings.profiles())
                    />
                </div>
            </ScreenBody>
        </Screen>
    }
}

#[derive(Clone, Eq, PartialEq)]
struct ProfileProjectListEntry {
    name: SessionName,
    activation_name: SessionName,
    session_names: Vec<SessionName>,
    label: String,
    appearance: ProjectAppearance,
}

#[component]
fn ProfileProjectList(
    tabs: Memo<Vec<VisibleTerminalTab>>,
    projects: LocalResource<Result<Vec<Project>, RequestError>>,
    on_select: Callback<SessionName>,
) -> impl IntoView {
    let entries = Memo::new(move |_| {
        let tabs = tabs.get();
        projects.with(|projects| {
            projects
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map_or_else(Vec::new, |projects| {
                    profile_project_list_entries(tabs, projects)
                })
        })
    });

    view! {
        <div class="contents">
            <For each=move || entries.get() key=|entry| entry.name.clone() let:entry>
                <ProfileProjectRow entry on_select />
            </For>
        </div>
    }
}

fn profile_project_list_entries(
    tabs: Vec<VisibleTerminalTab>,
    projects: &[Project],
) -> Vec<ProfileProjectListEntry> {
    let projects_by_id = projects
        .iter()
        .map(|project| (project.id(), project))
        .collect::<HashMap<_, _>>();
    tabs.into_iter()
        .filter_map(|tab| {
            let project = projects_by_id.get(tab.project_id.as_ref()?).copied()?;
            Some(ProfileProjectListEntry {
                name: tab.name,
                activation_name: tab.activation_name,
                session_names: tab.session_names,
                label: project.display_name().to_string(),
                appearance: project.appearance().clone(),
            })
        })
        .collect()
}

#[component]
fn ProfileProjectRow(
    entry: ProfileProjectListEntry,
    on_select: Callback<SessionName>,
) -> impl IntoView {
    let target = entry.activation_name.clone();
    view! {
        <ListRow
            test_id=test_ids::SESSION_BUTTON.value()
            data_tab_name=entry.name.to_string()
            on_click=Callback::new(move |()| on_select.run(target.clone()))
        >
            <ProjectAppearanceMark appearance=entry.appearance size=20 />
            <span class="min-w-0 flex-1 truncate text-left">{entry.label}</span>
            <TerminalSessionStatusGlyph names=entry.session_names selected=entry.activation_name />
            <Chevron />
        </ListRow>
    }
}

#[component]
fn WorkspaceLink(
    icon: icondata::Icon,
    label: String,
    on_click: Callback<()>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <ListRow on_click test_id=test_id.unwrap_or_default()>
            <LucideIcon icon size=18 />
            <span class="min-w-0 flex-1 text-left">{label}</span>
            <Chevron />
        </ListRow>
    }
}

#[component]
pub(crate) fn OtherSessionsView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let projects = use_list_projects();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let sessions = expect_context::<TerminalSessionsContext>();
    let names = Memo::new(move |_| {
        let projects = projects.get().and_then(Result::ok).unwrap_or_default();
        let available = available
            .session_names()
            .and_then(Result::ok)
            .unwrap_or_default();
        let mut names = available.clone();
        names.extend(sessions.sessions.with(TerminalSessions::names));
        names.sort_by(|a, b| a.as_ref().cmp(b.as_ref()));
        names.dedup();
        names.retain(|name| project_for_session(&projects, &available, name).is_none());
        names
    });
    let loading = move || projects.get().is_none() || available.session_names().is_none();
    let failed = move || {
        projects.get().is_some_and(|result| result.is_err())
            || available
                .session_names()
                .is_some_and(|result| result.is_err())
    };
    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, workspace.other_sessions)
                on_back=Callback::new(move |()| navigation.terminal.picker())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <Show when=loading>
                    <StatusState
                        message=t_string!(i18n, terminal.loading_sessions)
                        variant=StatusStateVariant::Loading
                    />
                </Show>
                <Show when=failed>
                    <StatusState
                        message=t_string!(i18n, terminal_errors.connection_failed)
                        variant=StatusStateVariant::Error
                        action=Some(
                            Box::new(move || {
                                view! {
                                    <Button
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_project_queries();
                                            available.refetch();
                                        })
                                    >
                                        {t_string!(i18n, common.retry)}
                                    </Button>
                                }
                                    .into_any()
                            }),
                        )
                    />
                </Show>
                <Show when=move || !loading() && !failed() && names.get().is_empty()>
                    <StatusState message=t_string!(i18n, workspace.no_sessions) />
                </Show>
                <For each=move || names.get() key=Clone::clone let:name>
                    {
                        let target = name.clone();
                        view! {
                            <ListRow
                                test_id=test_ids::SESSION_BUTTON.value()
                                data_tab_name=name.to_string()
                                on_click=Callback::new(move |()| {
                                    navigation.terminal.terminal(target.clone());
                                })
                            >
                                <LucideIcon icon=icondata::LuSquareTerminal size=20 />
                                <span class="min-w-0 flex-1 truncate text-left font-mono">
                                    {name.to_string()}
                                </span>
                                <Chevron />
                            </ListRow>
                        }
                    }
                </For>
            </ScreenBody>
        </Screen>
    }
}
