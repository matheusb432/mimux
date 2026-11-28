use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::t_string;
use mimux_client::MimuxClient;
use mimux_i18n::{
    create_project_terminal_session_confirmation, terminal_rejection_message, use_i18n,
};
use mimux_models::{HostSession, Project, RemoteHostUnavailable, find_project_session_owner};
use mimux_wire::terminal::TerminalRejection;

use super::{
    api::create_project_terminal_sessions,
    available_terminal_sessions::AvailableTerminalSessionsContext,
    close_session_tab::use_close_session_tab,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_rail_gesture::TerminalRailGesture,
    terminal_session_renderer_host::TerminalSessionRendererHost,
    terminal_session_state::TerminalSessionState,
    terminal_state::{
        MissingSessionDialogState, SessionGeneration, TerminalFailure, TerminalFailureTone,
        TerminalLastInput, TerminalSession, TerminalSessions, TerminalSessionsContext,
        TerminalStatus, terminal_failure_message, terminal_status_label,
    },
    ui::{
        terminal_action_execution::provide_terminal_action_handlers,
        terminal_command_palette::{
            TerminalCommandPaletteSurface, provide_terminal_command_palette,
        },
        terminal_host_away::TerminalHostAway,
        terminal_keybar::TerminalKeybar,
        terminal_path_selection::TerminalPathSelection,
        terminal_path_viewer::{TerminalPathSurface, TerminalPathViewer},
        terminal_quick_read::{TerminalQuickReadSurface, provide_terminal_quick_read},
        terminal_selection_interaction::TerminalSelectionInteraction,
        terminal_selection_overlay::TerminalSelectionOverlay,
        terminal_status::{TerminalStatusAnnouncement, TerminalStatusGlyph},
        terminal_tabs::TerminalTabs,
    },
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        device_time::device_time,
        error::log_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonSize, ButtonVariant},
            dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            loading_ping::LoadingPing,
            lucide_icon::LucideIcon,
            screen::TerminalScreen,
            status_state::StatusState,
        },
        view_transition::SwitchAnimation,
    },
    views::{
        projects::{active_projects, api::query::use_list_projects},
        terminal::terminal_settings::{
            terminal_settings_model::{TerminalFontSize, TerminalSettings, TerminalTheme},
            terminal_settings_storage::TerminalSettingsContext,
        },
    },
};

fn use_terminal_workspace(route_target: Memo<Option<HostSession>>) {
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
    workspace_route: Memo<bool>,
    terminal_route: Memo<bool>,
    route_target: Memo<Option<HostSession>>,
    content: Callback<HostSession, AnyView>,
    /// What a context shows over its terminal, such as its project's tasks.
    overlay: Callback<HostSession, AnyView>,
) -> impl IntoView {
    use_terminal_workspace(route_target);
    provide_context(TerminalVisibility(terminal_route));

    view! {
        <>
            <div
                class="terminal-view-body"
                data-hidden=move || (!workspace_route.get()).to_string()
            >
                <TerminalLayout shown=workspace_route content overlay />
            </div>
            <MissingMuxSessionDialog />
        </>
    }
}

#[derive(Clone, Copy)]
struct TerminalVisibility(Memo<bool>);

