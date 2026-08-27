use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{create_project_mux_session_confirmation, terminal_rejection_message, use_i18n};
use mimux_models::{Project, SessionName};
use mimux_wire::terminal::TerminalRejection;

use super::{
    api::create_project_mux_session,
    terminal_session_renderer_host::TerminalSessionRendererHost,
    terminal_session_state::TerminalSessionState,
    terminal_state::{
        MissingSessionDialogState, SessionGeneration, TerminalFailure, TerminalSession,
        TerminalSessionsContext, TerminalStatus, terminal_failure_message, terminal_status_label,
    },
    ui::{
        project_session_creator::{ProjectSessionCreator, provide_project_session_creator},
        terminal_command_palette::provide_terminal_command_palette,
        terminal_floating_actions::TerminalFloatingActions,
        terminal_keybar::TerminalKeybar,
        terminal_keyboard_directional_control::TerminalKeyboardDirectionalControl,
        terminal_scroll_joystick::TerminalScrollJoystick,
        terminal_selection_interaction::TerminalSelectionInteraction,
        terminal_status::TerminalStatusGlyph,
        terminal_tabs::TerminalTabs,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        projects::{api::query::use_list_projects, enabled_projects},
        terminal_settings::{
            terminal_settings_model::{TerminalFontSize, TerminalSettings, TerminalTheme},
            terminal_settings_storage::TerminalSettingsContext,
        },
    },
    shared::{
        grpc::log_request_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
            lucide_icon::LucideIcon,
            screen::TerminalScreen,
            status_state::StatusState,
        },
    },
};

fn use_terminal_workspace(route_target: Memo<Option<SessionName>>) {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let app_navigation = use_app_navigation();

    Effect::new(move |_| {
        let Some(target) = route_target.get() else {
            app_navigation.terminal.cancel_pending();
            terminal_sessions_ctx.active_terminal.set(None);
            return;
        };
        let target_is_active = terminal_sessions_ctx
            .active_terminal
            .with_untracked(|active| active.as_ref() == Some(&target));
        if !target_is_active {
            app_navigation.terminal.terminal(target);
        }
    });
}

/// Owns every open terminal renderer and socket for the lifetime of the page process.
#[component]
pub(crate) fn TerminalWorkspace(
    terminal_route: Memo<bool>,
    route_target: Memo<Option<SessionName>>,
) -> impl IntoView {
    use_terminal_workspace(route_target);

    view! {
        <>
            <div class:hidden=move || !terminal_route.get()>
                <TerminalLayout />
            </div>
            <MissingMuxSessionDialog />
        </>
    }
}

#[component]
fn MissingMuxSessionDialog() -> impl IntoView {
    let i18n = use_i18n();
    let dialog_state = expect_context::<TerminalSessionsContext>().missing_session_dialog;
    let projects_resource = use_list_projects();

    view! {
        <ConfirmationDialog open=dialog_state
            .open_signal()>
            {move || {
                let Some(session_name) = dialog_state.session_name() else {
                    return ().into_any();
                };
                let project = projects_resource
                    .get()
                    .and_then(Result::ok)
                    .and_then(|projects| {
                        enabled_projects(projects)
                            .into_iter()
                            .find(|project| {
                                project.mux_session_name().as_ref() == session_name.as_ref()
                            })
                    });
                if let Some(project) = project {
                    view! { <MissingProjectMuxSessionDialogContent project dialog_state /> }
                        .into_any()
                } else {
                    let description = if projects_resource.get().is_none() {
                        t_string!(i18n, terminal.missing_session_project_loading).to_owned()
                    } else {
                        terminal_rejection_message(
                            i18n.get_locale(),
                            &TerminalRejection::SessionNotFound {
                                session_name,
                            },
                        )
                    };
                    view! {
                        <ConfirmationDialogContent
                            title=t_string!(i18n, terminal.missing_session_title)
                            description
                        >
                            <DialogActions>
                                <Button
                                    variant=ButtonVariant::Secondary
                                    on_click=Callback::new(move |()| dialog_state.dismiss())
                                >
                                    {move || t_string!(i18n, common.close)}
                                </Button>
                            </DialogActions>
                        </ConfirmationDialogContent>
                    }
                        .into_any()
                }
            }}
        </ConfirmationDialog>
    }
}

