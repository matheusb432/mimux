//! Terminal-owned execution for actions shared by the command palette and keybar.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession, TerminalAction, TerminalActionDefinition, TerminalBuiltInAction, TerminalNamedKey,
    terminal::{AttachedTerminal, SessionCompanion},
    terminal_activity::TerminalTool,
};
use mimux_wire::terminal::input::{
    TerminalInput, TerminalKey, TerminalModifier, encode_terminal_input, terminal_action_bytes,
};

use super::{
    super::{
        api::ensure_terminal_tool_session::ensure_terminal_tool_session,
        terminal_model::terminal_input::terminal_arrow_key,
        terminal_state::TerminalSessionsContext,
    },
    terminal_floating_control_visibility::TerminalFloatingControlInteraction,
    terminal_paste_interaction::TerminalPasteInteraction,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::{
        grpc::module_status_message, toast::toast_context::ToastContext,
        ui::cardinal_direction::CardinalDirection,
    },
    views::{
        projects::workspace_navigation::ProjectWorkspaceNavigation,
        terminal::{
            terminal_actions::TerminalActionHandlers,
            terminal_model::terminal_tabs::TerminalTabDirection,
            terminal_navigation::TerminalNavigation,
            terminal_settings::terminal_settings_storage::TerminalSettingsContext,
        },
    },
};

#[derive(Clone, Copy)]
struct TerminalActionExecution {
    terminal_sessions: TerminalSessionsContext,
    terminal_settings: TerminalSettingsContext,
    navigation: TerminalNavigation,
    quick_upload: super::terminal_quick_upload::QuickUploadContext,
    app_navigation: AppNavigation,
    workspace: ProjectWorkspaceNavigation,
    paste_interaction: StoredValue<TerminalPasteInteraction>,
    selection_interaction: StoredValue<TerminalSelectionInteraction>,
    tool_companions: ToolCompanionRequests,
}

/// Opening sessions' tool companions: whether a request is on its way, so a second tap cannot
/// type the tool's command into its companion again.
#[derive(Clone, Copy)]
struct ToolCompanionRequests {
    pending: RwSignal<bool>,
    client: StoredValue<MimuxClient>,
    toasts: ToastContext,
    locale: mimux_i18n::Locale,
}

impl TerminalActionExecution {
    fn from_context() -> Self {
        let locale = mimux_i18n::use_i18n().get_locale_untracked();
        let terminal_sessions = expect_context::<TerminalSessionsContext>();
        Self {
            terminal_sessions,
            navigation: expect_context(),
            terminal_settings: expect_context::<TerminalSettingsContext>(),
            quick_upload: expect_context::<super::terminal_quick_upload::QuickUploadContext>(),
            app_navigation: use_app_navigation(),
            workspace: expect_context(),
            paste_interaction: StoredValue::new(TerminalPasteInteraction::new(
                terminal_sessions,
                expect_context::<ToastContext>(),
                locale,
            )),
            selection_interaction: StoredValue::new(
                expect_context::<TerminalSelectionInteraction>(),
            ),
            tool_companions: ToolCompanionRequests {
                pending: RwSignal::new(false),
                client: StoredValue::new(expect_context()),
                toasts: expect_context(),
                locale,
            },
        }
    }

    fn handlers(self) -> TerminalActionHandlers {
        TerminalActionHandlers::new(
            Callback::new(move |selection| self.is_available(&selection)),
            Callback::new(move |selection| self.activate(&selection)),
        )
        .with_pressed(Callback::new(move |selection| self.is_pressed(&selection)))
    }

