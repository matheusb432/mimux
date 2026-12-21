//! The session window's side of its keybindings: the window actions Ghostty's bindings perform
//! there, with Ghostty's rule for whether each performed, and a reloaded configuration applied to
//! every tab and to tabs opened later.

use std::rc::Weak;

use gtk4::prelude::*;
use mimux_gui::{
    keybindings::WindowAction,
    quake::list::QuakeListCommand,
    tab_terminal::{TabTerminal, UserInputSender},
    window_shell::{TabStep, WindowShell, side_panel::SidePanel},
};

use super::SessionWindow;
use crate::{
    backend::terminal_settings,
    style::{self, ChromeColors},
    tab_actions::TabAction,
    terminal_config::TerminalConfigLoad,
    terminal_input::{BindingWindow, perform_toplevel_action},
};

/// Runs the window actions of the window's keybindings while the window lives.
pub(super) struct SessionBindings(pub(super) Weak<SessionWindow>);

impl BindingWindow for SessionBindings {
    fn perform(&self, action: WindowAction) -> bool {
        self.0
            .upgrade()
            .is_some_and(|session| session.perform_binding(action))
    }

    fn swipe_tab(&self, step: TabStep) {
        if let Some(session) = self.0.upgrade() {
            session.change_tabs(|shell| shell.swipe_tab(step));
        }
    }

    fn terminals(&self) -> Vec<UserInputSender> {
        let Some(session) = self.0.upgrade() else {
            return Vec::new();
        };
        let shell = session.shell.borrow();
        shell
            .surface_ids()
            .into_iter()
            .filter_map(|id| shell.terminal(id))
            .map(TabTerminal::input)
            .collect()
    }
}

impl SessionWindow {
    /// Performs `action`; returns whether it did, as Ghostty's GTK window reports it, such as a
    /// tab switch that changed the selected tab.
    fn perform_binding(&self, action: WindowAction) -> bool {
        match action {
            WindowAction::OpenPalette | WindowAction::TogglePalette | WindowAction::CloseTab(_)
                if !self.capabilities.session_palette =>
            {
                false
            }
            WindowAction::OpenPalette => self.open_palette(),
            WindowAction::TogglePalette => self.toggle_palette(),
            WindowAction::CloseTab(mode) => self.change_tabs(|shell| shell.close_tabs(mode)),
            WindowAction::PreviousTab => {
                self.change_tabs(|shell| shell.step_tab(TabStep::Previous))
            }
            WindowAction::NextTab => self.change_tabs(|shell| shell.step_tab(TabStep::Next)),
            WindowAction::LastTab => self.change_tabs(|shell| shell.goto_tab(usize::MAX)),
            WindowAction::GotoTab(position) => self.change_tabs(|shell| shell.goto_tab(position)),
            WindowAction::MoveTab(offset) => self.change_tabs(|shell| shell.move_shown_tab(offset)),
            WindowAction::ReloadConfig => {
                self.config_reload.reload();
                true
            }
            WindowAction::OpenSettings if !self.capabilities.settings_tab => {
                self.toggle_side_panel(SidePanel::Appearance)
            }
            WindowAction::OpenSettings => self.change_tabs(WindowShell::open_settings),
            WindowAction::FontSize(change) => {
                let changed = self.content.change_font_size(change);
                self.relayout();
                changed
            }
            // The terminal surface pastes into the terminal that received the key.
            WindowAction::Paste(_) => false,
            WindowAction::ToggleAgentsPanel => self.toggle_side_panel(SidePanel::Agents),
            WindowAction::ToggleBranchesPanel => self.toggle_side_panel(SidePanel::Branches),
            // A window without a task picker ignores it.
            WindowAction::ToggleTaskPicker => self.change_tabs(WindowShell::toggle_task_picker),
            WindowAction::TogglePin => self.toggle_quake_pin(),
            WindowAction::ToggleFullscreen
            | WindowAction::ToggleMaximize
            | WindowAction::CloseWindow => perform_toplevel_action(&self.window, action),
        }
    }

    /// Changes the shell's tabs and redraws when `change` reports a change; the quake's list then
    /// steps aside for the session it switched to.
    fn change_tabs(&self, change: impl FnOnce(&mut WindowShell) -> bool) -> bool {
        let changed = change(&mut self.shell.borrow_mut());
        if changed {
            self.close_quake_list();
            self.refresh();
        }
        changed
    }

    /// Shows the session palette's sessions without a tab through the window's `new-tab` action,
    /// which owns opening it; the quake starts a session beside the shown one instead, or opens
    /// its session list while no tab shows, and opens a local shell while its server does not
    /// answer.
    fn open_palette(&self) -> bool {
        if self.shell.borrow().new_tab_opens_local_shell() {
            self.open_local_shell();
            return true;
        }
        if self.session_list.is_some() {
            self.quake_command(QuakeListCommand::NewTab);
            return true;
        }
        WidgetExt::activate_action(&self.window, TabAction::New.detailed(), None).is_ok()
    }

    /// Ghostty's `toggle_command_palette`: shows the palette with every session, or hides it
    /// when a tab can take its place. The quake toggles its session list, under any picker it
    /// opened.
    fn toggle_palette(&self) -> bool {
        if self.session_list.is_some() && !self.shell.borrow().palette_shown() {
            self.quake_command(QuakeListCommand::Toggle);
            return true;
        }
        self.change_tabs(WindowShell::toggle_picker)
    }

    /// Lays the shown terminal out again after its font, padding, or start column changed.
    pub(super) fn relayout(&self) {
        if let Some(pixels) = self.content.pixels() {
            self.surface_resized(pixels);
        }
    }

    /// Applies a reloaded configuration: the background, every terminal's colors, cursor, and
    /// input settings, and the surface's font, padding, shaders, and keybindings.
    pub(super) fn apply_config(&self, load: TerminalConfigLoad) {
        let config = load.config;
        self.shader_pictures.set_style(&config.ghostty);
        let colors = ChromeColors::from_config(&config.ghostty);
        style::set_colors(&self.style, colors);
        style::show_window_background(&self.window, colors);
        {
            let mut shell = self.shell.borrow_mut();
            shell.set_terminal_settings(terminal_settings(&config));
            shell.set_tab_inherit_working_directory(config.ghostty.tab_inherit_working_directory);
        }
        self.frame.show_shortcuts(&config.keybindings);
        self.content.apply_config(config);
        self.relayout();
    }
}