#[component]
fn MissingProjectMuxSessionDialogContent(
    project: Project,
    dialog_state: MissingSessionDialogState,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let creating = RwSignal::new(false);
    let project_id = project.id().clone();
    let session_name = SessionName::from(project.mux_session_name().clone());
    let description = create_project_mux_session_confirmation(
        i18n.get_locale(),
        project.display_name().as_ref(),
        project.mux_session_name().as_ref(),
    );
    let create = Callback::new(move |()| {
        if creating.get_untracked() {
            return;
        }
        creating.set(true);
        let grpc_client = grpc_client.clone();
        let project_id = project_id.clone();
        let session_name = session_name.clone();
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let result = create_project_mux_session::create_project_mux_session(
                &grpc_client,
                &project_id,
                &session_name,
            )
            .await;
            creating.set(false);
            match result {
                Ok(()) => {
                    dialog_state.dismiss();
                    terminal_sessions_ctx.retry_terminal(&session_name);
                    app_navigation.terminal.terminal(session_name);
                }
                Err(error) => {
                    log_request_error(
                        "creating a managed project multiplexer session failed",
                        &error,
                    );
                    toasts.error(
                        td_string!(locale, terminal_errors.create_session_failed).to_owned(),
                    );
                }
            }
        });
    });
    let pending = Signal::derive(move || creating.get());

    view! {
        <ConfirmationDialogContent
            title=t_string!(i18n, terminal.missing_project_session_title)
            description
        >
            <DialogActions>
                <Button
                    variant=ButtonVariant::Secondary
                    disabled=pending
                    on_click=Callback::new(move |()| dialog_state.dismiss())
                >
                    {move || t_string!(i18n, common.cancel)}
                </Button>
                <Button loading=pending on_click=create>
                    {move || t_string!(i18n, terminal.create_session)}
                </Button>
            </DialogActions>
        </ConfirmationDialogContent>
    }
}

