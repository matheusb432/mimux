//! What the palette asks of the desktop, the replies that answer it, and the one request it
//! awaits at a time.

use mimux_models::{HostSession, Profile, ProfileId, Project, ProjectId};

use super::{Notice, Page, Palette, PaletteEffect, profile_pages::ProjectsEditor};

/// Identifies one palette request, so a late reply cannot finish a newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PaletteRequestId(pub(super) u64);

/// What the palette asks of the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaletteRequest {
    pub id: PaletteRequestId,
    pub kind: PaletteRequestKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PaletteRequestKind {
    /// Opens a profile session's tab, attaching or starting the session.
    Open(HostSession),
    /// Adds the session's project to the profile, then opens it.
    OpenAvailable(HostSession),
    /// Ends the session; the server closes its saved tabs everywhere.
    Kill(HostSession),
    LoadProfileProjects(ProfileId),
    SaveProfileProjects(ProfileProjectsUpdate),
}

/// A profile's new members, and the members the editor read, which the server requires to be
/// current.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjectsUpdate {
    pub profile_id: ProfileId,
    pub project_ids: Vec<ProjectId>,
    pub observed: Vec<ProjectId>,
}

/// A profile and every project, for the membership editor.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjects {
    pub profile: Profile,
    pub projects: Vec<Project>,
}

#[derive(Debug)]
pub struct PaletteReply {
    pub id: PaletteRequestId,
    pub outcome: PaletteOutcome,
}

#[derive(Debug)]
pub enum PaletteOutcome {
    Done,
    /// The request failed; the message explains how.
    Failed(String),
    ProfileProjects(ProfileProjects),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PendingKind {
    Open,
    Kill,
    LoadProjects,
    SaveProjects,
}

pub(super) struct Pending {
    id: PaletteRequestId,
    pub(super) kind: PendingKind,
    /// Names the request's subject in its notice.
    subject: String,
}

impl Palette {
    /// Finishes the pending request the reply answers; a reply to an abandoned request does
    /// nothing.
    pub(in crate::window_shell) fn reply(&mut self, reply: PaletteReply) -> Option<PaletteEffect> {
        if self
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != reply.id)
        {
            return None;
        }
        let pending = self.pending.take()?;
        match (pending.kind, reply.outcome) {
            (PendingKind::Kill, PaletteOutcome::Done) => {
                self.notice = Some(Notice::Success(format!("Killed {}.", pending.subject)));
            }
            (PendingKind::Open, PaletteOutcome::Done) => {}
            (PendingKind::SaveProjects, PaletteOutcome::Done) => {
                self.notice = Some(Notice::Success(format!(
                    "Saved {}'s projects.",
                    pending.subject
                )));
                self.page = Page::Profiles;
                self.filter.clear();
            }
            (PendingKind::SaveProjects, PaletteOutcome::Failed(error)) => {
                self.notice = Some(Notice::Failure(format!(
                    "Saving {}'s projects failed: {error}",
                    pending.subject
                )));
                // The editor keeps its draft and saves it over the server's current members.
                if let Page::Projects(page) = &self.page {
                    let profile_id = page.profile_id;
                    return self.request(
                        PendingKind::LoadProjects,
                        pending.subject,
                        PaletteRequestKind::LoadProfileProjects(profile_id),
                    );
                }
            }
            (PendingKind::LoadProjects, PaletteOutcome::ProfileProjects(loaded)) => {
                if let Page::Projects(page) = &mut self.page
                    && page.profile_id == loaded.profile.id()
                {
                    match &mut page.editor {
                        Some(editor) => editor.reload(loaded),
                        None => page.editor = Some(ProjectsEditor::new(loaded)),
                    }
                }
            }
            (_, PaletteOutcome::Failed(error)) => self.notice = Some(Notice::Failure(error)),
            (_, outcome) => {
                tracing::warn!(?outcome, "the palette ignored an unexpected reply");
            }
        }
        None
    }

    pub(super) fn request(
        &mut self,
        kind: PendingKind,
        subject: String,
        request: PaletteRequestKind,
    ) -> Option<PaletteEffect> {
        if self.pending.is_some() {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return None;
        }
        let id = PaletteRequestId(self.request_next);
        self.request_next = self.request_next.wrapping_add(1);
        self.pending = Some(Pending { id, kind, subject });
        Some(PaletteEffect::Request(PaletteRequest { id, kind: request }))
    }
}
