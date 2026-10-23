//! The session window's side of its keybindings: the window actions Ghostty's bindings perform
//! there, with Ghostty's rule for whether each performed, and a reloaded configuration applied to
//! every tab and to tabs opened later.

use std::rc::Weak;

use gtk4::prelude::*;
use mimux_gui::{
    keybindings::WindowAction,
    quake::list::{ListOpening, QuakeListCommand},
    tab_terminal::{TabTerminal, UserInputSender},
    window_shell::{
        WindowShell,
        tabs::{NativeTabId, Selection, SessionTab},
    },
};
use mimux_models::ghostty::config::keybind::CloseTabMode;

use super::SessionWindow;
use crate::{
    backend::terminal_settings,
    style::{self, TerminalBackground},
    tab_actions::TabAction,
    terminal_config::TerminalConfigLoad,
    terminal_input::{BindingWindow, perform_toplevel_action},
    window_view::{TabStep, adjacent_tab},
};

/// Runs the window actions of the window's keybindings while the window lives.
pub(super) struct SessionBindings(pub(super) Weak<SessionWindow>);

impl BindingWindow for SessionBindings {
    fn perform(&self, action: WindowAction) -> bool {
        self.0
            .upgrade()
            .is_some_and(|session| session.perform_binding(action))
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
            WindowAction::OpenPalette => self.open_palette(),
            WindowAction::TogglePalette => self.toggle_palette(),
            WindowAction::CloseTab(mode) => self.change_tabs(|shell| close_tabs(shell, mode)),
            WindowAction::PreviousTab => {
                self.change_tabs(|shell| step_tab(shell, TabStep::Previous))
            }
            WindowAction::NextTab => self.change_tabs(|shell| step_tab(shell, TabStep::Next)),
            WindowAction::LastTab => self.change_tabs(|shell| goto_tab(shell, usize::MAX)),
            WindowAction::GotoTab(position) => self.change_tabs(|shell| goto_tab(shell, position)),
            WindowAction::ReloadConfig => {
                self.config_reload.reload();
                true
            }
            WindowAction::FontSize(change) => {
                let changed = self.content.change_font_size(change);
                self.relayout();
                changed
            }
            // The terminal surface pastes into the terminal that received the key.
            WindowAction::Paste(_) => false,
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

    /// Shows the session palette through the window's `new-tab` action, which owns opening it;
    /// the quake opens its own session list for the keyboard instead.
    fn open_palette(&self) -> bool {
        if self.is_quake() {
            self.quake_command(QuakeListCommand::Open(ListOpening::Keyboard));
            return true;
        }
        WidgetExt::activate_action(&self.window, TabAction::New.detailed(), None).is_ok()
    }

    /// Ghostty's `toggle_command_palette`: hides the palette when a tab can take its place. The
    /// quake toggles its session list, under any picker it opened.
    fn toggle_palette(&self) -> bool {
        if self.is_quake() && !self.shell.borrow().palette_shown() {
            self.quake_command(QuakeListCommand::Toggle);
            return true;
        }
        if !self.shell.borrow().palette_shown() {
            return self.open_palette();
        }
        self.change_tabs(|shell| {
            shell.dismiss_picker();
            !shell.palette_shown()
        })
    }

    /// Lays the shown terminal out again after its font or padding changed.
    fn relayout(&self) {
        if let Some(pixels) = self.content.pixels() {
            self.surface_resized(pixels);
        }
    }

    /// Applies a reloaded configuration: the background, every terminal's colors, cursor, and
    /// input settings, and the surface's font, padding, shaders, and keybindings.
    pub(super) fn apply_config(&self, load: TerminalConfigLoad) {
        let config = load.config;
        let background = TerminalBackground::from_config(&config.ghostty);
        style::set_background(&self.style, background);
        style::show_window_background(&self.window, background);
        self.shell
            .borrow_mut()
            .set_terminal_settings(terminal_settings(&config));
        self.content.apply_config(config);
        self.relayout();
    }
}

/// The session tab the window shows, behind the palette when it is open.
fn current_tab(shell: &WindowShell) -> Option<NativeTabId> {
    match shell.tabs().selection() {
        Selection::Session(tab) => Some(tab.id()),
        Selection::Picker(_) => shell.tabs().behind_picker().map(SessionTab::id),
        Selection::Nothing => None,
    }
}

/// Ghostty's `close_tab`; closing this tab while the palette shows closes the palette, as the
/// tab row's close shortcut always did.
fn close_tabs(shell: &mut WindowShell, mode: CloseTabMode) -> bool {
    let ids: Vec<_> = shell.tabs().sessions().iter().map(SessionTab::id).collect();
    let closing: Vec<_> = match (mode, shell.tabs().selection()) {
        (CloseTabMode::This, Selection::Session(tab)) => vec![tab.id()],
        (CloseTabMode::This, Selection::Picker(_)) => {
            if !shell.tabs().picker_closable() {
                return false;
            }
            shell.dismiss_picker();
            return true;
        }
        (CloseTabMode::This, Selection::Nothing) => return false,
        (CloseTabMode::Other, _) => {
            let Some(current) = current_tab(shell) else {
                return false;
            };
            ids.into_iter().filter(|id| *id != current).collect()
        }
        (CloseTabMode::Right, _) => {
            let Some(current) = current_tab(shell) else {
                return false;
            };
            ids.into_iter()
                .skip_while(|id| *id != current)
                .skip(1)
                .collect()
        }
    };
    for id in &closing {
        shell.close_by_user(*id);
    }
    !closing.is_empty()
}

/// Ghostty's `previous_tab` and `next_tab`, which wrap around and perform only when the selected
/// tab changes, so with one tab the key reaches the program.
fn step_tab(shell: &mut WindowShell, step: TabStep) -> bool {
    let ids: Vec<_> = shell.tabs().sessions().iter().map(SessionTab::id).collect();
    let current = selected_session(shell);
    match adjacent_tab(&ids, current, step) {
        Some(id) if Some(id) != current => {
            shell.select(id);
            true
        }
        _ => false,
    }
}

/// Ghostty's `goto_tab`: a one-based position, where positions past the last select the last;
/// performs only when the selected tab changes.
fn goto_tab(shell: &mut WindowShell, position: usize) -> bool {
    let ids: Vec<_> = shell.tabs().sessions().iter().map(SessionTab::id).collect();
    match tab_at(&ids, position) {
        Some(id) if selected_session(shell) != Some(id) => {
            shell.select(id);
            true
        }
        _ => false,
    }
}

/// The tab at a one-based `position`, or the last for positions past it; none for `0`.
fn tab_at<T: Copy>(tabs: &[T], position: usize) -> Option<T> {
    let index = position.checked_sub(1)?;
    tabs.get(index).or_else(|| tabs.last()).copied()
}

fn selected_session(shell: &WindowShell) -> Option<NativeTabId> {
    match shell.tabs().selection() {
        Selection::Session(tab) => Some(tab.id()),
        Selection::Picker(_) | Selection::Nothing => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_past_the_last_tab_select_the_last_and_zero_selects_none() {
        let tabs = [10, 20, 30];
        assert_eq!(tab_at(&tabs, 1), Some(10));
        assert_eq!(tab_at(&tabs, 3), Some(30));
        assert_eq!(tab_at(&tabs, 8), Some(30));
        assert_eq!(tab_at(&tabs, usize::MAX), Some(30));
        assert_eq!(tab_at(&tabs, 0), None);
        assert_eq!(tab_at::<u8>(&[], 1), None);
    }
}
