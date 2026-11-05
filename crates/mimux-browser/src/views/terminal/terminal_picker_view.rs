use std::collections::HashMap;

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{list_profiles_error_message, list_projects_error_message, use_i18n};
use mimux_models::{HostSession, Project, ProjectAppearance};
use mimux_ui_contracts::test_ids;

use super::{
    available_terminal_sessions::AvailableTerminalSessionsContext,
    home_tour, other_sessions_tour,
    profile_terminal_tabs::{ProfileTerminalTabsContext, persist_closed_terminals},
    terminal_activity::TerminalActivityContext,
    terminal_model::{
        project_sessions::project_for_session,
        terminal_tabs::{VisibleTerminalTab, visible_tabs},
    },
    terminal_state::{TerminalSessions, TerminalSessionsContext, TerminalStatus},
    ui::{
        manage_projects_action::ManageProjectsAction, profile_switcher::ProfileSwitcher,
        terminal_status::TerminalSessionStatusGlyph,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        error::log_error,
        grpc::RequestError,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize},
            chevron::Chevron,
            dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
            guided_tour::GuidedTourButton,
            header_icon_button::HeaderIconButton,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            list_row::ListRow,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        details::details_summary_row::DetailsSummaryRow,
        profiles::api::query::{invalidate_profile_queries, use_get_active_profile},
        projects::{
            active_projects,
            api::query::{invalidate_project_queries, use_list_projects},
            project_appearance::ProjectAppearanceMark,
        },
        settings::system_settings::SystemSettingsContext,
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
        let projects = active_projects(projects.get().and_then(Result::ok).unwrap_or_default());
        visible_tabs(
            profile.as_ref().map(mimux_models::Profile::projects),
            profile_tabs.tabs().as_ref(),
            Some(&profile_tabs.project_selections()),
            &projects,
            &available.session_names_or_empty(),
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
            <AppBar title title_visually_hidden=true>
                <div class="terminal-picker-heading">
                    <ProfileSwitcher />
                    <GuidedTourButton tour=home_tour::HOME_TOUR anchor=home_tour::GUIDE_ANCHOR />
                </div>
                <div class="terminal-picker-actions">
                    <crate::views::connections::computer_notice::CurrentComputerButton on_open=Callback::new(move |
                        ()|
                    {
                        navigation.settings.connections();
                    }) />
                    <ManageProjectsAction />
                    <HeaderIconButton
                        aria_label=t_string!(i18n, common.settings)
                        on_click=Callback::new(move |()| navigation.terminal.settings())
                    >
                        <LucideIcon icon=icondata::LuSettings size=20 />
                    </HeaderIconButton>
                </div>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Picker>
                <DetailsSummaryRow on_open=Callback::new(move |()| navigation.terminal.details()) />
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
                <div
                    class="terminal-picker-sessions"
                    data-tour=home_tour::MORE_PLACES_ANCHOR.value()
                >
                    <WorkspaceLink
                        attr:data-tour=home_tour::MANAGE_PROFILE_ANCHOR.value()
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
                    >
                        <OtherSessionsNoticeBadge projects />
                    </WorkspaceLink>
                    <WorkspaceLink
                        icon=icondata::LuFolderGit2
                        label=t_string!(i18n, workspace.projects).to_owned()
                        test_id=test_ids::PROJECTS_SETTINGS_ROW.value()
                        on_click=Callback::new(move |()| navigation.settings.projects())
                    />
                </div>
                <CloseAllTerminalTabs />
            </ScreenBody>
        </Screen>
    }
}

#[component]
fn CloseAllTerminalTabs() -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let toasts = expect_context::<ToastContext>();
    let open = RwSignal::new(false);
    let pending = RwSignal::new(false);
    let close = Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        let Some(tabs) = profile_tabs.tabs_untracked() else {
            return;
        };
        let names = tabs.sessions().cloned().collect::<Vec<_>>();
        if names.is_empty() {
            open.set(false);
            return;
        }
        let profile_id = tabs.profile_id();
        pending.set(true);
        let grpc_client = grpc_client.clone();
        spawn_local(async move {
            match persist_closed_terminals(&grpc_client, Some(profile_id), &names).await {
                Ok(()) => {
                    if profile_tabs.active_profile_id_untracked() == Some(profile_id) {
                        terminal_sessions.update(|sessions| {
                            sessions.close_sessions(&names);
                        });
                    }
                    open.try_set(false);
                }
                Err(error) => {
                    log_error("closing all profile project terminal tabs failed", error);
                    toasts.error(t_string!(i18n, project_sessions.close_failed).to_owned());
                }
            }
            pending.try_set(false);
        });
    });

    view! {
        <Show when=move || profile_tabs.tabs().is_some_and(|tabs| !tabs.tabs().is_empty())>
            <div class="terminal-picker-more">
                <ListRow
                    test_id="close-all-terminal-tabs"
                    disabled=Signal::derive(move || pending.get())
                    on_click=Callback::new(move |()| open.set(true))
                >
                    <LucideIcon icon=icondata::LuX size=18 />
                    <span class="terminal-picker-description">
                        {t_string!(i18n, terminal.close_all_tabs)}
                    </span>
                </ListRow>
            </div>
        </Show>
        <ConfirmationDialog open trigger_test_id="close-all-terminal-tabs">
            <ConfirmationDialogContent
                title=t_string!(i18n, terminal.close_all_tabs)
                description=t_string!(i18n, terminal.close_all_tabs_description)
                close_label=t_string!(i18n, common.close)
                close_disabled=Signal::derive(move || pending.get())
            >
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        tone=IconButtonTone::Danger
                        aria_label_signal=Signal::derive(move || {
                            t_string!(i18n, terminal.close_all_tabs)
                        })
                        aria_busy=Signal::derive(move || pending.get())
                        disabled=Signal::derive(move || pending.get())
                        on_click=close
                    >
                        <LucideIcon icon=icondata::LuX size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}

