//! The window's tab actions, and the commands its palette, task picker, quake session list, tab
//! row, and tab menus send to the shell.

use std::rc::{Rc, Weak};

use gtk4::{gio, glib, prelude::*};
use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_gui::{
    quake::list::QuakeListCommand,
    window_shell::{
        RequestedProfile, WindowShell,
        catalog_editor::CatalogEditorTarget,
        palette::{PaletteCommand, PalettePage},
        tab_menu::TabMenuCommand,
        tabs::NativeTabId,
        task_picker::TaskPickerCommand,
    },
};
use mimux_models::RemoteHost;

use super::SessionWindow;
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

    /// The quake's new-tab button opens a local shell while the quake cannot use its server, and
    /// otherwise toggles its session list, which steps aside for the other actions.
    fn activate(&self, action: TabAction, parameter: Option<&glib::Variant>) {
        if action == TabAction::New && self.shell.borrow().new_tab_opens_local_shell() {
            self.open_local_shell();
            return;
        }
        if action == TabAction::New && self.session_list.is_some() {
            if !self.shell.borrow().palette_shown() {
                self.quake_command(QuakeListCommand::Toggle);
            }
            return;
        }
        if action == TabAction::ShowHostTabs {
            let host = parameter
                .and_then(glib::Variant::get::<String>)
                .and_then(|host| RemoteHost::try_new(host).ok());
            if let Some(host) = host {
                self.shell.borrow_mut().show_host_tabs(host);
                self.close_quake_list();
                self.refresh();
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

    pub(super) fn palette_command(&self, command: PaletteCommand) {
        self.shell.borrow_mut().palette_command(command);
        if self.shell.borrow().catalog_editor_shown() {
            self.close_quake_list();
        }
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
            self.save_window_state();
        }
        self.close_quake_list();
        self.refresh();
        if let (Some(key), Some(agents)) = (revealed, &self.agents) {
            agents.sidebar.reveal(&key);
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
        (TabAction::EditProfile, _) => match shell.status().profile_id {
            Some(profile_id) => {
                return shell.open_catalog_editor(CatalogEditorTarget::Profile(profile_id));
            }
            None => return false,
        },
        (TabAction::NewProfile, _) => {
            return shell.open_catalog_editor(CatalogEditorTarget::NewProfile);
        }
        (TabAction::Select, Some(id)) => shell.select(id),
        (TabAction::Close, Some(id)) => shell.close_by_user(id),
        (TabAction::Reopen, Some(id)) => shell.reopen(id),
        (TabAction::Retry, Some(id)) => shell.retry(id),
        (TabAction::OpenProjectHere, Some(id)) => shell.open_project_here(id),
        (TabAction::WakeHost, Some(id)) => shell.wake_tab_host(id),
        (
            TabAction::Select
            | TabAction::Close
            | TabAction::Reopen
            | TabAction::Retry
            | TabAction::OpenProjectHere
            | TabAction::WakeHost,
            None,
        )
        | (TabAction::ShowHostTabs, _) => return false,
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
