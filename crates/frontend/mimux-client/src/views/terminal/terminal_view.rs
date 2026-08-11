use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_models::SessionName;

use super::{
    SessionGeneration, TerminalSession, TerminalSessionRendererHost, TerminalSessionState,
    TerminalSessions, TerminalSessionsContext, TerminalTarget,
    terminal_state::{TerminalRecoveryAction, TerminalStatus},
    ui::{
        ScrollRoller, TerminalAppBar, TerminalCommandPalette, TerminalKeybar,
        TerminalKeyboardToggle, TerminalSelectionInteraction, TerminalStatusGlyph, TerminalTabs,
    },
};
use crate::{
    app::use_app_navigation,
    entities::terminal_settings::TerminalSettingsContext,
    shared::{
        toast::ToastContext,
        ui::{
            Button, ButtonSize, ButtonVariant, DialogRoot, LucideIcon, StatusState, TerminalScreen,
        },
    },
};

struct TerminalWorkspaceBindings {
    terminal_sessions: RwSignal<TerminalSessions>,
    active_terminal: Memo<Option<SessionName>>,
}

fn use_terminal_workspace(route_target: Memo<Option<TerminalTarget>>) -> TerminalWorkspaceBindings {
    let terminal_sessions = expect_context::<TerminalSessionsContext>().sessions;
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let active_terminal = Memo::new(move |_| route_target.get().map(|target| target.name));

    Effect::new(move |_| {
        let Some(target) = route_target.get() else {
            return;
        };
        let result = terminal_sessions.try_update(|sessions| sessions.open(target));
        let Some(Err(error)) = result else {
            return;
        };
        let super::terminal_state::OpenTerminalError::LimitReached { maximum } = error;
        toasts.error(format!(
            "Close a terminal before opening another (maximum {maximum})"
        ));
        spawn_local(async move {
            app_navigation.terminal.picker();
        });
    });

    TerminalWorkspaceBindings {
        terminal_sessions,
        active_terminal,
    }
}

/// Owns every open terminal renderer and socket for the lifetime of the page process.
#[component]
pub(crate) fn TerminalWorkspace(
    terminal_route: Memo<bool>,
    route_target: Memo<Option<TerminalTarget>>,
) -> impl IntoView {
    let bindings = use_terminal_workspace(route_target);
    let terminal_sessions = bindings.terminal_sessions;
    let active_terminal = bindings.active_terminal;

    view! {
        <div class:hidden=move || !terminal_route.get()>
            <TerminalScreen>
                {move || {
                    active_terminal
                        .get()
                        .is_none()
                        .then(|| {
                            view! {
                                <div class="order-2 flex-1 min-h-0">
                                    <StatusState message="Terminal session not specified" />
                                </div>
                            }
                        })
                }} <Show when=move || active_terminal.get().is_some() fallback=|| ()>
                    <TerminalTabs active=active_terminal />
                </Show>
                <For
                    each=move || terminal_sessions.with(|sessions| sessions.sessions().to_vec())
                    key=|session| (session.target.name.clone(), session.generation)
                    let:session
                >
                    <PersistentTerminalSession session active=active_terminal />
                </For>
            </TerminalScreen>
        </div>
    }
}

struct PersistentTerminalSessionBindings {
    name: SessionName,
    working_directory: Option<String>,
    generation: SessionGeneration,
    is_active: Memo<bool>,
    selection_interaction: TerminalSelectionInteraction,
    on_ended: Callback<()>,
    connection_controls: TerminalConnectionControlsBindings,
    scroll_roller_enabled: Memo<bool>,
}