#[component]
fn MissingMuxSessionDialog() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let dialog_state = expect_context::<TerminalSessionsContext>().missing_session_dialog;
    let projects_resource = use_list_projects();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();

    view! {
        <ConfirmationDialog open=dialog_state
            .open_signal()>
            {move || {
                let Some(session_name) = dialog_state.session_name() else {
                    return ().into_any();
                };
                let durable_project_id = profile_tabs.project_id_for_session(&session_name);
                let project = projects_resource
                    .get()
                    .and_then(Result::ok)
                    .and_then(|projects| {
                        let projects = active_projects(projects);
                        durable_project_id
                            .as_ref()
                            .and_then(|project_id| {
                                projects.iter().find(|project| project.id() == project_id).cloned()
                            })
                            .or_else(|| {
                                find_project_session_owner(
                                        &projects,
                                        session_name.name(),
                                        Project::mux_session_name,
                                    )
                                    .map(|(project, _)| project.clone())
                            })
                    });
                if let Some(project) = project {
                    view! {
                        <MissingProjectMuxSessionDialogContent project session_name dialog_state />
                    }
                        .into_any()
                } else {
                    let loading = projects_resource.get().is_none();
                    let description = if loading {
                        String::new()
                    } else {
                        terminal_rejection_message(
                            i18n.get_locale(),
                            &TerminalRejection::SessionNotFound {
                                session_name: session_name.name().clone(),
                            },
                            device_time(i18n.get_locale()),
                        )
                    };
                    let busy = RwSignal::new(false);
                    let close_name = StoredValue::new(session_name);
                    view! {
                        <ConfirmationDialogContent
                            close_label=t_string!(i18n, common.close)
                            on_dismiss=Callback::new(move |()| {
                                dialog_state.dismiss();
                                app_navigation.terminal.picker();
                            })
                            on_close=Callback::new(move |()| dialog_state.dismiss())
                            title=t_string!(i18n, terminal.missing_session_title)
                            description
                            close_disabled=Signal::derive(move || busy.get())
                        >
                            <LoadingPing
                                active=loading
                                label=t_string!(i18n, terminal.missing_session_project_loading)
                            />
                            <DialogActions slot:actions>
                                <MissingSessionCloseAction
                                    session_name=close_name.get_value()
                                    dialog_state
                                    busy
                                />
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
    session_name: HostSession,
    dialog_state: MissingSessionDialogState,
) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let available_terminal_sessions = expect_context::<AvailableTerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let creating = RwSignal::new(false);
    let project_id = project.id().clone();
    let description = create_project_terminal_session_confirmation(
        i18n.get_locale(),
        project.display_name().as_ref(),
        &expect_context::<crate::views::connections::gateway::Gateway>()
            .session_label(&session_name),
    );
    let close_name = StoredValue::new(session_name.clone());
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
            let result = create_project_terminal_sessions::create_project_terminal_sessions(
                &grpc_client,
                &project_id,
                session_name.host(),
                std::slice::from_ref(session_name.name()),
            )
            .await;
            creating.set(false);
            available_terminal_sessions.refetch();
            match result {
                Ok(()) => {
                    dialog_state.dismiss();
                    terminal_sessions_ctx.retry_terminal(&session_name);
                    app_navigation.terminal.terminal(session_name);
                }
                Err(error) => {
                    toasts.error(create_project_terminal_sessions::creation_failure_message(
                        locale, &error,
                    ));
                    log_error("creating a managed project terminal session failed", error);
                }
            }
        });
    });
    let pending = Signal::derive(move || creating.get());

    view! {
        <ConfirmationDialogContent
            close_label=t_string!(i18n, common.close)
            on_dismiss=Callback::new(move |()| {
                dialog_state.dismiss();
                app_navigation.terminal.picker();
            })
            on_close=Callback::new(move |()| dialog_state.dismiss())
            close_disabled=pending
            title=t_string!(i18n, terminal.missing_project_session_title)
            description
        >
            <DialogActions slot:actions>
                <MissingSessionCloseAction
                    session_name=close_name.get_value()
                    dialog_state
                    busy=creating
                />
                <IconButton
                    variant=IconButtonVariant::Primary
                    aria_label_signal=Signal::derive(move || {
                        t_string!(i18n, terminal.create_session)
                    })
                    aria_busy=pending
                    disabled=pending
                    on_click=create
                >
                    <LucideIcon icon=icondata::LuTerminal size=24 />
                </IconButton>
            </DialogActions>
        </ConfirmationDialogContent>
    }
}

