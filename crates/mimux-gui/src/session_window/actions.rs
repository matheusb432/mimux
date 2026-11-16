//! The window's tab actions, and the commands its palette, task picker, quake session list, tab
//! row, and tab menus send to the shell.

use std::rc::{Rc, Weak};

use gtk4::{gio, glib, prelude::*};
use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_gui::{
    quake::list::{QuakeContext, QuakeListCommand},
    window_shell::{
        RequestedProfile, WindowShell,
        palette::{PaletteCommand, PalettePage},
        side_panel::SidePanel,
        tab_menu::TabMenuCommand,
        tabs::NativeTabId,
        task_picker::TaskPickerCommand,
    },
};

use super::{Chrome, SessionWindow};
use crate::{tab_actions::TabAction, tab_row::tab_menu::TabMenuHooks};

impl SessionWindow {
    /// `profile` is a profile's name or id.
    pub(crate) fn select_profile(&self, profile: String) {
        self.shell
            .borrow()
            .select_profile(RequestedProfile::NameOrId(profile));
    }

    pub(crate) fn open_settings(&self) {
        self.shell.borrow_mut().open_settings_when_connected();
        self.refresh();
    }

    pub(super) fn install_actions(self: &Rc<Self>) {
        for action in TabAction::ALL {
            let simple = gio::SimpleAction::new(action.name(), action.parameter_type());
            simple.connect_activate(glib::clone!(
                #[weak(rename_to = session)]
                self,
                move |_, parameter| session.activate(action, parameter)
            ));
            self.window.add_action(&simple);
        }
    }

    /// The quake's new-tab button toggles its session list, which steps aside for the other
    /// actions.
    fn activate(&self, action: TabAction, parameter: Option<&glib::Variant>) {
        if action == TabAction::New && self.is_quake() {
            if !self.shell.borrow().palette_shown() {
                self.quake_command(QuakeListCommand::Toggle);
            }
            return;
        }
        let tab = parameter
            .and_then(glib::Variant::get::<u64>)
            .and_then(|id| self.shell.borrow().tabs().find_in_row(id));
        if apply_tab_action(&mut self.shell.borrow_mut(), action, tab) {
            self.close_quake_list();
            self.refresh();
        }
    }

    /// Closes the quake's session list, unless the quake holds no session; redraw afterwards.
    pub(super) fn close_quake_list(&self) {
        if let Chrome::Quake(quake) = &self.chrome {
            let shell = self.shell.borrow();
            quake
                .list
                .borrow_mut()
                .command(QuakeListCommand::Close, &QuakeContext::from_shell(&shell));
        }
    }

    /// Runs a quake list command and applies its effect to the shell.
    pub(super) fn quake_command(&self, command: QuakeListCommand) {
        let Chrome::Quake(quake) = &self.chrome else {
            return;
        };
        let effect = {
            let shell = self.shell.borrow();
            quake
                .list
                .borrow_mut()
                .command(command, &QuakeContext::from_shell(&shell))
        };
        if let Some(effect) = effect {
            effect.apply(&mut self.shell.borrow_mut());
        }
        self.refresh();
    }

    pub(super) fn palette_command(&self, command: PaletteCommand) {
        self.shell.borrow_mut().palette_command(command);
        self.refresh();
    }

    pub(super) fn task_picker_command(&self, command: TaskPickerCommand) {
        self.shell.borrow_mut().task_picker_command(command);
        self.refresh();
    }

    pub(super) fn clear_tab_move_failure(&self, id: u64) {
        self.shell.borrow_mut().clear_tab_move_failure(id);
        self.refresh();
    }

    /// Shows a drop on the tab row and asks the desktop to save it.
    pub(super) fn move_tabs(&self, drop: MoveDesktopTabs) {
        self.shell.borrow_mut().move_tabs(drop);
        self.refresh();
    }

    /// Does what an item of tab `id`'s menu asks: Show in Agents panel also scrolls to the agent's
    /// row, and pins and the Closed list it unfolds are remembered.
    fn tab_menu_command(&self, id: NativeTabId, command: TabMenuCommand) {
        let revealed = match &command {
            TabMenuCommand::ShowAgent(key) => Some(key.clone()),
            _ => None,
        };
        let remembered = matches!(
            command,
            TabMenuCommand::TogglePin(_) | TabMenuCommand::ShowAgent(_)
        );
        self.shell.borrow_mut().run_tab_menu_command(id, command);
        if remembered {
            let open = self.shell.borrow().shows_side_panel(SidePanel::Agents);
            self.save_window_state(open);
        }
        self.close_quake_list();
        self.refresh();
        if let (Some(key), Chrome::Main(main)) = (revealed, &self.chrome) {
            main.agents.reveal(&key);
        }
    }
}

/// Returns whether the action applied; a tab action whose tab is gone does nothing.
fn apply_tab_action(shell: &mut WindowShell, action: TabAction, tab: Option<NativeTabId>) -> bool {
    match (action, tab) {
        (TabAction::New, _) => shell.request_new_tab_picker(),
        (TabAction::TogglePalette, _) => return shell.toggle_picker(),
        (TabAction::EditProjects, _) => match shell.status().profile_id {
            Some(profile_id) => shell.request_palette(PalettePage::Projects(profile_id)),
            None => return false,
        },
        (TabAction::Select, Some(id)) => shell.select(id),
        (TabAction::Close, Some(id)) => shell.close_by_user(id),
        (TabAction::Reopen, Some(id)) => shell.reopen(id),
        (TabAction::Retry, Some(id)) => shell.retry(id),
        (TabAction::Select | TabAction::Close | TabAction::Reopen | TabAction::Retry, None) => {
            return false;
        }
    }
    true
}

pub(super) fn tab_menu_hooks(session: &Weak<SessionWindow>) -> TabMenuHooks {
    let source = session.clone();
    let handler = session.clone();
    TabMenuHooks {
        source: Rc::new(move |id, kill| {
            source
                .upgrade()
                .and_then(|session| session.shell.borrow().tab_menu(id, kill))
        }),
        handler: Rc::new(move |id, command| {
            if let Some(session) = handler.upgrade() {
                session.tab_menu_command(id, command);
            }
        }),
    }
}