/// Keeps terminal navigation and interaction chrome mounted while route focus changes.
#[component]
fn TerminalLayout() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let renderer_mount_settings =
        Memo::new(move |_| terminal_settings.settings.with(|settings| settings.into()));
    let persistent_terminal_sessions = move || {
        let renderer_mount_settings = renderer_mount_settings.get();
        terminal_sessions.with(|sessions| {
            sessions
                .sessions()
                .iter()
                .cloned()
                .map(|session| PersistentTerminalSessionMount {
                    session,
                    renderer_mount_settings,
                })
                .collect::<Vec<_>>()
        })
    };
    let selection_interaction = TerminalSelectionInteraction::new(
        terminal_sessions_ctx,
        expect_context::<ToastContext>(),
        i18n.get_locale_untracked(),
    );
    provide_context(selection_interaction);
    provide_project_session_creator();
    provide_terminal_command_palette();

    view! {
        <TerminalScreen>
            {move || {
                terminal_sessions_ctx
                    .active_terminal
                    .get()
                    .is_none()
                    .then(|| {
                        view! {
                            <div class="order-2 flex-1 min-h-0">
                                <StatusState message=t_string!(
                                    i18n, terminal.session_not_specified
                                ) />
                            </div>
                        }
                    })
            }}
            <Show when=move || terminal_sessions_ctx.active_terminal.get().is_some() fallback=|| ()>
                <TerminalTabs />
            </Show> <ProjectSessionCreator />
            <For
                each=persistent_terminal_sessions
                key=|mount| {
                    (
                        mount.session.name.clone(),
                        mount.session.generation,
                        mount.renderer_mount_settings.font_size.as_px(),
                        mount.renderer_mount_settings.terminal_theme.id(),
                    )
                }
                let:mount
            >
                <PersistentTerminalSession session=mount.session />
            </For>
            <Show when=move || terminal_sessions_ctx.active_terminal.get().is_some() fallback=|| ()>
                <ActiveTerminalChrome />
            </Show>
        </TerminalScreen>
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TerminalRendererMountSettings {
    font_size: TerminalFontSize,
    terminal_theme: TerminalTheme,
}

impl From<&TerminalSettings> for TerminalRendererMountSettings {
    fn from(settings: &TerminalSettings) -> Self {
        Self {
            font_size: settings.font_size(),
            terminal_theme: settings.terminal_theme(),
        }
    }
}

#[derive(Clone)]
struct PersistentTerminalSessionMount {
    session: TerminalSession,
    renderer_mount_settings: TerminalRendererMountSettings,
}

struct PersistentTerminalSessionBindings {
    name: SessionName,
    generation: SessionGeneration,
    is_active: Memo<bool>,
    on_ended: Callback<()>,
    on_missing: Callback<SessionName>,
}

fn use_persistent_terminal_session(session: TerminalSession) -> PersistentTerminalSessionBindings {
    let terminal_session_state = TerminalSessionState::new();
    provide_context(terminal_session_state);
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let name = session.name;
    let generation = session.generation;
    let active_name = name.clone();

    let is_active = Memo::new(move |_| {
        terminal_sessions_ctx
            .active_terminal
            .with(|active| active.as_ref() == Some(&active_name))
    });

    let activation_selection = selection_interaction.clone();
    Effect::new(move |was_active| {
        let active_now = is_active.get();
        if !active_now && was_active == Some(true) {
            terminal_sessions_ctx.deactivate(generation);
        }
        if active_now && was_active != Some(true) {
            terminal_sessions_ctx.activate(generation);
            spawn_local(async move {
                TimeoutFuture::new(0).await;
                terminal_sessions_ctx.refit_and_restore_keyboard_focus(generation);
            });
        } else if !active_now && was_active == Some(true) {
            activation_selection.suspend();
        }
        active_now
    });

    let ended_name = name.clone();
    let on_ended = Callback::new(move |()| {
        let was_active = terminal_sessions_ctx
            .active_terminal
            .with_untracked(|active| active.as_ref() == Some(&ended_name));
        let closed = terminal_sessions.try_update(|sessions| {
            let current_generation = sessions.find(&ended_name).map(|session| session.generation);
            if current_generation == Some(generation) {
                (
                    true,
                    sessions.close_sessions(std::slice::from_ref(&ended_name)),
                )
            } else {
                (false, None)
            }
        });
        let Some((true, next)) = closed else {
            return;
        };
        if !was_active {
            return;
        }
        match next {
            Some(name) => app_navigation.terminal.terminal(name),
            None => app_navigation.terminal.picker(),
        }
    });
    let missing_name = name.clone();
    let on_missing = Callback::new(move |reported_name: SessionName| {
        if reported_name != missing_name {
            return;
        }
        let was_active = terminal_sessions_ctx
            .active_terminal
            .with_untracked(|active| active.as_ref() == Some(&missing_name));
        let failure_recorded = terminal_sessions
            .try_update(|sessions| {
                sessions.set_failure(
                    &missing_name,
                    generation,
                    TerminalFailure::Rejected(TerminalRejection::SessionNotFound {
                        session_name: missing_name.clone(),
                    }),
                )
            })
            .unwrap_or(false);
        if failure_recorded && was_active {
            terminal_sessions_ctx
                .missing_session_dialog
                .show(missing_name.clone());
        }
    });

    PersistentTerminalSessionBindings {
        name,
        generation,
        is_active,
        on_ended,
        on_missing,
    }
}

/// Keeps one renderer host mounted while route focus changes.
#[component]
fn PersistentTerminalSession(session: TerminalSession) -> impl IntoView {
    let bindings = use_persistent_terminal_session(session);
    let name = bindings.name;
    let is_active = bindings.is_active;
    view! {
        <div class:contents=move || is_active.get() class:hidden=move || !is_active.get()>
            <TerminalSessionRendererHost
                session_name=name
                generation=bindings.generation
                on_ended=bindings.on_ended
                on_missing=bindings.on_missing
            />
        </div>
    }
}

#[component]
fn ActiveTerminalChrome() -> impl IntoView {
    view! {
        <>
            <TerminalFloatingActions />
            <div class="order-3 flex flex-col flex-none">
                <TerminalConnectionControls />
            </div>
            <TerminalKeyboardDirectionalControl />
            <TerminalScrollJoystick />
        </>
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum TerminalConnectionPresentation {
    Hidden,
    Interactive,
    Progress(TerminalStatus),
    Recovery { failure: TerminalFailure },
}

fn terminal_connection_presentation(
    session: Option<&TerminalSession>,
) -> TerminalConnectionPresentation {
    let Some(session) = session else {
        return TerminalConnectionPresentation::Hidden;
    };
    if session.is_interactive() {
        return TerminalConnectionPresentation::Interactive;
    }
    if let Some(failure) = session.failure() {
        return TerminalConnectionPresentation::Recovery {
            failure: failure.clone(),
        };
    }
    TerminalConnectionPresentation::Progress(session.status())
}

#[derive(Clone)]
struct TerminalConnectionControlsBindings {
    presentation: Memo<TerminalConnectionPresentation>,
    recover: Callback<()>,
    close: Callback<()>,
}

fn use_terminal_connection_controls() -> TerminalConnectionControlsBindings {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let presentation = Memo::new(move |_| {
        let active = terminal_sessions_ctx.active_terminal.get();
        terminal_sessions.with(|sessions| {
            terminal_connection_presentation(active.as_ref().and_then(|name| sessions.find(name)))
        })
    });
    let recover = Callback::new(move |()| {
        terminal_sessions_ctx
            .with_active_capabilities_untracked(|capabilities| (capabilities.retry)());
    });
    let close = Callback::new(move |()| {
        let Some(active) = terminal_sessions_ctx.active_terminal.get_untracked() else {
            return;
        };
        spawn_local(async move {
            let next = terminal_sessions
                .try_update(|sessions| sessions.close_sessions(std::slice::from_ref(&active)))
                .flatten();
            match next {
                Some(name) => app_navigation.terminal.terminal(name),
                None => app_navigation.terminal.picker(),
            }
        });
    });

    TerminalConnectionControlsBindings {
        presentation,
        recover,
        close,
    }
}

#[component]
fn TerminalConnectionControls() -> impl IntoView {
    let i18n = use_i18n();
    let bindings = use_terminal_connection_controls();
    let presentation = bindings.presentation;
    let recover = bindings.recover;
    let close = bindings.close;
    view! {
        {move || {
            match presentation.get() {
                TerminalConnectionPresentation::Hidden => ().into_any(),
                TerminalConnectionPresentation::Interactive => {
                    view! { <TerminalKeybar /> }.into_any()
                }
                TerminalConnectionPresentation::Recovery { failure } => {
                    let message = terminal_failure_message(i18n.get_locale(), &failure);
                    view! {
                        <div class="flex min-h-touch-target items-center gap-2 border-t border-line bg-surface px-3 py-2">
                            <LucideIcon icon=icondata::LuCircleX size=16 />
                            <span class="min-w-0 flex-1 text-xs font-semibold text-danger">
                                {message}
                            </span>
                            <Button
                                size=ButtonSize::Compact
                                variant=ButtonVariant::AccentSubtle
                                on_click=recover
                            >
                                {move || t_string!(i18n, common.retry)}
                            </Button>
                            <Button
                                size=ButtonSize::Compact
                                variant=ButtonVariant::Ghost
                                on_click=close
                            >
                                {move || t_string!(i18n, common.close)}
                            </Button>
                        </div>
                    }
                        .into_any()
                }
                TerminalConnectionPresentation::Progress(status) => {
                    let label = terminal_status_label(i18n.get_locale(), status);
                    view! {
                        <div class="flex min-h-touch-target items-center justify-center gap-2 border-t border-line bg-surface px-3 py-2 text-xs font-semibold text-dim">
                            <TerminalStatusGlyph status />
                            {label}
                        </div>
                    }
                        .into_any()
                }
            }
        }}
    }
}

#[cfg(test)]
mod tests {
    use mimux_transport::{client::ConnState, limits::ReconnectAttempt};

    use super::*;
    use crate::{
        entities::terminal_settings::terminal_settings_model::{
            ShortcutOrder, TerminalSettingsLoad, load_terminal_settings,
        },
        views::terminal::terminal_state::{TerminalFailure, TerminalSessions, TerminalStatus},
    };

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).expect("valid session name")
    }

    fn session(connection: ConnState, failure: Option<TerminalFailure>) -> TerminalSession {
        let mut sessions = TerminalSessions::default();
        let session_name = name("work");
        sessions.open(session_name.clone()).expect("open terminal");
        let generation = sessions
            .find(&session_name)
            .expect("opened terminal")
            .generation;
        match failure {
            Some(failure) => {
                sessions.set_failure(&session_name, generation, failure);
            }
            None => {
                sessions.set_connection(&session_name, generation, connection);
            }
        }
        sessions
            .find(&session_name)
            .expect("terminal remains")
            .clone()
    }

    fn settings(
        font_size: &str,
        shortcuts: &str,
        theme: &str,
        directional_control: &str,
    ) -> TerminalSettings {
        match load_terminal_settings(font_size, shortcuts, theme, directional_control) {
            TerminalSettingsLoad::Valid(settings) => settings,
            TerminalSettingsLoad::Repaired { issues, .. } => {
                panic!("expected valid terminal settings, got repairs: {issues:?}")
            }
        }
    }

    #[test]
    fn renderer_mount_settings_track_only_renderer_preferences() {
        let base = settings(
            "11",
            ShortcutOrder::DEFAULT_STORAGE,
            "ayu-mirage",
            "joystick",
        );
        let changed_shortcuts = settings(
            "11",
            "!esc,tab,ctrl,alt,interrupt,backspace,left,up,down,right,home,end",
            "ayu-mirage",
            "joystick",
        );
        let changed_font = settings(
            "12",
            ShortcutOrder::DEFAULT_STORAGE,
            "ayu-mirage",
            "joystick",
        );
        let changed_theme = settings(
            "11",
            ShortcutOrder::DEFAULT_STORAGE,
            "one-dark-pro",
            "joystick",
        );
        let changed_directional_control =
            settings("11", ShortcutOrder::DEFAULT_STORAGE, "ayu-mirage", "dpad");

        let base_mount = TerminalRendererMountSettings::from(&base);
        assert_eq!(
            TerminalRendererMountSettings::from(&changed_shortcuts),
            base_mount
        );
        assert_eq!(
            TerminalRendererMountSettings::from(&changed_directional_control),
            base_mount
        );
        assert_ne!(
            TerminalRendererMountSettings::from(&changed_font),
            base_mount
        );
        assert_ne!(
            TerminalRendererMountSettings::from(&changed_theme),
            base_mount
        );
    }

    #[test]
    fn connection_controls_hide_without_a_session() {
        assert_eq!(
            terminal_connection_presentation(None),
            TerminalConnectionPresentation::Hidden
        );
    }

    #[test]
    fn connection_controls_show_the_keybar_for_an_interactive_session() {
        let session = session(ConnState::Connected, None);

        assert_eq!(
            terminal_connection_presentation(Some(&session)),
            TerminalConnectionPresentation::Interactive
        );
    }

    #[test]
    fn connection_controls_show_connection_progress() {
        let session = session(
            ConnState::Reconnecting {
                attempt: ReconnectAttempt::Third,
            },
            None,
        );

        assert_eq!(
            terminal_connection_presentation(Some(&session)),
            TerminalConnectionPresentation::Progress(TerminalStatus::Reconnecting {
                attempt: ReconnectAttempt::Third,
            })
        );
    }

    #[test]
    fn connection_controls_show_recovery_from_a_failure() {
        let session = session(ConnState::Failed, Some(TerminalFailure::RetryExhausted));

        assert_eq!(
            terminal_connection_presentation(Some(&session)),
            TerminalConnectionPresentation::Recovery {
                failure: TerminalFailure::RetryExhausted,
            }
        );
    }
}