#[component]
fn MissingSessionCloseAction(
    session_name: HostSession,
    dialog_state: MissingSessionDialogState,
    busy: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let terminal = expect_context::<TerminalSessionsContext>();
    let app_navigation = use_app_navigation();
    let close_session_tab = use_close_session_tab();
    let close = Callback::new(move |()| {
        if busy.get_untracked() {
            return;
        }
        let closing = close_session_tab.close(session_name.clone());
        let closed_name = session_name.clone();
        busy.set(true);
        spawn_local(async move {
            let closed = closing.await;
            busy.try_set(false);
            if closed && dialog_state.session_name().as_ref() == Some(&closed_name) {
                dialog_state.dismiss();
                if terminal.active_terminal.get_untracked().is_none() {
                    app_navigation.terminal.picker();
                }
            }
        });
    });
    let pending = Signal::derive(move || busy.get());
    view! {
        <IconButton
            tone=IconButtonTone::Danger
            aria_label_signal=Signal::derive(move || t_string!(i18n, terminal.close_tab))
            test_id=mimux_ui_contracts::test_ids::MISSING_SESSION_CLOSE_TAB.value()
            disabled=pending
            aria_busy=pending
            on_click=close
        >
            <LucideIcon icon=icondata::LuCircleX size=24 />
        </IconButton>
    }
}

/// Keeps terminal navigation and interaction chrome mounted while route focus changes.
#[component]
fn TerminalLayout(
    /// Whether the workspace shows.
    shown: Memo<bool>,
    content: Callback<HostSession, AnyView>,
    overlay: Callback<HostSession, AnyView>,
) -> impl IntoView {
    let visible = expect_context::<TerminalVisibility>().0;
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let renderer_mount_settings =
        Memo::new(move |_| terminal_settings.settings.with(|settings| settings.into()));
    // Connection and recent-file updates change sessions without changing the mounts.
    let persistent_terminal_sessions = Memo::new(move |_| {
        let renderer_mount_settings = renderer_mount_settings.get();
        terminal_sessions.with(|sessions| {
            sessions
                .sessions()
                .iter()
                .map(|session| PersistentTerminalSessionMount {
                    name: session.name.clone(),
                    generation: session.generation,
                    renderer_mount_settings,
                })
                .collect::<Vec<_>>()
        })
    });
    let selection_interaction = TerminalSelectionInteraction::new(
        terminal_sessions_ctx,
        expect_context::<ToastContext>(),
        i18n.get_locale_untracked(),
    );
    provide_context(selection_interaction);
    TerminalPathViewer::provide();
    TerminalPathSelection::provide();
    let viewport = NodeRef::<leptos::html::Div>::new();
    let actions = NodeRef::<leptos::html::Div>::new();
    let launch_navigation = use_app_navigation().terminal;
    let last_input = TerminalLastInput::provide();
    record_terminal_input(viewport, actions, terminal_sessions_ctx, last_input);
    let workspace_rail = super::terminal_rail::use_terminal_rail();
    let workspace_tabs = Memo::new(move |_| workspace_rail.with(|rail| rail.tabs.clone()));
    // The workspace's controls switch sessions through navigation whose switches slide.
    let navigation = use_app_navigation()
        .terminal
        .with_session_switch(Callback::new(move |target: HostSession| {
            session_switch_animation(shown, terminal_sessions_ctx, workspace_tabs, &target)
        }));
    provide_context(navigation);
    // The connection controls close tabs through the switching navigation.
    let connection_controls = use_terminal_connection_controls();
    let presentation = connection_controls.presentation;
    let host_away =
        Memo::new(move |_| presentation.with(|presentation| presentation.host_away().is_some()));
    super::host_away_landing::follow_host_away_landing(
        shown,
        navigation,
        launch_navigation,
        last_input,
    );
    TerminalRailGesture::provide(
        viewport,
        Callback::new(move |name: HostSession| {
            navigation.terminal(name);
        }),
    );
    super::terminal_navigation::TerminalNavigation::provide(workspace_rail);
    provide_context(super::ui::terminal_tabs::WorkspaceDrawer(
        crate::shared::ui::disclosure::use_disclosure_with_initial(false),
    ));
    super::ui::terminal_quick_upload::provide_quick_upload();
    provide_terminal_action_handlers();
    provide_terminal_command_palette();
    provide_terminal_quick_read();

    view! {
        <TerminalScreen>
            {move || {
                terminal_sessions_ctx
                    .active_terminal
                    .get()
                    .is_none()
                    .then(|| {
                        view! {
                            <div class="terminal-view-content">
                                <StatusState message=t_string!(
                                    i18n, terminal.session_not_specified
                                ) />
                            </div>
                        }
                    })
            }}
            <Show when=move || terminal_sessions_ctx.active_terminal.get().is_some() fallback=|| ()>
                <TerminalTabs rail=workspace_rail visible_terminal_tabs=workspace_tabs />
            </Show> <super::ui::terminal_quick_upload::TerminalQuickUpload />
            <div
                node_ref=viewport
                class="terminal-session-viewport"
                data-tour=super::workspace_tour::TERMINAL_ANCHOR.value()
                data-hidden=move || {
                    terminal_sessions_ctx.active_terminal.get().is_none().to_string()
                }
            >
                <For
                    each=move || persistent_terminal_sessions.get()
                    key=|mount| {
                        (
                            mount.name.clone(),
                            mount.generation,
                            mount.renderer_mount_settings.font_size.as_px(),
                            mount.renderer_mount_settings.terminal_theme.id(),
                        )
                    }
                    let:mount
                >
                    <PersistentTerminalSession
                        name=mount.name
                        generation=mount.generation
                        content
                        overlay
                    />
                </For>
                <Show when=move || visible.get() && host_away.get()>
                    <TerminalHostAway
                        session=Signal::derive(move || {
                            terminal_sessions_ctx.active_terminal.get()
                        })
                        refusal=Signal::derive(move || {
                            presentation.with(|presentation| presentation.host_away().cloned())
                        })
                        trying=Signal::derive(move || {
                            presentation
                                .with(|presentation| {
                                    matches!(
                                        presentation,
                                        TerminalConnectionPresentation::HostAway {
                                            reconnecting: true,
                                            ..
                                        }
                                    )
                                })
                        })
                        check=connection_controls.recover
                        close=connection_controls.close
                    />
                </Show>
                <Show when=move || visible.get() && !host_away.get()>
                    <super::terminal_controls::TerminalFloatingControls />
                </Show>
                <Show when=move || visible.get()>
                    <TerminalSelectionOverlay />
                </Show>
            </div>
            <Show
                when=move || visible.get() && terminal_sessions_ctx.active_terminal.get().is_some()
                fallback=|| ()
            >
                <ActiveTerminalChrome controls=connection_controls.clone() actions />
            </Show>

        </TerminalScreen>
    }
}