#[derive(Clone, Eq, PartialEq)]
struct ProfileProjectListEntry {
    name: HostSession,
    activation_name: HostSession,
    session_names: Vec<HostSession>,
    label: String,
    appearance: ProjectAppearance,
}

#[component]
fn ProfileProjectList(
    tabs: Memo<Vec<VisibleTerminalTab>>,
    projects: LocalResource<Result<Vec<Project>, RequestError>>,
    on_select: Callback<HostSession>,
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
        <div class="terminal-picker-entries">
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
    on_select: Callback<HostSession>,
) -> impl IntoView {
    let target = entry.activation_name.clone();
    view! {
        <ListRow
            attr:data-tour=home_tour::PROJECT_ANCHOR.value()
            test_id=test_ids::SESSION_BUTTON.value()
            data_tab_name=entry.name.to_string()
            on_click=Callback::new(move |()| on_select.run(target.clone()))
        >
            <ProjectAppearanceMark appearance=entry.appearance size=20 />
            <span class="terminal-picker-label">{entry.label}</span>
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
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <ListRow on_click test_id=test_id.unwrap_or_default()>
            <LucideIcon icon size=18 />
            <span class="terminal-picker-description">{label}</span>
            {children.map(|children| children())}
            <Chevron />
        </ListRow>
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct OtherSessionNotices {
    count: usize,
    failing: bool,
}

/// Counts open sessions outside every project that failed or have unviewed activity.
#[component]
fn OtherSessionsNoticeBadge(
    projects: LocalResource<Result<Vec<Project>, RequestError>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let terminal = expect_context::<TerminalSessionsContext>();
    let activity = expect_context::<TerminalActivityContext>();
    let notices = Memo::new(move |_| {
        let Some(Ok(projects)) = projects.get() else {
            return OtherSessionNotices::default();
        };
        let selected = activity.selected();
        terminal.sessions.with(|sessions| {
            sessions
                .sessions()
                .iter()
                .filter(|session| {
                    selected.as_ref() != Some(&session.name)
                        && project_for_session(&projects, &session.name).is_none()
                })
                .fold(OtherSessionNotices::default(), |notices, session| {
                    let failed = session.status() == TerminalStatus::Failed;
                    let pending = activity.has_pending(std::slice::from_ref(&session.name));
                    OtherSessionNotices {
                        count: notices.count + usize::from(failed || pending),
                        failing: notices.failing || failed,
                    }
                })
        })
    });
    view! {
        <span
            role="status"
            data-testid=test_ids::TERMINAL_NOTICE_BADGE.value()
            aria-label=move || {
                t_string!(i18n, terminal_activity.notice_count, count = notices.get().count)
            }
            class="terminal-notice-badge"
            data-hidden=move || (notices.get().count == 0).to_string()
            data-failing=move || notices.get().failing.to_string()
        >
            {move || notices.get().count}
        </span>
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
        let mut names = available.session_names_or_empty();
        names.extend(sessions.sessions.with(TerminalSessions::names));
        names.retain(|name| name.host().is_none());
        names.sort_by(|a, b| a.name().as_ref().cmp(b.name().as_ref()));
        names.dedup();
        names.retain(|name| project_for_session(&projects, name).is_none());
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
                guide=other_sessions_tour::OTHER_SESSIONS_TOUR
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
                <div data-tour=other_sessions_tour::LIST_ANCHOR.value()>
                    <For each=move || names.get() key=Clone::clone let:name>
                        <OtherSessionRow name />
                    </For>
                </div>
            </ScreenBody>
        </Screen>
    }
}

/// Lists a session outside every project under the label its tab would show.
#[component]
fn OtherSessionRow(name: HostSession) -> impl IntoView {
    let navigation = use_app_navigation();
    let title_mode = expect_context::<SystemSettingsContext>().terminal_tab_title_mode();
    let activity = expect_context::<TerminalActivityContext>();
    let target = name.clone();
    let data_tab_name = name.to_string();
    let label = move || {
        title_mode
            .get()
            .label(&name.to_string(), activity.title(&name).as_ref())
    };
    view! {
        <ListRow
            attr:data-tour=other_sessions_tour::SESSION_ANCHOR.value()
            test_id=test_ids::SESSION_BUTTON.value()
            data_tab_name
            on_click=Callback::new(move |()| {
                navigation.terminal.terminal(target.clone());
            })
        >
            <LucideIcon icon=icondata::LuSquareTerminal size=20 />
            <span class="terminal-picker-label terminal-picker-session-label">{label}</span>
            <Chevron />
        </ListRow>
    }
}