fn use_persistent_terminal_session(
    session: TerminalSession,
    active: Memo<Option<SessionName>>,
) -> PersistentTerminalSessionBindings {
    let terminal_session_state = TerminalSessionState::new();
    provide_context(terminal_session_state);
    let toasts = expect_context::<ToastContext>();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let selection_interaction = TerminalSelectionInteraction::new(terminal_sessions_ctx, toasts);
    let name = session.target.name;
    let working_directory = session.target.cwd;
    let generation = session.generation;
    let active_name = name.clone();

    let is_active = Memo::new(move |_| active.with(|active| active.as_ref() == Some(&active_name)));

    let activation_selection = selection_interaction.clone();
    Effect::new(move |was_active| {
        let active_now = is_active.get();
        if !active_now && was_active == Some(true) {
            terminal_sessions_ctx.deactivate(generation);
        }
        if active_now && was_active != Some(true) {
            terminal_sessions_ctx.activate(generation);
            terminal_session_state.armed_modifier.set(None);
            spawn_local(async move {
                TimeoutFuture::new(0).await;
                terminal_sessions_ctx.refit_and_restore_keyboard_focus(generation);
            });
        } else if !active_now && was_active == Some(true) {
            terminal_session_state.armed_modifier.set(None);
            activation_selection.suspend();
        }
        active_now
    });

    let ended_name = name.clone();
    let on_ended = Callback::new(move |()| {
        let was_active = active.with_untracked(|active| active.as_ref() == Some(&ended_name));
        let closed = terminal_sessions.try_update(|sessions| {
            let current_generation = sessions.find(&ended_name).map(|session| session.generation);
            if current_generation == Some(generation) {
                (true, sessions.close(&ended_name))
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
            Some(name) => app_navigation
                .terminal
                .terminal(TerminalTarget { name, cwd: None }),
            None => app_navigation.terminal.picker(),
        }
    });
    let connection_controls = use_terminal_connection_controls(name.clone());
    let scroll_roller_enabled = use_scroll_roller_enabled();

    PersistentTerminalSessionBindings {
        name,
        working_directory,
        generation,
        is_active,
        selection_interaction,
        on_ended,
        connection_controls,
        scroll_roller_enabled,
    }
}

/// Keeps one renderer host mounted while its interaction shell follows active navigation.
#[component]
fn PersistentTerminalSession(
    session: TerminalSession,
    active: Memo<Option<SessionName>>,
) -> impl IntoView {
    let bindings = use_persistent_terminal_session(session, active);
    let name = bindings.name;
    let app_bar_name = name.clone();
    let is_active = bindings.is_active;
    let selection_interaction = bindings.selection_interaction;
    let renderer_selection_interaction = selection_interaction.clone();
    let connection_controls = bindings.connection_controls;
    let scroll_roller_enabled = bindings.scroll_roller_enabled;
    let root_class = move || {
        if is_active.get() {
            "contents"
        } else {
            "hidden"
        }
    };

    view! {
        <div class=root_class>
            <Show when=move || is_active.get() fallback=|| ()>
                <ActiveTerminalChrome
                    name=app_bar_name.clone()
                    selection_interaction=selection_interaction.clone()
                    connection_controls=connection_controls.clone()
                    scroll_roller_enabled
                />
            </Show>
            <TerminalSessionRendererHost
                session_name=name
                working_directory=bindings.working_directory
                generation=bindings.generation
                on_ended=bindings.on_ended
                selection_interaction=renderer_selection_interaction
            />
        </div>
    }
}

#[component]
fn ActiveTerminalChrome(
    name: SessionName,
    selection_interaction: TerminalSelectionInteraction,
    connection_controls: TerminalConnectionControlsBindings,
    scroll_roller_enabled: Memo<bool>,
) -> impl IntoView {
    view! {
        <DialogRoot>
            <TerminalAppBar
                active=name.clone()
                selection_interaction=selection_interaction.clone()
            />
            <div class="order-3 flex flex-col flex-none bg-surface border-t border-line">
                <TerminalConnectionControls
                    presentation=connection_controls.presentation
                    recover=connection_controls.recover
                    close=connection_controls.close
                />
            </div>
            <TerminalCommandPalette selection_interaction=selection_interaction.clone() />
            {move || {
                if scroll_roller_enabled.get() {
                    view! { <ScrollRoller /> }.into_any()
                } else {
                    ().into_any()
                }
            }}
        </DialogRoot>
    }
}

fn use_scroll_roller_enabled() -> Memo<bool> {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    Memo::new(move |_| {
        terminal_settings
            .settings
            .with(|settings| settings.scroll_roller().is_enabled())
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum TerminalConnectionPresentation {
    Hidden,
    Interactive,
    Progress(TerminalStatus),
    Recovery {
        action: TerminalRecoveryAction,
        message: String,
    },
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
    if let Some(action) = session.recovery_action() {
        return TerminalConnectionPresentation::Recovery {
            action,
            message: session
                .failure_message()
                .unwrap_or("Connection failed")
                .to_owned(),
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

fn use_terminal_connection_controls(name: SessionName) -> TerminalConnectionControlsBindings {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let presentation_name = name.clone();
    let presentation = Memo::new(move |_| {
        terminal_sessions
            .with(|sessions| terminal_connection_presentation(sessions.find(&presentation_name)))
    });
    let recover_name = name.clone();
    let recover = Callback::new(move |()| {
        let action = terminal_sessions.with_untracked(|sessions| {
            sessions
                .find(&recover_name)
                .and_then(TerminalSession::recovery_action)
        });
        match action {
            Some(TerminalRecoveryAction::Retry) => {
                terminal_sessions_ctx
                    .with_active_capabilities_untracked(|capabilities| (capabilities.retry)());
            }
            Some(TerminalRecoveryAction::StartNewShell) => {
                let recover_name = recover_name.clone();
                spawn_local(async move {
                    terminal_sessions.update(|sessions| {
                        sessions.restart(&recover_name);
                    });
                });
            }
            None => {}
        }
    });
    let close = Callback::new(move |()| {
        let name = name.clone();
        spawn_local(async move {
            let next = terminal_sessions
                .try_update(|sessions| sessions.close(&name))
                .flatten();
            match next {
                Some(name) => app_navigation
                    .terminal
                    .terminal(TerminalTarget { name, cwd: None }),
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
fn TerminalConnectionControls(
    presentation: Memo<TerminalConnectionPresentation>,
    recover: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    view! {
        {move || {
            match presentation.get() {
                TerminalConnectionPresentation::Hidden => ().into_any(),
                TerminalConnectionPresentation::Interactive => {
                    view! {
                        <TerminalKeyboardToggle />
                        <TerminalKeybar />
                    }
                        .into_any()
                }
                TerminalConnectionPresentation::Recovery { action, message } => {
                    view! { <TerminalRecoveryControls action message recover close /> }.into_any()
                }
                TerminalConnectionPresentation::Progress(status) => {
                    let label = status.label.clone();
                    view! {
                        <div class="flex min-h-touch-target items-center justify-center gap-2 px-3 py-2 text-xs font-semibold text-dim">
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

#[component]
fn TerminalRecoveryControls(
    action: TerminalRecoveryAction,
    message: String,
    recover: Callback<()>,
    close: Callback<()>,
) -> impl IntoView {
    let action_label = match action {
        TerminalRecoveryAction::Retry => "Retry",
        TerminalRecoveryAction::StartNewShell => "Start new shell",
    };

    view! {
        <div class="flex min-h-touch-target items-center gap-2 px-3 py-2">
            <LucideIcon icon=icondata::LuCircleX size=16 />
            <span class="min-w-0 flex-1 text-xs font-semibold text-danger">{message}</span>
            <Button size=ButtonSize::Compact variant=ButtonVariant::AccentSubtle on_click=recover>
                {action_label}
            </Button>
            <Button size=ButtonSize::Compact variant=ButtonVariant::Ghost on_click=close>
                "Close"
            </Button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use mimux_transport::client::ConnState;

    use super::*;
    use crate::views::terminal::{
        TerminalFailure, TerminalSessions,
        terminal_state::{TerminalRecoveryAction, TerminalStatus, TerminalStatusKind},
    };

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).expect("valid session name")
    }

    fn session(connection: ConnState, failure: Option<TerminalFailure>) -> TerminalSession {
        let mut sessions = TerminalSessions::default();
        let session_name = name("shell");
        let opened = sessions
            .open(TerminalTarget {
                name: session_name.clone(),
                cwd: None,
            })
            .expect("open terminal");
        match failure {
            Some(failure) => {
                sessions.set_failure(&session_name, opened.generation, failure);
            }
            None => {
                sessions.set_connection(&session_name, opened.generation, connection);
            }
        }
        sessions
            .find(&session_name)
            .expect("terminal remains")
            .clone()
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
                attempt: 3,
                attempts_max: 5,
            },
            None,
        );

        assert_eq!(
            terminal_connection_presentation(Some(&session)),
            TerminalConnectionPresentation::Progress(TerminalStatus {
                kind: TerminalStatusKind::Reconnecting,
                label: "Reconnecting 3/5".to_owned(),
            })
        );
    }

    #[test]
    fn connection_controls_show_recovery_from_a_failure() {
        let session = session(ConnState::Failed, Some(TerminalFailure::ConnectionLost));

        assert_eq!(
            terminal_connection_presentation(Some(&session)),
            TerminalConnectionPresentation::Recovery {
                action: TerminalRecoveryAction::StartNewShell,
                message: "Connection lost; shell ended".to_owned(),
            }
        );
    }
}
