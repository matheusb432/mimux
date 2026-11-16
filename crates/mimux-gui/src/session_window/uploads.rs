//! Files dragged over the terminal or chosen in the file dialog the palette opens, which the shell
//! uploads, and the upload status until it fades.

use std::{
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::window_shell::{
    tabs::NativeTabId,
    uploads::{DROPPED_FILES_MAX, UploadBatchId, UploadStatusState, UploadStatusView},
};

use super::SessionWindow;
use crate::upload_feedback::DragEvent;

/// How long a finished upload's status stays before it fades; failures stay longer, so their
/// tooltip can be read.
const UPLOAD_SUCCEEDED_DURATION: Duration = Duration::from_secs(5);
const UPLOAD_FAILED_DURATION: Duration = Duration::from_secs(10);

/// Receives the files chosen for a tab in the file dialog; none when the dialog was dismissed.
pub(super) type FilesPicked = Rc<dyn Fn(NativeTabId, Vec<PathBuf>)>;

impl SessionWindow {
    /// Follows files dragged over the terminal; returns whether the shown terminal takes them.
    pub(super) fn drag(&self, event: DragEvent) -> bool {
        let accepted = {
            let mut shell = self.shell.borrow_mut();
            match event {
                DragEvent::Enter => shell.begin_drag(),
                // Hovering changes nothing the window draws.
                DragEvent::Motion => return shell.drag_accepted(),
                DragEvent::Counted(files) => shell.count_dragged_files(files),
                DragEvent::Leave => {
                    shell.end_drag();
                    false
                }
                DragEvent::Drop(files) => shell.drop_files(files),
            }
        };
        self.refresh();
        accepted
    }

    /// Asks which files to upload for `tab`, the tab the palette showed when the user asked.
    pub(super) fn pick_files(&self, tab: NativeTabId) {
        let session = self
            .shell
            .borrow()
            .tabs()
            .session(tab)
            .map(|tab| tab.session().name().to_string());
        let dialog = gtk4::FileDialog::builder()
            .title(session.map_or_else(
                || "Choose files".to_owned(),
                |session| format!("Choose files for {session}"),
            ))
            .accept_label("Choose")
            .modal(true)
            .build();
        let picked = Rc::clone(&self.files_picked);
        dialog.open_multiple(Some(&self.window), gio::Cancellable::NONE, move |chosen| {
            picked(tab, chosen_paths(chosen));
        });
    }

    fn files_picked(&self, tab: NativeTabId, files: Vec<PathBuf>) {
        self.shell.borrow_mut().upload_picked(tab, files);
        self.refresh();
        self.return_keyboard();
    }

    /// Lets a finished upload's status fade after it showed for a while.
    pub(super) fn expire_upload_status(&self, status: Option<&UploadStatusView>) {
        let Some(status) = status.filter(|status| status.finished()) else {
            return;
        };
        let duration = if status.state == UploadStatusState::Succeeded {
            UPLOAD_SUCCEEDED_DURATION
        } else {
            UPLOAD_FAILED_DURATION
        };
        self.upload_status_expiry.expire_after(status.id, duration);
    }

    pub(super) fn clear_upload_status(&self, id: UploadBatchId) {
        self.shell.borrow_mut().clear_upload_status(id);
        self.refresh();
    }
}

pub(super) fn files_picked_handler(session: Weak<SessionWindow>) -> FilesPicked {
    Rc::new(move |tab, files| {
        if let Some(session) = session.upgrade() {
            session.files_picked(tab, files);
        }
    })
}

/// The chosen files' paths on this machine, reading one more than a pick takes, so the shell can
/// refuse too many; none when the dialog was dismissed or failed.
fn chosen_paths(chosen: Result<gio::ListModel, glib::Error>) -> Vec<PathBuf> {
    let files = match chosen {
        Ok(files) => files,
        Err(error) => {
            if !error.matches(gtk4::DialogError::Dismissed) {
                eprintln!("choosing files to upload: {error}");
            }
            return Vec::new();
        }
    };
    (0..files.n_items())
        .take(DROPPED_FILES_MAX + 1)
        .filter_map(|index| files.item(index).and_downcast::<gio::File>()?.path())
        .collect()
}