    fn is_pressed(self, selection: &TerminalAction) -> Option<bool> {
        match selection.definition() {
            TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Control) => {
                Some(self.terminal_sessions.armed_modifier.get() == Some(TerminalModifier::Ctrl))
            }
            TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::Alt) => {
                Some(self.terminal_sessions.armed_modifier.get() == Some(TerminalModifier::Alt))
            }
            TerminalActionDefinition::BuiltIn(TerminalBuiltInAction::ToggleTasks) => {
                Some(self.workspace.tasks_open.get())
            }
            TerminalActionDefinition::BuiltIn(
                action @ (TerminalBuiltInAction::TogglePwf | TerminalBuiltInAction::ToggleGtl),
            ) => action
                .toggled_tool()
                .map(|tool| self.shown_companion() == Some(SessionCompanion::Tool(tool))),
            TerminalActionDefinition::BuiltIn(_)
            | TerminalActionDefinition::KeyCombination(_)
            | TerminalActionDefinition::Text(_) => None,
        }
    }

    fn is_available(self, selection: &TerminalAction) -> bool {
        match selection.definition() {
            TerminalActionDefinition::KeyCombination(_) | TerminalActionDefinition::Text(_) => {
                terminal_input_available(self.terminal_sessions)
            }
            TerminalActionDefinition::BuiltIn(action) => self.built_in_is_available(*action),
        }
    }

    fn built_in_is_available(self, action: TerminalBuiltInAction) -> bool {
        match action {
            TerminalBuiltInAction::PreviousSession => self
                .navigation
                .target(TerminalTabDirection::Previous)
                .is_some(),
            TerminalBuiltInAction::NextSession => {
                self.navigation.target(TerminalTabDirection::Next).is_some()
            }
            TerminalBuiltInAction::QuickUpload => self.quick_upload.0.is_available(),
            TerminalBuiltInAction::ToggleTasks => self.workspace.project.get().is_some(),
            TerminalBuiltInAction::TogglePwf | TerminalBuiltInAction::ToggleGtl => {
                self.workspace.project.get().is_some() && !self.tool_companions.pending.get()
            }
            TerminalBuiltInAction::OpenTerminalPicker
            | TerminalBuiltInAction::OpenSettings
            | TerminalBuiltInAction::CycleTheme => true,
            TerminalBuiltInAction::PasteClipboard => {
                self.terminal_sessions.active_terminal_is_interactive()
                    && self
                        .paste_interaction
                        .with_value(TerminalPasteInteraction::can_paste)
            }
            TerminalBuiltInAction::BeginSelection => {
                self.terminal_sessions.active_terminal_is_interactive()
                    && self
                        .selection_interaction
                        .with_value(TerminalSelectionInteraction::can_begin_selection)
            }
            TerminalBuiltInAction::Escape
            | TerminalBuiltInAction::Tab
            | TerminalBuiltInAction::Control
            | TerminalBuiltInAction::Alt
            | TerminalBuiltInAction::Interrupt
            | TerminalBuiltInAction::Backspace
            | TerminalBuiltInAction::Left
            | TerminalBuiltInAction::Up
            | TerminalBuiltInAction::Down
            | TerminalBuiltInAction::Right
            | TerminalBuiltInAction::Home
            | TerminalBuiltInAction::End => terminal_input_available(self.terminal_sessions),
        }
    }

    fn activate(self, selection: &TerminalAction) -> bool {
        match selection.definition() {
            TerminalActionDefinition::KeyCombination(_) | TerminalActionDefinition::Text(_) => {
                self.activate_custom(selection)
            }
            TerminalActionDefinition::BuiltIn(action) => self.activate_built_in(*action),
        }
    }

    fn activate_custom(self, action: &TerminalAction) -> bool {
        if !terminal_input_available_untracked(self.terminal_sessions) {
            return false;
        }
        let Some(bytes) = terminal_action_bytes(action.definition()) else {
            return false;
        };
        self.terminal_sessions
            .try_with_active_capabilities_untracked(|capabilities| {
                (capabilities.send)(&bytes);
            })
    }

    fn activate_built_in(self, action: TerminalBuiltInAction) -> bool {
        match action {
            TerminalBuiltInAction::PreviousSession => {
                self.navigation.navigate(TerminalTabDirection::Previous)
            }
            TerminalBuiltInAction::NextSession => {
                self.navigation.navigate(TerminalTabDirection::Next)
            }
            TerminalBuiltInAction::QuickUpload => self.quick_upload.0.open(),
            TerminalBuiltInAction::ToggleTasks => {
                if self.workspace.project.get_untracked().is_none() {
                    return false;
                }
                self.workspace.toggle_tasks.run(());
                true
            }
            TerminalBuiltInAction::TogglePwf => self.toggle_tool(TerminalTool::Pwf),
            TerminalBuiltInAction::ToggleGtl => self.toggle_tool(TerminalTool::Gtl),
            // Escape dismisses a selection without reaching the program, which may treat it as
            // an interrupt.
            TerminalBuiltInAction::Escape => {
                if self
                    .selection_interaction
                    .with_value(TerminalSelectionInteraction::is_selecting_untracked)
                {
                    self.selection_interaction
                        .with_value(TerminalSelectionInteraction::cancel_selection);
                    return true;
                }
                send_input(
                    self.terminal_sessions,
                    TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::Escape)),
                )
            }
            TerminalBuiltInAction::Tab => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::Tab)),
            ),
            TerminalBuiltInAction::Control => {
                toggle_modifier(self.terminal_sessions, TerminalModifier::Ctrl)
            }
            TerminalBuiltInAction::Alt => {
                toggle_modifier(self.terminal_sessions, TerminalModifier::Alt)
            }
            TerminalBuiltInAction::Interrupt => send_interrupt(self.terminal_sessions),
            TerminalBuiltInAction::Backspace => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::Backspace)),
            ),
            TerminalBuiltInAction::Left => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::ArrowLeft)),
            ),
            TerminalBuiltInAction::Up => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::ArrowUp)),
            ),
            TerminalBuiltInAction::Down => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::ArrowDown)),
            ),
            TerminalBuiltInAction::Right => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::ArrowRight)),
            ),
            TerminalBuiltInAction::Home => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::Home)),
            ),
            TerminalBuiltInAction::End => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Named(TerminalNamedKey::End)),
            ),
            TerminalBuiltInAction::OpenTerminalPicker => {
                self.app_navigation.terminal.picker();
                true
            }
            TerminalBuiltInAction::PasteClipboard => self
                .paste_interaction
                .with_value(TerminalPasteInteraction::paste_clipboard),
            TerminalBuiltInAction::BeginSelection => self
                .selection_interaction
                .with_value(TerminalSelectionInteraction::begin_selection),
            TerminalBuiltInAction::OpenSettings => {
                self.app_navigation.terminal.settings();
                true
            }
            TerminalBuiltInAction::CycleTheme => {
                let next_theme = self
                    .terminal_settings
                    .settings
                    .get_untracked()
                    .terminal_theme()
                    .next();
                self.terminal_settings.set_terminal_theme.run(next_theme);
                true
            }
        }
    }
}

