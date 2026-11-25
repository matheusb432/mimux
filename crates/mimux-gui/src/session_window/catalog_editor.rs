//! The card that edits profiles and projects: its commands, its keys, and the dialog that chooses a
//! project's folder.

use std::{
    path::Path,
    rc::{Rc, Weak},
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::{
    catalog_editor_keys::{CatalogEditorKey, catalog_editor_key},
    window_shell::catalog_editor::{CatalogEditorCommand, ProjectEdit},
};

use super::{SessionWindow, weak_handler};
use crate::catalog_editor_view::CatalogEditorHandlers;

impl SessionWindow {
    pub(super) fn catalog_editor_command(&self, command: CatalogEditorCommand) {
        self.shell.borrow_mut().catalog_editor_command(command);
        self.refresh();
    }

    /// Where a key goes while the card shows, which then takes every key: its own keys act before
    /// window keybindings, and no key reaches the terminal beneath it. `None` while the card is
    /// closed.
    pub(super) fn catalog_editor_key(
        &self,
        controller: &gtk4::EventControllerKey,
        key: gdk::Key,
        keycode: u32,
        modifiers: gdk::ModifierType,
    ) -> Option<glib::Propagation> {
        let context = self.catalog_editor.key_context()?;
        let routed = catalog_editor_key(key, modifiers, context, || {
            self.content.window_key(controller, key, keycode, modifiers)
        });
        match routed {
            CatalogEditorKey::Command(command) => self.catalog_editor_command(command),
            CatalogEditorKey::ClearSearch => self.catalog_editor.clear_search(),
            CatalogEditorKey::MoveFocus { forward } => self.catalog_editor.move_focus(forward),
            CatalogEditorKey::Control if self.catalog_editor.holds_keyboard() => {
                return Some(glib::Propagation::Proceed);
            }
            CatalogEditorKey::Bound | CatalogEditorKey::Control => {}
        }
        Some(glib::Propagation::Stop)
    }

    /// Asks which folder the edited project is in, starting from the one its field names.
    fn choose_project_folder(self: &Rc<Self>) {
        let directory = self
            .shell
            .borrow()
            .catalog_editor_view()
            .and_then(|view| view.project)
            .map(|project| project.directory.text);
        let Some(directory) = directory else {
            return;
        };
        let mut dialog = gtk4::FileDialog::builder()
            .title("Choose the project's folder")
            .accept_label("Choose")
            .modal(true);
        let directory = Path::new(directory.trim());
        if directory.is_absolute() && directory.is_dir() {
            dialog = dialog.initial_folder(&gio::File::for_path(directory));
        }
        let session = Rc::downgrade(self);
        dialog
            .build()
            .select_folder(Some(&self.window), gio::Cancellable::NONE, move |chosen| {
                let Some(session) = session.upgrade() else {
                    return;
                };
                match chosen {
                    Ok(folder) => session.project_folder_chosen(&folder),
                    Err(error) if error.matches(gtk4::DialogError::Dismissed) => {}
                    Err(error) => eprintln!("choosing a project's folder: {error}"),
                }
                session.catalog_editor.focus_directory();
            });
    }

    fn project_folder_chosen(&self, folder: &gio::File) {
        if let Some(path) = folder
            .path()
            .and_then(|path| path.to_str().map(str::to_owned))
        {
            self.catalog_editor_command(CatalogEditorCommand::EditProject(ProjectEdit::Directory(
                path,
            )));
        }
    }
}

pub(super) fn catalog_editor_handlers(session: &Weak<SessionWindow>) -> CatalogEditorHandlers {
    let choosing = session.clone();
    CatalogEditorHandlers {
        command: Rc::new(weak_handler(session, SessionWindow::catalog_editor_command)),
        choose_folder: Rc::new(move || {
            if let Some(session) = choosing.upgrade() {
                session.choose_project_folder();
            }
        }),
    }
}
