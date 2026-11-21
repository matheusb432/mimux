//! Terminal-owned execution for actions shared by the command palette and keybar.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::td_string;
use mimux_client::MimuxClient;
use mimux_models::{
    TerminalAction, TerminalActionDefinition, TerminalBuiltInAction, TerminalNamedKey,
    terminal_activity::TerminalTool,
};
use mimux_wire::terminal::input::{
    TerminalInput, TerminalKey, TerminalModifier, encode_terminal_input, terminal_action_bytes,
};

use super::{
    super::{
        api::ensure_terminal_tool_session::{EnsuredToolTab, ensure_terminal_tool_session},
        terminal_model::{
            terminal_input::terminal_arrow_key,
            tool_tabs::{ToolTabOrigins, ToolTabStep, shows_tool_tab, tool_tab_step},
        },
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
    tool_tabs: ToolTabRequests,
}

/// Opening tools' tabs: the tab each was opened from, and whether a request is on its way, so a
/// second tap cannot type the tool's command into its tab again.
#[derive(Clone, Copy)]
struct ToolTabRequests {
    origins: StoredValue<ToolTabOrigins>,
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
            tool_tabs: ToolTabRequests {
                origins: StoredValue::new(ToolTabOrigins::default()),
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
            ) => action.toggled_tool().map(|tool| self.shows_tool_tab(tool)),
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
                self.workspace.project.get().is_some() && !self.tool_tabs.pending.get()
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

impl ToolTabRequests {
    /// Shows the tool's tab once the server found or started it, remembering `shown` as the tab
    /// to return to.
    fn settle(
        self,
        tool: TerminalTool,
        shown: mimux_models::HostSession,
        ensured: Result<EnsuredToolTab, tonic::Status>,
        navigation: crate::app::application_navigation::TerminalNavigation,
    ) {
        self.pending.try_set(false);
        let tab = match ensured {
            Ok(tab) => tab,
            Err(status) => {
                let reason = module_status_message(self.locale, &status);
                self.toasts.error(td_string!(
                    self.locale,
                    terminal_actions.tool_open_failed,
                    tool = tool.as_str(),
                    reason = reason
                ));
                return;
            }
        };
        self.origins
            .update_value(|origins| origins.remember(tab.session.clone(), shown));
        if tab.created {
            navigation.created(tab.session);
        } else {
            navigation.terminal(tab.session);
        }
    }
}

impl TerminalActionExecution {
    fn shows_tool_tab(self, tool: TerminalTool) -> bool {
        let Some(shown) = self.workspace.target.get() else {
            return false;
        };
        self.workspace.project.with(|project| {
            project
                .as_ref()
                .is_some_and(|project| shows_tool_tab(project, &shown, tool))
        })
    }

    /// Opens the shown tab's project's tab for `tool`, or returns from it.
    fn toggle_tool(self, tool: TerminalTool) -> bool {
        let (Some(project), Some(shown)) = (
            self.workspace.project.get_untracked(),
            self.workspace.target.get_untracked(),
        ) else {
            return false;
        };
        let step = self
            .tool_tabs
            .origins
            .with_value(|origins| tool_tab_step(&project, &shown, tool, origins));
        if let ToolTabStep::Return(origin) = step {
            self.app_navigation.terminal.terminal(origin);
            return true;
        }
        let requests = self.tool_tabs;
        if requests.pending.get_untracked() {
            return false;
        }
        requests.pending.set(true);
        let client = requests.client.get_value();
        let navigation = self.app_navigation.terminal;
        spawn_local(async move {
            let ensured = ensure_terminal_tool_session(&client, &shown, project.id(), tool).await;
            requests.settle(tool, shown, ensured, navigation);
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