/// Switches from the shown session slide toward the destination's place in the rail, or
/// crossfade when the rail does not hold both.
fn session_switch_animation(
    shown: Memo<bool>,
    terminal_sessions: TerminalSessionsContext,
    tabs: Memo<Vec<super::terminal_model::terminal_tabs::VisibleTerminalTab>>,
    target: &HostSession,
) -> Option<SwitchAnimation> {
    if !shown.get_untracked() {
        return None;
    }
    let current = terminal_sessions.active_terminal.get_untracked()?;
    if &current == target {
        return None;
    }
    let direction = tabs.with_untracked(|tabs| {
        super::terminal_model::terminal_tabs::workspace_session_direction(tabs, &current, target)
    });
    Some(direction.map_or(SwitchAnimation::Crossfade, SwitchAnimation::from))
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

#[derive(Clone, PartialEq)]
struct PersistentTerminalSessionMount {
    name: HostSession,
    generation: SessionGeneration,
    renderer_mount_settings: TerminalRendererMountSettings,
}

struct PersistentTerminalSessionBindings {
    name: HostSession,
    generation: SessionGeneration,
    on_ended: Callback<()>,
    on_missing: Callback<HostSession>,
}

fn schedule_active_terminal_refit(
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
) {
    spawn_local(async move {
        TimeoutFuture::new(0).await;
        terminal_sessions.refit_and_restore_keyboard_focus(generation);
    });
}

fn reconcile_terminal_activation(
    active_now: bool,
    was_active: Option<bool>,
    terminal_sessions: TerminalSessionsContext,
    generation: SessionGeneration,
    selection_interaction: &TerminalSelectionInteraction,
) {
    if !active_now && was_active == Some(true) {
        terminal_sessions.deactivate(generation);
        selection_interaction.suspend();
    }
    if active_now && was_active != Some(true) {
        terminal_sessions.activate(generation);
        schedule_active_terminal_refit(terminal_sessions, generation);
    }
}

enum EndedSessionOutcome {
    Stale,
    Retained,
    Closed(Option<HostSession>),
}

fn handle_ended_session(
    sessions: &mut TerminalSessions,
    session_name: &HostSession,
    generation: SessionGeneration,
) -> EndedSessionOutcome {
    let Some(session) = sessions.find(session_name) else {
        return EndedSessionOutcome::Stale;
    };
    if session.generation != generation {
        return EndedSessionOutcome::Stale;
    }
    if session.profile_id.is_some() {
        sessions.set_failure(session_name, generation, TerminalFailure::RetryExhausted);
        return EndedSessionOutcome::Retained;
    }
    EndedSessionOutcome::Closed(sessions.close_sessions(std::slice::from_ref(session_name)))
}

fn use_persistent_terminal_session(
    name: HostSession,
    generation: SessionGeneration,
) -> PersistentTerminalSessionBindings {
    let terminal_session_state = TerminalSessionState::new();
    provide_context(terminal_session_state);
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_sessions = terminal_sessions_ctx.sessions;
    let app_navigation = use_app_navigation();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let active_name = name.clone();
    let visible = expect_context::<TerminalVisibility>().0;

    let is_active = Memo::new(move |_| {
        visible.get()
            && terminal_sessions_ctx
                .active_terminal
                .with(|active| active.as_ref() == Some(&active_name))
    });

    let activation_selection = selection_interaction.clone();
    Effect::new(move |was_active| {
        let active_now = is_active.get();
        reconcile_terminal_activation(
            active_now,
            was_active,
            terminal_sessions_ctx,
            generation,
            &activation_selection,
        );
        active_now
    });

    let ended_name = name.clone();
    let on_ended = Callback::new(move |()| {
        let was_active = terminal_sessions_ctx
            .active_terminal
            .with_untracked(|active| active.as_ref() == Some(&ended_name));
        let closed = terminal_sessions
            .try_update(|sessions| handle_ended_session(sessions, &ended_name, generation));
        let Some(EndedSessionOutcome::Closed(next)) = closed else {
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
    let on_missing = Callback::new(move |reported_name: HostSession| {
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
                        session_name: missing_name.name().clone(),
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
        on_ended,
        on_missing,
    }
}

/// Keeps one renderer host mounted while route focus changes.
#[component]
fn PersistentTerminalSession(
    name: HostSession,
    generation: SessionGeneration,
    content: Callback<HostSession, AnyView>,
    overlay: Callback<HostSession, AnyView>,
) -> impl IntoView {
    let bindings = use_persistent_terminal_session(name, generation);
    let name = bindings.name;
    let terminals = expect_context::<TerminalSessionsContext>();
    let workspace = expect_context::<
        crate::views::projects::workspace_navigation::ProjectWorkspaceNavigation,
    >();
    let selected_name = name.clone();
    let selected = Memo::new(move |_| {
        terminals
            .active_terminal
            .with(|active| active.as_ref() == Some(&selected_name))
    });
    let section_name = name.clone();
    let terminal_visible = Memo::new(move |_| {
        workspace.section_for.run(section_name.clone())
            == crate::views::projects::workspace_navigation::ProjectSection::Terminal
    });
    provide_context(crate::views::projects::workspace_navigation::WorkspacePanelVisible(selected));
    let companion_name = name.clone();
    let shows_companion = Memo::new(move |_| {
        terminals
            .sessions
            .with(|sessions| sessions.shown_companion(&companion_name).is_some())
    });
    let content_name = name.clone();
    let overlay_name = name.clone();
    view! {
        <div
            class="terminal-session-panel"
            data-context-name=name.to_string()
            data-hidden=move || (!selected.get()).to_string()
            aria-hidden=move || (!selected.get()).to_string()
            inert=move || !selected.get()
        >

            <div
                class="terminal-view-body"
                data-hidden=move || (!terminal_visible.get()).to_string()
                data-scratch=move || shows_companion.get().to_string()
            >
                <TerminalSessionRendererHost
                    session_name=name.clone()
                    generation=bindings.generation
                    on_ended=bindings.on_ended
                    on_missing=bindings.on_missing
                />
            </div>
            <super::ui::workspace_content::WorkspaceContent
                generation=bindings.generation
                visible=Signal::derive(move || !terminal_visible.get())
            >
                {content.run(content_name)}
            </super::ui::workspace_content::WorkspaceContent>
            {overlay.run(overlay_name)}
        </div>
    }
}

/// Records the user's keys, touches, and pastes in the shown terminal and on its keybar as its
/// last input.
fn record_terminal_input(
    viewport: NodeRef<leptos::html::Div>,
    actions: NodeRef<leptos::html::Div>,
    terminal_sessions: TerminalSessionsContext,
    last_input: TerminalLastInput,
) {
    let record = move || {
        if let Some(active) = terminal_sessions.active_terminal.get_untracked() {
            last_input.record(active, crate::shared::foreground::now_ms());
        }
    };
    // Capture sees the keys xterm stops from bubbling.
    let options = || {
        leptos_use_event_listener::UseEventListenerOptions::default()
            .capture(true)
            .passive(true)
    };
    let _ = leptos_use_event_listener::use_event_listener_with_options(
        viewport,
        leptos::ev::pointerdown,
        move |_| record(),
        options(),
    );
    let _ = leptos_use_event_listener::use_event_listener_with_options(
        viewport,
        leptos::ev::keydown,
        move |_| record(),
        options(),
    );
    let _ = leptos_use_event_listener::use_event_listener_with_options(
        viewport,
        leptos::ev::paste,
        move |_| record(),
        options(),
    );
    let _ = leptos_use_event_listener::use_event_listener_with_options(
        actions,
        leptos::ev::pointerdown,
        move |_| record(),
        options(),
    );
}

#[component]
fn ActiveTerminalChrome(
    controls: TerminalConnectionControlsBindings,
    actions: NodeRef<leptos::html::Div>,
) -> impl IntoView {
    view! {
        <>
            <TerminalStatusAnnouncement />
            <div node_ref=actions class="terminal-view-actions">
                <TerminalConnectionControls bindings=controls />
            </div>
            <TerminalCommandPaletteSurface />
            <TerminalQuickReadSurface />
            <TerminalPathSurface />
        </>
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum TerminalConnectionPresentation {
    Hidden,
    Interactive,
    Progress(TerminalStatus),
    /// The session's host is away, as `unavailable` says; the terminal area shows the away panel
    /// while the terminal is refused and while it tries the host again.
    HostAway {
        unavailable: RemoteHostUnavailable,
        reconnecting: bool,
    },
    Recovery {
        failure: TerminalFailure,
    },
}

impl TerminalConnectionPresentation {
    const fn host_away(&self) -> Option<&RemoteHostUnavailable> {
        match self {
            Self::HostAway { unavailable, .. } => Some(unavailable),
            _ => None,
        }
    }
}

/// Presents `session`'s connection; `away_before` is why its host was away when the session last
/// presented as away, which a new attempt keeps presenting until it settles.
fn terminal_connection_presentation(
    session: Option<&TerminalSession>,
    away_before: Option<&RemoteHostUnavailable>,
) -> TerminalConnectionPresentation {
    let Some(session) = session else {
        return TerminalConnectionPresentation::Hidden;
    };
    if session.is_interactive() {
        return TerminalConnectionPresentation::Interactive;
    }
    if let Some(unavailable) = session.away_refusal() {
        return TerminalConnectionPresentation::HostAway {
            unavailable: unavailable.clone(),
            reconnecting: false,
        };
    }
    if let Some(failure) = session.failure() {
        return TerminalConnectionPresentation::Recovery {
            failure: failure.clone(),
        };
    }
    if let Some(unavailable) = away_before {
        return TerminalConnectionPresentation::HostAway {
            unavailable: unavailable.clone(),
            reconnecting: true,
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
    let close_session_tab = use_close_session_tab();
    let shown = Memo::new(
        move |previous: Option<&(Option<HostSession>, TerminalConnectionPresentation)>| {
            let active = terminal_sessions_ctx.active_terminal.get();
            let away_before = previous
                .filter(|(shown, _)| *shown == active)
                .and_then(|(_, presentation)| presentation.host_away());
            let presentation = terminal_sessions.with(|sessions| {
                terminal_connection_presentation(
                    active.as_ref().and_then(|name| sessions.find(name)),
                    away_before,
                )
            });
            (active, presentation)
        },
    );
    let presentation = Memo::new(move |_| shown.with(|(_, presentation)| presentation.clone()));
    let recover = Callback::new(move |()| {
        terminal_sessions_ctx
            .with_active_capabilities_untracked(|capabilities| (capabilities.retry)());
    });
    let close = Callback::new(move |()| {
        if let Some(active) = terminal_sessions_ctx.active_terminal.get_untracked() {
            let closing = close_session_tab.close(active);
            spawn_local(async move {
                closing.await;
            });
        }
    });

    TerminalConnectionControlsBindings {
        presentation,
        recover,
        close,
    }
}

#[component]
fn TerminalConnectionControls(bindings: TerminalConnectionControlsBindings) -> impl IntoView {
    let i18n = use_i18n();
    let gateway = expect_context::<crate::views::connections::gateway::Gateway>();
    let presentation = bindings.presentation;
    let recover = bindings.recover;
    let close = bindings.close;
    view! {
        {move || {
            match presentation.get() {
                TerminalConnectionPresentation::Hidden
                | TerminalConnectionPresentation::HostAway { .. } => ().into_any(),
                TerminalConnectionPresentation::Interactive => {
                    view! { <TerminalKeybar /> }.into_any()
                }
                TerminalConnectionPresentation::Recovery { failure } => {
                    let locale = i18n.get_locale();
                    let message = terminal_failure_message(
                        locale,
                        &failure,
                        &gateway.name(),
                        device_time(locale),
                    );
                    let tone = failure.tone();
                    let icon = match tone {
                        TerminalFailureTone::Warning => icondata::LuCircleAlert,
                        TerminalFailureTone::Danger => icondata::LuCircleX,
                    };
                    view! {
                        <div class="terminal-connection-recovery" data-tone=tone.as_str()>
                            <LucideIcon icon size=16 />
                            <span class="terminal-connection-error">{message}</span>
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
                        <div class="terminal-connection-progress">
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
    use crate::views::terminal::{
        terminal_settings::terminal_settings_model::{
            TerminalSettingsLoad, load_terminal_settings,
        },
        terminal_state::{TerminalFailure, TerminalSessions, TerminalStatus},
    };

    fn name(value: &str) -> HostSession {
        HostSession::local(mimux_models::SessionName::try_new(value.to_owned()).unwrap())
    }

    fn session(connection: ConnState, failure: Option<TerminalFailure>) -> TerminalSession {
        let mut sessions = TerminalSessions::default();
        let session_name = name("work");
        sessions.open(session_name.clone()).unwrap();
        let generation = sessions.find(&session_name).unwrap().generation;
        match failure {
            Some(failure) => {
                sessions.set_failure(&session_name, generation, failure);
            }
            None => {
                sessions.set_connection(&session_name, generation, connection);
            }
        }
        sessions.find(&session_name).unwrap().clone()
    }

    fn settings(font_size: &str, theme: &str) -> TerminalSettings {
        match load_terminal_settings(font_size, theme) {
            TerminalSettingsLoad::Valid(settings) => Some(settings),
            TerminalSettingsLoad::Repaired { .. } => None,
        }
        .unwrap()
    }

    #[test]
    fn renderer_mount_settings_track_only_renderer_preferences() {
        let base = settings("11", "ayu-mirage");
        let changed_font = settings("12", "ayu-mirage");
        let changed_theme = settings("11", "one-dark-pro");

        let base_mount = TerminalRendererMountSettings::from(&base);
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
            terminal_connection_presentation(None, None),
            TerminalConnectionPresentation::Hidden
        );
    }

    #[test]
    fn connection_controls_show_the_keybar_for_an_interactive_session() {
        let session = session(ConnState::Connected, None);

        assert_eq!(
            terminal_connection_presentation(Some(&session), None),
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
            terminal_connection_presentation(Some(&session), None),
            TerminalConnectionPresentation::Progress(TerminalStatus::Reconnecting {
                attempt: ReconnectAttempt::Third,
            })
        );
    }

    #[test]
    fn connection_controls_show_recovery_from_a_failure() {
        let session = session(ConnState::Failed, Some(TerminalFailure::RetryExhausted));

        assert_eq!(
            terminal_connection_presentation(Some(&session), None),
            TerminalConnectionPresentation::Recovery {
                failure: TerminalFailure::RetryExhausted,
            }
        );
    }

    fn host_unavailable(cause: mimux_models::RemoteHostUnavailableCause) -> RemoteHostUnavailable {
        RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("tower".to_owned()).unwrap(),
            "timed out".to_owned(),
            cause,
            mimux_models::RemoteHostConnection::default(),
        )
    }

    fn refused(cause: mimux_models::RemoteHostUnavailableCause) -> TerminalSession {
        session(
            ConnState::Failed,
            Some(TerminalFailure::Rejected(
                TerminalRejection::HostUnavailable(host_unavailable(cause)),
            )),
        )
    }

    #[test]
    fn connection_controls_give_an_away_host_the_away_panel_and_other_refusals_recovery() {
        for cause in [
            mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            mimux_models::RemoteHostUnavailableCause::WentToSleep {
                reason: mimux_models::RemoteHostSleepReason::Idle,
            },
        ] {
            assert_eq!(
                terminal_connection_presentation(Some(&refused(cause)), None),
                TerminalConnectionPresentation::HostAway {
                    unavailable: host_unavailable(cause),
                    reconnecting: false,
                },
                "{cause:?}"
            );
        }
        let unreachable = mimux_models::RemoteHostUnavailableCause::NetworkUnreachable;
        assert_eq!(
            terminal_connection_presentation(Some(&refused(unreachable)), None),
            TerminalConnectionPresentation::Recovery {
                failure: TerminalFailure::Rejected(TerminalRejection::HostUnavailable(
                    host_unavailable(unreachable)
                )),
            }
        );
    }

    #[test]
    fn connection_controls_keep_the_away_panel_while_the_terminal_tries_its_host_again() {
        let away = host_unavailable(mimux_models::RemoteHostUnavailableCause::AsleepOrOff);
        let trying = session(ConnState::Connecting, None);
        assert_eq!(
            terminal_connection_presentation(Some(&trying), Some(&away)),
            TerminalConnectionPresentation::HostAway {
                unavailable: away.clone(),
                reconnecting: true,
            }
        );
        assert_eq!(
            terminal_connection_presentation(Some(&trying), None),
            TerminalConnectionPresentation::Progress(TerminalStatus::Connecting)
        );
        assert_eq!(
            terminal_connection_presentation(
                Some(&session(ConnState::Connected, None)),
                Some(&away)
            ),
            TerminalConnectionPresentation::Interactive,
            "the terminal takes the panel's place once its host answers"
        );
        assert_eq!(
            terminal_connection_presentation(
                Some(&session(
                    ConnState::Failed,
                    Some(TerminalFailure::RetryExhausted)
                )),
                Some(&away)
            ),
            TerminalConnectionPresentation::Recovery {
                failure: TerminalFailure::RetryExhausted,
            }
        );
    }
}
