use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::SessionName;

use super::{
    terminal_session_renderer_host::TerminalSessionRendererHost,
    terminal_session_state::TerminalSessionState,
    terminal_state::{
        OpenTerminalError, SessionGeneration, TerminalFailure, TerminalSession,
        TerminalSessionsContext, TerminalStatus, terminal_failure_message, terminal_status_label,
    },
    ui::{
        terminal_command_palette::TerminalCommandPalette,
        terminal_floating_actions::TerminalFloatingActions, terminal_keybar::TerminalKeybar,
        terminal_keyboard_toggle::TerminalKeyboardToggle, terminal_scroll_roller::ScrollRoller,
        terminal_selection_interaction::TerminalSelectionInteraction,
        terminal_status::TerminalStatusGlyph, terminal_tabs::TerminalTabs,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::terminal_settings::terminal_settings_storage::TerminalSettingsContext,
    shared::{
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            dialog::{DialogActions, DialogCloseButton, DialogModal, DialogRoot},
            lucide_icon::LucideIcon,
            screen::TerminalScreen,
            status_state::StatusState,
        },
    },
};

fn use_terminal_workspace(route_target: Memo<Option<SessionName>>) {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let i18n = use_i18n();

    Effect::new(move |_| {
        let Some(target) = route_target.get() else {
            terminal_sessions_ctx.active_terminal.set(None);
            return;
        };
        let active_terminal = target.clone();
        let result = terminal_sessions.try_update(|sessions| sessions.open(target));
        match result {
            Some(Ok(_)) => {
                terminal_sessions_ctx
                    .active_terminal
                    .set(Some(active_terminal));
            }
            Some(Err(error)) => {
                terminal_sessions_ctx.active_terminal.set(None);
                let OpenTerminalError::LimitReached { maximum } = error;
                toasts.error(td_string!(
                    i18n.get_locale_untracked(),
                    terminal.limit_reached,
                    maximum = maximum
                ));
                spawn_local(async move {
                    app_navigation.terminal.picker();
                });
            }
            None => {}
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
            <MissingTmuxSessionDialog />
        </>
    }
}

#[component]
fn MissingTmuxSessionDialog() -> impl IntoView {
    let i18n = use_i18n();
    let open = expect_context::<TerminalSessionsContext>().missing_session_dialog_open;

    view! {
        <DialogRoot open=open>
            <DialogModal
                title=t_string!(i18n, terminal.missing_session_title)
                description=t_string!(i18n, terminal.missing_session_todo)
            >
                <DialogActions>
                    <DialogCloseButton>{move || t_string!(i18n, common.close)}</DialogCloseButton>
                </DialogActions>
            </DialogModal>
        </DialogRoot>
    }
}

/// Keeps terminal navigation and interaction chrome mounted while route focus changes.
#[component]
fn TerminalLayout() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let selection_interaction = TerminalSelectionInteraction::new(
        terminal_sessions_ctx,
        expect_context::<ToastContext>(),
        i18n.get_locale_untracked(),
    );
    provide_context(selection_interaction);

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
            </Show>
            <For
                each=move || terminal_sessions.with(|sessions| sessions.sessions().to_vec())
                key=|session| (session.name.clone(), session.generation)
                let:session
            >
                <PersistentTerminalSession session />
            </For>
            <Show when=move || terminal_sessions_ctx.active_terminal.get().is_some() fallback=|| ()>
                <ActiveTerminalChrome />
            </Show>
        </TerminalScreen>
    }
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
            Some(name) => app_navigation.terminal.terminal(name),
            None => app_navigation.terminal.picker(),
        }
    });
    let missing_name = name.clone();
    let on_missing = Callback::new(move |reported_name: SessionName| {
        if reported_name != missing_name {
            return;
        }
        let missing_name = missing_name.clone();
        spawn_local(async move {
            let was_active = terminal_sessions_ctx
                .active_terminal
                .with_untracked(|active| active.as_ref() == Some(&missing_name));
            let was_removed = terminal_sessions
                .try_update(|sessions| {
                    let current_generation = sessions
                        .find(&missing_name)
                        .map(|session| session.generation);
                    if current_generation == Some(generation) {
                        sessions.close(&missing_name);
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false);
            if !was_removed || !was_active {
                return;
            }
            terminal_sessions_ctx.active_terminal.set(None);
            terminal_sessions_ctx.missing_session_dialog_open.set(true);
            app_navigation.terminal.picker();
        });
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
    let scroll_roller_enabled = use_scroll_roller_enabled();
    view! {
        <DialogRoot>
            <TerminalFloatingActions />
            <div class="order-3 flex flex-col flex-none">
                <TerminalConnectionControls />
            </div>
            <TerminalCommandPalette />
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
                .try_update(|sessions| sessions.close(&active))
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
                    view! {
                        <TerminalKeyboardToggle />
                        <TerminalKeybar />
                    }
                        .into_any()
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
    use crate::views::terminal::terminal_state::{
        TerminalFailure, TerminalSessions, TerminalStatus,
    };

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).expect("valid session name")
    }

    fn session(connection: ConnState, failure: Option<TerminalFailure>) -> TerminalSession {
        let mut sessions = TerminalSessions::default();
        let session_name = name("work");
        let opened = sessions.open(session_name.clone()).expect("open terminal");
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