impl ToolCompanionRequests {
    /// Shows the tool's companion in `session`'s stream once the server found or started it, while
    /// `session` is still the shown tab.
    fn settle(
        self,
        tool: TerminalTool,
        session: &HostSession,
        ensured: Result<(), tonic::Status>,
        execution: &TerminalActionExecution,
    ) {
        self.pending.try_set(false);
        if let Err(status) = ensured {
            let reason = module_status_message(self.locale, &status);
            self.toasts.error(td_string!(
                self.locale,
                terminal_actions.tool_open_failed,
                tool = tool.as_str(),
                reason = reason
            ));
            return;
        }
        if execution.workspace.target.get_untracked().as_ref() == Some(session) {
            execution.show(AttachedTerminal::Companion(SessionCompanion::Tool(tool)));
        }
    }
}

impl TerminalActionExecution {
    /// The companion the shown tab's stream shows in place of its session, if any.
    fn shown_companion(self) -> Option<SessionCompanion> {
        let shown = self.workspace.target.get()?;
        self.terminal_sessions
            .sessions
            .with(|sessions| sessions.shown_companion(&shown))
    }

    fn show(self, attached: AttachedTerminal) {
        self.terminal_sessions
            .try_with_active_capabilities_untracked(|capabilities| (capabilities.show)(attached));
    }

