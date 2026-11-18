//! The window shell's side of uploads: it gathers the tab files land on, applies what
//! [`Uploads`](super::Uploads) decides, and pastes paths into the tab's terminal.

use std::path::PathBuf;

use super::{
    DropCardView, DropPlan, DropRefusal, DropTab, TerminalReadiness, UnpastedTab, UploadBatchId,
    UploadReply, UploadStatusView, drop_plan, paste_blocker, pasted_paths,
};
use crate::{
    tab_terminal::{AttachmentState, UserInput},
    window_shell::{ShellEvent, WindowEffect, WindowShell, tabs::NativeTabId},
};

impl WindowShell {
    /// The session tab `id` names as files land on it, when the window shows one there.
    pub(in crate::window_shell) fn drop_tab(&self, id: Option<NativeTabId>) -> Option<DropTab<'_>> {
        let tab = self.tabs.session(id?)?;
        Some(DropTab {
            id: tab.id(),
            session: tab.session(),
            project: tab.project(),
            terminal: self.terminal_readiness(tab.id())?,
        })
    }

    /// Whether session tab `id`'s terminal can take a paste now; `None` once the tab closed.
    pub(in crate::window_shell) fn terminal_readiness(
        &self,
        id: NativeTabId,
    ) -> Option<TerminalReadiness> {
        self.tabs.session(id)?;
        let terminal = self.terminal(id).filter(|_| self.stop(id).is_none());
        Some(
            match terminal.map(|terminal| terminal.attachment().borrow().clone()) {
                Some(AttachmentState::Attached) => TerminalReadiness::Attached,
                Some(
                    AttachmentState::Connecting
                    | AttachmentState::Disconnected { .. }
                    | AttachmentState::Paused,
                ) => TerminalReadiness::Reconnecting,
                Some(AttachmentState::Ended(_)) | None => TerminalReadiness::Stopped,
            },
        )
    }

    pub(in crate::window_shell) fn drop_plan(
        &self,
        tab: Option<NativeTabId>,
        files: Option<usize>,
    ) -> DropPlan {
        if tab.is_some_and(|id| self.tabs.is_local_shell(id)) {
            return DropPlan::Refuse(DropRefusal::LocalShell);
        }
        drop_plan(self.drop_tab(tab), files, self.uploads.running())
    }

    /// The plan for files hovering over, or dropped on, the shown terminal.
    pub(in crate::window_shell) fn shown_drop_plan(&self, files: Option<usize>) -> DropPlan {
        self.drop_plan(self.tabs.shown_in_row(), files)
    }

    /// Files started hovering over the shown terminal; asks the desktop where its project's
    /// uploads land, for the drop card. Returns whether the terminal takes them.
    pub fn begin_drag(&mut self) -> bool {
        if self.closing {
            return false;
        }
        let plan = self.shown_drop_plan(None);
        if let Some(request) = self.uploads.begin_drag(&plan) {
            self.send(ShellEvent::Upload(request));
        }
        !matches!(plan, DropPlan::Refuse(_))
    }

    /// The toolkit read how many files hover; returns whether the shown terminal takes them.
    pub fn count_dragged_files(&mut self, files: usize) -> bool {
        self.uploads.count_dragged(files);
        self.drag_accepted()
    }

    /// Whether the shown terminal takes the files hovering over it.
    #[must_use]
    pub fn drag_accepted(&self) -> bool {
        !self.closing
            && self.uploads.dragging()
            && !matches!(
                self.shown_drop_plan(self.uploads.dragged_files()),
                DropPlan::Refuse(_)
            )
    }

    /// The files left the terminal without dropping.
    pub fn end_drag(&mut self) {
        self.uploads.end_drag();
    }

    /// What the card over the terminal says while files hover over it; `None` otherwise.
    #[must_use]
    pub fn drop_card(&self) -> Option<DropCardView> {
        if self.closing {
            return None;
        }
        let plan = self.shown_drop_plan(self.uploads.dragged_files());
        self.uploads.card(&plan, self.catalog.as_ref())
    }

    /// Files dropped on the shown terminal: they upload into its project, or their own paths are
    /// pasted into it. Returns whether the terminal took them.
    pub fn drop_files(&mut self, files: Vec<PathBuf>) -> bool {
        self.uploads.end_drag();
        let plan = self.shown_drop_plan(Some(files.len()));
        self.take_files(plan, files)
    }

    /// Files the user picked for `tab`, the tab shown when they asked; the status says why the
    /// tab no longer takes them. Picking nothing does nothing.
    pub fn upload_picked(&mut self, tab: NativeTabId, files: Vec<PathBuf>) {
        if self.closing || files.is_empty() {
            return;
        }
        match self.drop_plan(Some(tab), Some(files.len())) {
            DropPlan::Refuse(refusal) => self.uploads.refuse(&refusal),
            plan => {
                self.take_files(plan, files);
            }
        }
    }

    pub(in crate::window_shell) fn take_files(
        &mut self,
        plan: DropPlan,
        files: Vec<PathBuf>,
    ) -> bool {
        if self.closing || files.is_empty() {
            return false;
        }
        match plan {
            DropPlan::Upload(target) => {
                let request = self.uploads.start(target, files, self.catalog.as_ref());
                self.send(ShellEvent::Upload(request));
                true
            }
            DropPlan::PasteOriginal { tab, .. } => {
                let paths: Vec<String> = files
                    .iter()
                    .map(|file| file.to_string_lossy().into_owned())
                    .collect();
                self.paste(tab, pasted_paths(paths.iter().map(String::as_str)))
                    .is_ok()
            }
            DropPlan::Refuse(_) => false,
        }
    }

    /// Hides the palette and asks the toolkit which files to upload for the tab behind it.
    pub(in crate::window_shell) fn pick_uploads(&mut self) {
        let Some(tab) = self.tabs.shown_in_row() else {
            return;
        };
        self.dismiss_picker();
        self.effects.push(WindowEffect::PickFiles(tab));
    }

    /// Pastes `text` into `tab`'s terminal, as any paste, and gives the keyboard back to it
    /// when it shows; only an attached terminal takes it, since a reconnecting one drops input.
    pub(in crate::window_shell) fn paste(
        &mut self,
        tab: NativeTabId,
        text: String,
    ) -> Result<(), UnpastedTab> {
        if let Some(unpasted) = paste_blocker(self.terminal_readiness(tab)) {
            return Err(unpasted);
        }
        let paste = UserInput::Paste {
            text,
            confirmed: false,
        };
        self.terminal(tab)
            .ok_or(UnpastedTab::Stopped)?
            .input()
            .send(paste)
            .map_err(|_| UnpastedTab::Stopped)?;
        if self.tabs.shown_in_row() == Some(tab) {
            self.effects.push(WindowEffect::FocusTerminal);
        }
        Ok(())
    }

    /// Follows the desktop's upload reports, pasting a finished batch's stored paths into the tab
    /// its files landed on.
    pub(in crate::window_shell) fn upload_reply(&mut self, reply: UploadReply) {
        let Some(batch) = self.uploads.reply(reply) else {
            return;
        };
        let stored: Vec<&str> = batch.stored().collect();
        let pasted = if stored.is_empty() {
            Ok(())
        } else {
            self.paste(batch.target.tab, pasted_paths(stored))
        };
        self.uploads.report(&batch, pasted);
    }

    /// The running batch's progress, or the last batch's result, for the tab row's end.
    #[must_use]
    pub const fn upload_status(&self) -> Option<&UploadStatusView> {
        self.uploads.status()
    }

    /// Lets a finished batch's status go once it faded.
    pub fn clear_upload_status(&mut self, id: UploadBatchId) {
        self.uploads.clear_status(id);
    }
}
