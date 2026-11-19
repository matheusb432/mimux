//! Renames a diff tab: the module keeps the name with the tab's saved snapshot, so the tab, the
//! diff's title, and the snapshot's history entry show it.

use std::rc::Rc;

use gtl_wire::viewer::{RenameViewerSnapshot, ViewerTab};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::labels::tab_label;

use super::controller::Controller;

/// Asks for a new name for `tab`, starting from its current label.
pub(super) fn open(controller: &Rc<Controller>, tab: &ViewerTab) {
    let current = tab_label(tab);
    let dialog = libadwaita::AlertDialog::new(Some("Rename tab"), None);
    let name = gtk4::Entry::new();
    name.set_text(&current);
    name.set_activates_default(true);
    dialog.set_extra_child(Some(&name));
    dialog.add_responses(&[("cancel", "Cancel"), ("rename", "Rename")]);
    dialog.set_response_appearance("rename", libadwaita::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("rename"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("rename", false);
    {
        let dialog = dialog.clone();
        name.connect_changed(move |name| {
            let text = name.text();
            let text = text.trim();
            dialog.set_response_enabled("rename", !text.is_empty() && text != current);
        });
    }
    let weak = Rc::downgrade(controller);
    let tab_id = tab.id;
    let entry = name.clone();
    dialog.connect_response(None, move |_, response| {
        if response == "rename"
            && let Some(controller) = weak.upgrade()
        {
            rename(
                &controller,
                RenameViewerSnapshot {
                    tab_id,
                    name: entry.text().trim().to_owned(),
                },
            );
        }
    });
    dialog.present(Some(controller.window_widget()));
    name.grab_focus();
    name.select_region(0, -1);
}

/// Sends the rename; the module refuses a tab whose snapshot is not saved yet and a name it
/// cannot keep, which the window shows as a toast.
pub(super) fn rename(controller: &Rc<Controller>, request: RenameViewerSnapshot) {
    controller.request_then_reload(move |mut client| async move {
        client.rename_snapshot(request).await
    });
}