    /// Shows the shown session's companion for `tool` in its tab, starting it as needed, or the
    /// session again from that companion.
    fn toggle_tool(self, tool: TerminalTool) -> bool {
        let Some(shown) = self.workspace.target.get_untracked() else {
            return false;
        };
        if self.workspace.project.with_untracked(Option::is_none) {
            return false;
        }
        let shown_companion = self
            .terminal_sessions
            .sessions
            .with_untracked(|sessions| sessions.shown_companion(&shown));
        if shown_companion == Some(SessionCompanion::Tool(tool)) {
            self.show(AttachedTerminal::Session);
            return true;
        }
        let requests = self.tool_companions;
        if requests.pending.get_untracked() {
            return false;
        }
        requests.pending.set(true);
        let client = requests.client.get_value();
        spawn_local(async move {
            let ensured = ensure_terminal_tool_session(&client, &shown, tool).await;
            requests.settle(tool, &shown, ensured, &self);
        });
        true
    }
}

pub(in crate::views::terminal) fn provide_terminal_action_handlers() {
    provide_context(TerminalActionExecution::from_context().handlers());
}

fn terminal_input_available(terminal_sessions: TerminalSessionsContext) -> bool {
    terminal_sessions.active_terminal_is_interactive()
        && terminal_sessions.has_active_capabilities()
}

fn terminal_input_available_untracked(terminal_sessions: TerminalSessionsContext) -> bool {
    terminal_sessions.active_terminal_is_interactive_untracked()
        && terminal_sessions.has_active_capabilities_untracked()
}

pub(super) fn send_input(terminal_sessions: TerminalSessionsContext, input: TerminalInput) -> bool {
    if !terminal_input_available_untracked(terminal_sessions) {
        return false;
    }
    let armed_modifier = terminal_sessions.armed_modifier.get_untracked();
    let encoding = encode_terminal_input(input, armed_modifier);
    let next_modifier = encoding.armed_modifier();
    if armed_modifier != next_modifier {
        terminal_sessions.armed_modifier.set(next_modifier);
    }
    terminal_sessions.try_with_active_capabilities_untracked(|capabilities| {
        (capabilities.send)(encoding.bytes());
    })
}

pub(super) fn begin_arrow_drive(
    terminal_sessions: TerminalSessionsContext,
    interaction: TerminalFloatingControlInteraction,
) -> bool {
    let available = terminal_sessions.has_active_capabilities_untracked();
    if available {
        interaction.start_interaction();
    }
    available
}

pub(super) fn send_arrow_key(
    terminal_sessions: TerminalSessionsContext,
    direction: CardinalDirection,
) {
    send_input(
        terminal_sessions,
        TerminalInput::Key(terminal_arrow_key(direction)),
    );
}

fn toggle_modifier(terminal_sessions: TerminalSessionsContext, modifier: TerminalModifier) -> bool {
    if !terminal_input_available_untracked(terminal_sessions) {
        return false;
    }
    terminal_sessions.armed_modifier.update(|current| {
        *current = if *current == Some(modifier) {
            None
        } else {
            Some(modifier)
        };
    });
    haptic();
    true
}

fn send_interrupt(terminal_sessions: TerminalSessionsContext) -> bool {
    let activated = send_input(
        terminal_sessions,
        TerminalInput::Key(TerminalKey::Interrupt),
    );
    if activated {
        haptic();
    }
    activated
}

fn haptic() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let navigator = window.navigator();
    let has_vibrate = js_sys::Reflect::has(
        navigator.as_ref(),
        &wasm_bindgen::JsValue::from_str("vibrate"),
    )
    .unwrap_or(false);
    if has_vibrate {
        let _ = navigator.vibrate_with_duration(10);
    }
}
