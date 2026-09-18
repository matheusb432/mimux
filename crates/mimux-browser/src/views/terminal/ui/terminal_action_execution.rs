//! Terminal-owned execution for actions shared by the command palette and keybar.

use leptos::prelude::*;
use mimux_models::{Project, TerminalAction, TerminalActionDefinition, TerminalBuiltInAction};

use super::{
    super::{
        available_terminal_sessions::AvailableTerminalSessionsContext,
        terminal_model::{
            project_sessions::project_for_session,
            terminal_input::{
                TerminalInput, TerminalKey, TerminalModifier, encode_terminal_input,
                terminal_action_bytes,
            },
        },
        terminal_state::TerminalSessionsContext,
    },
    project_sessions::ProjectSessionsContext,
    terminal_paste_interaction::TerminalPasteInteraction,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::{
    app::application_navigation::{AppNavigation, use_app_navigation},
    shared::toast::toast_context::ToastContext,
    views::{
        projects::{api::query::use_list_projects, enabled_projects},
        terminal::{
            terminal_actions::TerminalActionHandlers,
            terminal_settings::terminal_settings_storage::TerminalSettingsContext,
        },
    },
};

#[derive(Clone, Copy)]
struct TerminalActionExecution {
    terminal_sessions: TerminalSessionsContext,
    available_terminal_sessions: AvailableTerminalSessionsContext,
    projects: LocalResource<Result<Vec<Project>, crate::shared::grpc::RequestError>>,
    project_sessions: ProjectSessionsContext,
    terminal_settings: TerminalSettingsContext,
    quick_upload: super::terminal_quick_upload::QuickUploadContext,
    app_navigation: AppNavigation,
    paste_interaction: StoredValue<TerminalPasteInteraction>,
    selection_interaction: StoredValue<TerminalSelectionInteraction>,
}

impl TerminalActionExecution {
    fn from_context() -> Self {
        let locale = mimux_i18n::use_i18n().get_locale_untracked();
        let terminal_sessions = expect_context::<TerminalSessionsContext>();
        Self {
            terminal_sessions,
            available_terminal_sessions: expect_context::<AvailableTerminalSessionsContext>(),
            projects: use_list_projects(),
            project_sessions: expect_context::<ProjectSessionsContext>(),
            terminal_settings: expect_context::<TerminalSettingsContext>(),
            quick_upload: expect_context::<super::terminal_quick_upload::QuickUploadContext>(),
            app_navigation: use_app_navigation(),
            paste_interaction: StoredValue::new(TerminalPasteInteraction::new(
                terminal_sessions,
                expect_context::<ToastContext>(),
                locale,
            )),
            selection_interaction: StoredValue::new(
                expect_context::<TerminalSelectionInteraction>(),
            ),
        }
    }

    fn handlers(self) -> TerminalActionHandlers {
        TerminalActionHandlers::new(
            Callback::new(move |selection| self.is_available(&selection)),
            Callback::new(move |selection| self.activate(&selection)),
        )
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
            TerminalBuiltInAction::QuickUpload => self.quick_upload.0.is_available(),
            TerminalBuiltInAction::OpenTerminalPicker
            | TerminalBuiltInAction::OpenSettings
            | TerminalBuiltInAction::CycleTheme => true,
            TerminalBuiltInAction::CreateProjectSession => project_sessions_available(
                self.terminal_sessions,
                self.available_terminal_sessions,
                self.projects,
                self.project_sessions,
            ),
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
            TerminalBuiltInAction::QuickUpload => self.quick_upload.0.open(),
            TerminalBuiltInAction::Escape => {
                send_input(self.terminal_sessions, TerminalInput::Key(TerminalKey::Esc))
            }
            TerminalBuiltInAction::Tab => {
                send_input(self.terminal_sessions, TerminalInput::Key(TerminalKey::Tab))
            }
            TerminalBuiltInAction::Control => {
                toggle_modifier(self.terminal_sessions, TerminalModifier::Ctrl)
            }
            TerminalBuiltInAction::Alt => {
                toggle_modifier(self.terminal_sessions, TerminalModifier::Alt)
            }
            TerminalBuiltInAction::Interrupt => send_interrupt(self.terminal_sessions),
            TerminalBuiltInAction::Backspace => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Backspace),
            ),
            TerminalBuiltInAction::Left => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Left),
            ),
            TerminalBuiltInAction::Up => {
                send_input(self.terminal_sessions, TerminalInput::Key(TerminalKey::Up))
            }
            TerminalBuiltInAction::Down => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Down),
            ),
            TerminalBuiltInAction::Right => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Right),
            ),
            TerminalBuiltInAction::Home => send_input(
                self.terminal_sessions,
                TerminalInput::Key(TerminalKey::Home),
            ),
            TerminalBuiltInAction::End => {
                send_input(self.terminal_sessions, TerminalInput::Key(TerminalKey::End))
            }
            TerminalBuiltInAction::OpenTerminalPicker => {
                self.app_navigation.terminal.picker();
                true
            }
            TerminalBuiltInAction::CreateProjectSession => open_project_sessions(
                self.terminal_sessions,
                self.available_terminal_sessions,
                self.projects,
                self.project_sessions,
            ),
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

fn project_sessions_available(
    terminal_sessions: TerminalSessionsContext,
    available_terminal_sessions: AvailableTerminalSessionsContext,
    projects_resource: LocalResource<Result<Vec<Project>, crate::shared::grpc::RequestError>>,
    creator: ProjectSessionsContext,
) -> bool {
    let projects = enabled_projects(
        projects_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default(),
    );
    let Some(Ok(available_session_names)) = available_terminal_sessions.session_names() else {
        return false;
    };
    terminal_sessions.active_terminal.with(|active| {
        active
            .as_ref()
            .and_then(|name| project_for_session(&projects, &available_session_names, name))
            .is_some_and(|_| creator.can_open())
    })
}

fn open_project_sessions(
    terminal_sessions: TerminalSessionsContext,
    available_terminal_sessions: AvailableTerminalSessionsContext,
    projects_resource: LocalResource<Result<Vec<Project>, crate::shared::grpc::RequestError>>,
    creator: ProjectSessionsContext,
) -> bool {
    let Some(active_session) = terminal_sessions.active_terminal.get_untracked() else {
        return false;
    };
    let projects = enabled_projects(
        projects_resource
            .get_untracked()
            .and_then(Result::ok)
            .unwrap_or_default(),
    );
    let Some(Ok(available_session_names)) = available_terminal_sessions.session_names_untracked()
    else {
        return false;
    };
    let Some(project) = project_for_session(&projects, &available_session_names, &active_session)
    else {
        return false;
    };
    creator.open(project.clone());
    true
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
