//! What the palette's commands do to the selected row and page: running its Enter action,
//! killing a session after confirming, closing its tab, switching pages, and stepping back.

use super::{
    Notice, Page, Palette, PaletteContext, PaletteEffect, PalettePage, PaletteRequestKind,
    PaletteRow, RowAction, RowKey, profile_pages::ProjectsEditor, requests::PendingKind,
};

impl Palette {
    pub(super) fn activate(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            self.notice = Some(Notice::Hint(match self.page {
                Page::Sessions if self.query.trim().is_empty() => {
                    "No project sessions are available.".to_owned()
                }
                Page::Sessions => format!("No session matches “{}”.", self.query.trim()),
                Page::Profiles | Page::Hosts | Page::Projects(_) => {
                    "Nothing matches the filter.".to_owned()
                }
            }));
            return None;
        };
        let subject = row.title.text.clone();
        match row.action.clone() {
            RowAction::SwitchTab(tab) => Some(PaletteEffect::SelectTab(tab)),
            RowAction::Open(session) => self.request(
                PendingKind::Open,
                subject,
                PaletteRequestKind::Open(session),
            ),
            RowAction::OpenAvailable(session) => self.request(
                PendingKind::Open,
                subject,
                PaletteRequestKind::OpenAvailable(session),
            ),
            RowAction::Unreachable { host, reason } => {
                self.notice = Some(Notice::Failure(format!("{host} is unreachable: {reason}")));
                None
            }
            RowAction::UseProfile(profile_id) => {
                self.show_page(PalettePage::Sessions);
                self.query.clear();
                Some(PaletteEffect::SelectProfile(profile_id))
            }
            RowAction::CurrentProfile => {
                self.show_page(PalettePage::Sessions);
                None
            }
            RowAction::ToggleProject(project_id) => {
                self.toggle_project(&project_id);
                None
            }
            RowAction::OpenSettings => Some(PaletteEffect::OpenSettings),
            RowAction::ToggleAppearance => Some(PaletteEffect::ToggleAppearance),
            RowAction::PickUploads => Some(PaletteEffect::PickUploads),
            RowAction::ShowHosts => self.show_page(PalettePage::Hosts),
            RowAction::RetryHost => {
                self.notice = Some(Notice::Hint("Retrying host connections…".to_owned()));
                Some(PaletteEffect::Refresh)
            }
            RowAction::UploadRefused(reason) => {
                self.notice = Some(Notice::Failure(reason));
                None
            }
        }
    }

    pub(super) fn request_kill(&mut self, rows: &[PaletteRow]) {
        if self.pending.is_some() {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return;
        }
        let Some(row) = self.selected_index(rows).and_then(|index| rows.get(index)) else {
            return;
        };
        let RowKey::Session(session) = &row.key else {
            return;
        };
        if row.dimmed {
            self.notice = Some(Notice::Hint(
                "Add this project to the profile before managing its sessions.".to_owned(),
            ));
        } else if row.killable {
            self.kill_pending = Some(session.clone());
        } else {
            self.notice = Some(Notice::Hint(format!("{session} is not running.")));
        }
    }

    pub(super) fn confirm_kill(&mut self) -> Option<PaletteEffect> {
        let session = self.kill_pending.take()?;
        self.request(
            PendingKind::Kill,
            session.to_string(),
            PaletteRequestKind::Kill(session),
        )
    }

    pub(super) fn close_tab(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let row = self
            .selected_index(rows)
            .and_then(|index| rows.get(index))?;
        let RowKey::Session(session) = &row.key else {
            return None;
        };
        let Some(tab) = row.tab else {
            self.notice = Some(Notice::Hint(format!("{session} has no open tab.")));
            return None;
        };
        self.notice = Some(Notice::Success(format!(
            "Closed {session}'s tab; the session keeps running."
        )));
        Some(PaletteEffect::CloseTab(tab))
    }

    pub(super) fn next_page(&mut self) {
        let next = match self.page {
            Page::Sessions => PalettePage::Profiles,
            Page::Profiles | Page::Hosts | Page::Projects(_) => PalettePage::Sessions,
        };
        if matches!(&self.page, Page::Projects(page) if page.editor.as_ref().is_some_and(ProjectsEditor::dirty))
        {
            self.notice = Some(Notice::Hint(
                "Save the project changes with Ctrl+S, or press Esc to discard them.".to_owned(),
            ));
            return;
        }
        self.show_page(next);
    }

    pub(super) fn dismiss(&mut self, context: &PaletteContext<'_>) -> Option<PaletteEffect> {
        if self.kill_pending.take().is_some() {
            return None;
        }
        if !self.text().is_empty() {
            self.set_text(String::new(), context);
            return None;
        }
        match &self.page {
            Page::Projects(page) => {
                if let Some(editor) = page.editor.as_ref().filter(|editor| editor.dirty()) {
                    self.notice = Some(Notice::Hint(format!(
                        "Discarded {}'s project changes.",
                        editor.profile().name()
                    )));
                }
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|pending| pending.kind == PendingKind::LoadProjects)
                {
                    self.pending = None;
                }
                let profile = RowKey::Profile(page.profile_id);
                self.show_page(PalettePage::Profiles);
                self.selected = Some(profile);
                None
            }
            Page::Profiles | Page::Hosts => {
                self.show_page(PalettePage::Sessions);
                None
            }
            Page::Sessions if context.hideable => Some(PaletteEffect::Hide),
            Page::Sessions => None,
        }
    }
}
