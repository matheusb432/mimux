//! One shown card: what it edits, the requests it awaits, and what it asks before losing
//! anything.

use mimux_models::{
    HostSession, Profile, Project, ProjectAppearance, ProjectChanges, ProjectColor, ProjectIcon,
    ProjectStatus, ProjectUpdateWarnings,
    profiles::{
        appearance::{ProfileAppearance, ProfileIcon},
        update::ObservedChange,
    },
    project::metadata::ProjectMetadata,
    rgb_color::{RgbColor, preset_color::PresetColor},
    terminal_catalog::TerminalCatalog,
};

use super::{
    CardStep, CatalogEditorCommand, CatalogEditorContext, CatalogEditorOutcome, CatalogEditorPage,
    CatalogEditorReply, CatalogEditorRequest, CatalogEditorRequestId, CatalogEditorRequestKind,
    CatalogEditorTarget, ProfileEdit, ProjectEdit, ProjectLook, RequestIds, TakenLook,
    TerminalLayoutChoice,
    look::LookSaves,
    profile_draft::{ProfileDraft, validated_name},
    project_draft::ProjectDraft,
};
use crate::window_shell::palette::{Notice, PaletteOpening, PalettePage};

const PROJECT_GONE: &str = "This project no longer exists.";

pub(super) struct Card {
    target: CatalogEditorTarget,
    pub(super) page: CatalogEditorPage,
    pub(super) notice: Option<Notice>,
    pub(super) confirmation: Option<Confirmation>,
    pending: Option<Pending>,
    refresh: ProjectRefresh,
    pub(super) body: CardBody,
}

/// Reading a project again while its card shows, one reading at a time.
#[derive(Default)]
struct ProjectRefresh {
    running: Option<CatalogEditorRequestId>,
    /// The catalog was read again meanwhile.
    outdated: bool,
}

pub(super) enum CardBody {
    Unloaded { failure: Option<String> },
    Project(Box<ProjectCard>),
    Profile(Box<ProfileCard>),
    NewProject(Box<NewProjectCard>),
    NewProfile(NewProfileCard),
}

pub(super) struct ProjectCard {
    pub(super) project: Project,
    pub(super) inherited_color: ProjectColor,
    pub(super) look: LookSaves<ProjectLook>,
    pub(super) draft: ProjectDraft,
    pub(super) layouts: Vec<TerminalLayoutChoice>,
}

pub(super) struct ProfileCard {
    pub(super) profile: Profile,
    pub(super) look: LookSaves<ProfileAppearance>,
    pub(super) draft: ProfileDraft,
    pub(super) layouts: Vec<TerminalLayoutChoice>,
}

pub(super) struct NewProjectCard {
    pub(super) draft: ProjectDraft,
    pub(super) layouts: Vec<TerminalLayoutChoice>,
    /// The user asked to create it, so its empty fields show what they need.
    pub(super) attempted: bool,
}

#[derive(Default)]
pub(super) struct NewProfileCard {
    pub(super) name: String,
    pub(super) attempted: bool,
}

/// What the card asks before doing it.
pub(super) enum Confirmation {
    Discard(Leave),
    Delete,
    UpdateWarnings {
        changes: Box<ProjectChanges>,
        warnings: ProjectUpdateWarnings,
    },
}

/// Where the card gives way to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window_shell) enum Leave {
    Close,
    Palette(PaletteOpening),
    TaskPicker,
    WaitingAgent,
    Open(CatalogEditorTarget),
}

struct Pending {
    id: CatalogEditorRequestId,
    /// The notice a success shows.
    success: String,
    /// What the request changes, for the one the server may refuse until its warnings are
    /// accepted.
    changes: Option<Box<ProjectChanges>>,
}

impl Card {
    pub(super) fn open(
        target: CatalogEditorTarget,
        ids: &mut RequestIds,
    ) -> (Self, Option<CatalogEditorRequest>) {
        let page = match target {
            CatalogEditorTarget::Project(_) | CatalogEditorTarget::Profile(_) => {
                CatalogEditorPage::Look
            }
            CatalogEditorTarget::NewProject | CatalogEditorTarget::NewProfile => {
                CatalogEditorPage::Details
            }
        };
        let mut card = Self {
            page,
            notice: None,
            confirmation: None,
            pending: None,
            refresh: ProjectRefresh::default(),
            body: CardBody::Unloaded { failure: None },
            target,
        };
        let request = card.load(ids);
        (card, request)
    }

    pub(super) fn with_notice(mut self, notice: String) -> Self {
        self.notice = Some(Notice::Success(notice));
        self
    }

    pub(super) const fn target(&self) -> &CatalogEditorTarget {
        &self.target
    }

    pub(super) const fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn dirty(&self) -> bool {
        !self.unsaved().is_empty()
    }

    /// The names of the details that hold unsaved changes.
    pub(super) fn unsaved(&self) -> Vec<&'static str> {
        match &self.body {
            CardBody::Unloaded { .. } => Vec::new(),
            CardBody::Project(card) => card.draft.unsaved(),
            CardBody::Profile(card) => card.draft.unsaved(&card.profile),
            CardBody::NewProject(card) => card.draft.unsaved(),
            CardBody::NewProfile(card) if card.name.is_empty() => Vec::new(),
            CardBody::NewProfile(_) => vec!["name"],
        }
    }

    pub(super) fn ask_to_discard(&mut self, leave: Leave) {
        self.confirmation = Some(Confirmation::Discard(leave));
    }

    pub(super) fn saving_look(&self) -> bool {
        match &self.body {
            CardBody::Project(card) => card.look.saving(),
            CardBody::Profile(card) => card.look.saving(),
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => false,
        }
    }

    /// The save of the look chosen while another save runs, for a card that closes.
    pub(super) fn waiting_look(&self, ids: &mut RequestIds) -> Option<CatalogEditorRequest> {
        let kind = match &self.body {
            CardBody::Project(card) => card.save_look(card.look.waiting()?),
            CardBody::Profile(card) => {
                card.save_look(card.look.waiting()?, Some(*card.look.saved()))
            }
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {
                return None;
            }
        };
        Some(CatalogEditorRequest {
            id: ids.next(),
            kind,
        })
    }

    pub(super) fn command(
        &mut self,
        command: CatalogEditorCommand,
        context: &CatalogEditorContext<'_>,
        ids: &mut RequestIds,
    ) -> CardStep {
        if !matches!(command, CatalogEditorCommand::ShowPage(_)) {
            self.notice = None;
        }
        let confirmation = self.confirmation.take();
        match command {
            CatalogEditorCommand::ShowPage(page) => {
                self.confirmation = confirmation;
                self.show_page(page);
            }
            CatalogEditorCommand::Icon(icon) => return self.choose_icon(&icon, context, ids),
            CatalogEditorCommand::Color(color) => return self.choose_color(color, context, ids),
            CatalogEditorCommand::InheritColor => {
                return self.change_project_look(ids, |look| look.color_override = None);
            }
            CatalogEditorCommand::TabTitle(title) => {
                return self.change_project_look(ids, |look| look.tab_title = title);
            }
            CatalogEditorCommand::UndoLook => return self.undo_look(context, ids),
            CatalogEditorCommand::EditProject(edit) => self.edit_project(edit),
            CatalogEditorCommand::EditProfile(edit) => self.edit_profile(edit),
            CatalogEditorCommand::Save => return self.save(context, ids).into(),
            CatalogEditorCommand::PauseProject => return self.pause(true, ids).into(),
            CatalogEditorCommand::ResumeProject => return self.pause(false, ids).into(),
            CatalogEditorCommand::UseProfile => {
                if let CardBody::Profile(card) = &self.body {
                    return CardStep::SelectProfile(card.profile.id());
                }
            }
            CatalogEditorCommand::EditMembers => {
                if let CardBody::Profile(card) = &self.body {
                    let page = PalettePage::Projects(card.profile.id());
                    return self.leave(Leave::Palette(PaletteOpening {
                        page,
                        ..PaletteOpening::default()
                    }));
                }
            }
            CatalogEditorCommand::Delete => {
                if matches!(self.body, CardBody::Project(_) | CardBody::Profile(_)) {
                    self.confirmation = Some(Confirmation::Delete);
                }
            }
            CatalogEditorCommand::Confirm => return self.confirm(confirmation, ids),
            CatalogEditorCommand::CancelConfirmation => {}
            CatalogEditorCommand::Reload => {
                if matches!(self.body, CardBody::Unloaded { failure: Some(_) }) {
                    return self.load(ids).into();
                }
            }
            CatalogEditorCommand::Dismiss => {
                if confirmation.is_none() {
                    return self.leave(Leave::Close);
                }
            }
        }
        CardStep::Stay
    }

    pub(super) fn reply(&mut self, reply: CatalogEditorReply, ids: &mut RequestIds) -> CardStep {
        if self.awaits_look(reply.id) {
            self.finish_look(reply.outcome);
            return self.save_look(ids).into();
        }
        if self.refresh.running.take_if(|id| *id == reply.id).is_some() {
            self.finish_refresh(reply.outcome);
            return if std::mem::take(&mut self.refresh.outdated) {
                self.refresh_project(ids).into()
            } else {
                CardStep::Stay
            };
        }
        match self.pending.take_if(|pending| pending.id == reply.id) {
            Some(pending) => self.finish(pending, reply.outcome),
            None => CardStep::Stay,
        }
    }

    pub(super) fn observe(&mut self, catalog: &TerminalCatalog) {
        match &mut self.body {
            CardBody::Project(card) => {
                let listed = catalog
                    .sessions
                    .iter()
                    .find(|session| session.project == *card.project.id());
                if let Some(session) = listed {
                    card.follow_appearance(&session.appearance);
                }
            }
            CardBody::Profile(card) => {
                let listed = catalog
                    .profiles
                    .iter()
                    .find(|profile| profile.id() == card.profile.id());
                match listed {
                    Some(profile) => {
                        card.look.observe(profile.appearance());
                        card.follow(profile.clone());
                    }
                    None if self.pending.is_none() => {
                        self.notice =
                            Some(Notice::Failure("This profile no longer exists.".to_owned()));
                    }
                    None => {}
                }
            }
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {}
        }
    }

    /// Reads the edited project again, since the server's projects may have changed.
    pub(super) fn refresh_project(&mut self, ids: &mut RequestIds) -> Option<CatalogEditorRequest> {
        let CardBody::Project(card) = &self.body else {
            return None;
        };
        if self.refresh.running.is_some() {
            self.refresh.outdated = true;
            return None;
        }
        let id = ids.next();
        self.refresh.running = Some(id);
        Some(CatalogEditorRequest {
            id,
            kind: CatalogEditorRequestKind::RefreshProject(card.project.id().clone()),
        })
    }

    fn finish_refresh(&mut self, outcome: CatalogEditorOutcome) {
        match (&mut self.body, outcome) {
            (CardBody::Project(card), CatalogEditorOutcome::ProjectRefreshed(project)) => {
                card.follow(*project);
            }
            (_, CatalogEditorOutcome::ProjectGone) => {
                if self.pending.is_none() {
                    self.notice = Some(Notice::Failure(PROJECT_GONE.to_owned()));
                }
            }
            (_, outcome) => {
                tracing::debug!(?outcome, "the edited project was not read again");
            }
        }
    }

    const fn show_page(&mut self, page: CatalogEditorPage) {
        if matches!(self.body, CardBody::Project(_) | CardBody::Profile(_)) {
            self.page = page;
        }
    }

    fn leave(&mut self, leave: Leave) -> CardStep {
        if self.dirty() {
            self.ask_to_discard(leave);
            return CardStep::Stay;
        }
        CardStep::Leave(leave)
    }

    fn load(&mut self, ids: &mut RequestIds) -> Option<CatalogEditorRequest> {
        let kind = match &self.target {
            CatalogEditorTarget::Project(id) => CatalogEditorRequestKind::LoadProject(id.clone()),
            CatalogEditorTarget::Profile(id) => CatalogEditorRequestKind::LoadProfile(*id),
            CatalogEditorTarget::NewProject => CatalogEditorRequestKind::LoadNewProject,
            CatalogEditorTarget::NewProfile => {
                self.body = CardBody::NewProfile(NewProfileCard::default());
                return None;
            }
        };
        self.body = CardBody::Unloaded { failure: None };
        self.request(kind, String::new(), ids)
    }

    fn request(
        &mut self,
        kind: CatalogEditorRequestKind,
        success: String,
        ids: &mut RequestIds,
    ) -> Option<CatalogEditorRequest> {
        if self.pending.is_some() {
            self.notice = Some(Notice::Hint(
                "Wait for the current request to finish.".to_owned(),
            ));
            return None;
        }
        let id = ids.next();
        let changes = match &kind {
            CatalogEditorRequestKind::SaveProject { changes, .. } => Some(changes.clone()),
            _ => None,
        };
        self.pending = Some(Pending {
            id,
            success,
            changes,
        });
        Some(CatalogEditorRequest { id, kind })
    }

    fn choose_icon(
        &mut self,
        icon: &ProjectIcon,
        context: &CatalogEditorContext<'_>,
        ids: &mut RequestIds,
    ) -> CardStep {
        match &self.body {
            CardBody::Project(_) => self.change_project_look(ids, |look| look.icon = icon.clone()),
            CardBody::Profile(card) => match ProfileIcon::try_new(icon.as_str()) {
                Ok(icon) => {
                    let look = ProfileAppearance::new(icon, card.look.shown().color());
                    self.choose_profile_look(look, context, ids)
                }
                Err(error) => self.refuse(error.to_string()),
            },
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {
                CardStep::Stay
            }
        }
    }

    fn choose_color(
        &mut self,
        color: ProjectColor,
        context: &CatalogEditorContext<'_>,
        ids: &mut RequestIds,
    ) -> CardStep {
        match &self.body {
            CardBody::Project(_) => {
                self.change_project_look(ids, |look| look.color_override = Some(color))
            }
            CardBody::Profile(card) => match PresetColor::try_from(RgbColor::from(color)) {
                Ok(color) => {
                    let look = ProfileAppearance::new(card.look.shown().icon(), color);
                    self.choose_profile_look(look, context, ids)
                }
                Err(_) => self.refuse("A profile uses one of the preset colors.".to_owned()),
            },
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {
                CardStep::Stay
            }
        }
    }

    fn change_project_look(
        &mut self,
        ids: &mut RequestIds,
        change: impl FnOnce(&mut ProjectLook),
    ) -> CardStep {
        let CardBody::Project(card) = &mut self.body else {
            return CardStep::Stay;
        };
        let mut look = card.look.shown().clone();
        change(&mut look);
        card.look.choose(look);
        self.save_look(ids).into()
    }

    fn choose_profile_look(
        &mut self,
        look: ProfileAppearance,
        context: &CatalogEditorContext<'_>,
        ids: &mut RequestIds,
    ) -> CardStep {
        let CardBody::Profile(card) = &mut self.body else {
            return CardStep::Stay;
        };
        if let Some(taken) = card.taken(look, context) {
            return self.refuse(taken.refusal());
        }
        card.look.choose(look);
        self.save_look(ids).into()
    }

    fn undo_look(&mut self, context: &CatalogEditorContext<'_>, ids: &mut RequestIds) -> CardStep {
        match &mut self.body {
            CardBody::Project(card) => {
                card.look.undo();
            }
            CardBody::Profile(card) => {
                let taken = card
                    .look
                    .undone()
                    .and_then(|look| card.taken(*look, context));
                if let Some(taken) = taken {
                    return self.refuse(taken.refusal());
                }
                card.look.undo();
            }
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {}
        }
        self.save_look(ids).into()
    }

    fn refuse(&mut self, reason: String) -> CardStep {
        self.notice = Some(Notice::Hint(reason));
        CardStep::Stay
    }

    fn save_look(&mut self, ids: &mut RequestIds) -> Option<CatalogEditorRequest> {
        let id = ids.next();
        let kind = match &mut self.body {
            CardBody::Project(card) => {
                let look = card.look.start(id)?;
                card.save_look(look)
            }
            CardBody::Profile(card) => {
                let look = card.look.start(id)?;
                card.save_look(look, None)
            }
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => {
                return None;
            }
        };
        Some(CatalogEditorRequest { id, kind })
    }

    fn awaits_look(&self, id: CatalogEditorRequestId) -> bool {
        match &self.body {
            CardBody::Project(card) => card.look.awaits(id),
            CardBody::Profile(card) => card.look.awaits(id),
            CardBody::Unloaded { .. } | CardBody::NewProject(_) | CardBody::NewProfile(_) => false,
        }
    }

    fn finish_look(&mut self, outcome: CatalogEditorOutcome) {
        let failure = match (&mut self.body, outcome) {
            (CardBody::Project(card), CatalogEditorOutcome::ProjectLookSaved(look)) => {
                card.look.finish(look);
                None
            }
            (CardBody::Profile(card), CatalogEditorOutcome::ProfileLookSaved(look)) => {
                card.look.finish(look);
                None
            }
            (CardBody::Profile(card), CatalogEditorOutcome::ProfileLookConflicted(look)) => {
                card.look.conflict(look);
                Some("Another client changed this look first; it shows here now.".to_owned())
            }
            (body, outcome) => {
                let rolled_back = match body {
                    CardBody::Project(card) => card.look.fail(),
                    CardBody::Profile(card) => card.look.fail(),
                    CardBody::Unloaded { .. }
                    | CardBody::NewProject(_)
                    | CardBody::NewProfile(_) => false,
                };
                let reason = failure_reason(outcome);
                // A newer choice saves next, and its failure says so.
                rolled_back.then(|| format!("The look was not saved: {reason}"))
            }
        };
        if let Some(failure) = failure {
            self.notice = Some(Notice::Failure(failure));
        }
    }

    fn edit_project(&mut self, edit: ProjectEdit) {
        let draft = match &mut self.body {
            CardBody::Project(card) => &mut card.draft,
            CardBody::NewProject(card) => &mut card.draft,
            CardBody::Unloaded { .. } | CardBody::Profile(_) | CardBody::NewProfile(_) => return,
        };
        if let Err(error) = draft.edit(edit) {
            self.notice = Some(Notice::Hint(error.to_string()));
        }
    }

    fn edit_profile(&mut self, edit: ProfileEdit) {
        match (&mut self.body, edit) {
            (CardBody::Profile(card), edit) => card.draft.edit(edit),
            (CardBody::NewProfile(card), ProfileEdit::Name(name)) => {
                card.name = super::bounded_text(name);
            }
            _ => {}
        }
    }

    fn save(
        &mut self,
        context: &CatalogEditorContext<'_>,
        ids: &mut RequestIds,
    ) -> Option<CatalogEditorRequest> {
        let unchanged = || Notice::Hint("No changes to save.".to_owned());
        match &mut self.body {
            CardBody::Unloaded { .. } => None,
            CardBody::Project(card) => {
                if let Err(error) = card.draft.add_typed_extension() {
                    self.notice = Some(Notice::Hint(error.to_string()));
                    self.page = CatalogEditorPage::Details;
                    return None;
                }
                let Ok((_, metadata)) = card.draft.validated() else {
                    self.page = CatalogEditorPage::Details;
                    return None;
                };
                let changes = metadata.changes_from(&card.project);
                if changes.is_unchanged() {
                    self.notice = Some(unchanged());
                    return None;
                }
                self.save_project(Box::new(changes), ProjectUpdateWarnings::default(), ids)
            }
            CardBody::Profile(card) => {
                let Ok(changes) = card.draft.changes(&card.profile, context.profiles) else {
                    self.page = CatalogEditorPage::Details;
                    return None;
                };
                if changes.is_unchanged() {
                    self.notice = Some(unchanged());
                    return None;
                }
                let success = format!("Saved {}.", card.draft.name.trim());
                self.request(CatalogEditorRequestKind::SaveProfile(changes), success, ids)
            }
            CardBody::NewProject(card) => {
                card.attempted = true;
                if let Err(error) = card.draft.add_typed_extension() {
                    self.notice = Some(Notice::Hint(error.to_string()));
                    return None;
                }
                let (project_id, metadata) = card.draft.validated().ok()?;
                let success = format!("Created {}.", metadata.display_name);
                self.request(
                    CatalogEditorRequestKind::CreateProject {
                        project: Box::new(metadata.into_new_project(project_id)),
                        profile_id: context.profile_id,
                    },
                    success,
                    ids,
                )
            }
            CardBody::NewProfile(card) => {
                card.attempted = true;
                let name = validated_name(&card.name, None, context.profiles).ok()?;
                let success = format!("Created {name}.");
                self.request(CatalogEditorRequestKind::CreateProfile(name), success, ids)
            }
        }
    }

    fn save_project(
        &mut self,
        changes: Box<ProjectChanges>,
        acknowledged: ProjectUpdateWarnings,
        ids: &mut RequestIds,
    ) -> Option<CatalogEditorRequest> {
        let CardBody::Project(card) = &self.body else {
            return None;
        };
        let project_id = card.project.id().clone();
        let success = format!("Saved {}.", card.draft.text().display_name.trim());
        self.request(
            CatalogEditorRequestKind::SaveProject {
                project_id,
                changes,
                acknowledged,
            },
            success,
            ids,
        )
    }

    fn pause(&mut self, pause: bool, ids: &mut RequestIds) -> Option<CatalogEditorRequest> {
        let CardBody::Project(card) = &self.body else {
            return None;
        };
        let id = card.project.id().clone();
        let name = card.project.display_name();
        let (kind, success) = match (pause, card.project.status()) {
            (true, ProjectStatus::Active) => (
                CatalogEditorRequestKind::PauseProject(id),
                format!("Paused {name}."),
            ),
            (false, ProjectStatus::Paused { .. }) => (
                CatalogEditorRequestKind::ResumeProject(id),
                format!("Resumed {name}."),
            ),
            _ => return None,
        };
        self.request(kind, success, ids)
    }

    fn confirm(&mut self, confirmation: Option<Confirmation>, ids: &mut RequestIds) -> CardStep {
        match confirmation {
            None => CardStep::Stay,
            Some(Confirmation::Discard(leave)) => CardStep::Leave(leave),
            Some(Confirmation::Delete) => {
                let kind = match &self.body {
                    CardBody::Project(card) => {
                        CatalogEditorRequestKind::DeleteProject(card.project.id().clone())
                    }
                    CardBody::Profile(card) => {
                        CatalogEditorRequestKind::DeleteProfile(card.profile.id())
                    }
                    CardBody::Unloaded { .. }
                    | CardBody::NewProject(_)
                    | CardBody::NewProfile(_) => return CardStep::Stay,
                };
                self.request(kind, String::new(), ids).into()
            }
            Some(Confirmation::UpdateWarnings { changes, warnings }) => {
                self.save_project(changes, warnings, ids).into()
            }
        }
    }

    fn finish(&mut self, pending: Pending, outcome: CatalogEditorOutcome) -> CardStep {
        let Pending {
            success, changes, ..
        } = pending;
        match outcome {
            CatalogEditorOutcome::LoadedProject { project, layouts } => {
                self.body = CardBody::Project(Box::new(ProjectCard::new(*project, layouts)));
            }
            CatalogEditorOutcome::LoadedProfile { profile, layouts } => {
                self.body = CardBody::Profile(Box::new(ProfileCard::new(*profile, layouts)));
            }
            CatalogEditorOutcome::LoadedNewProject { layouts } => {
                self.body = CardBody::NewProject(Box::new(NewProjectCard {
                    draft: ProjectDraft::default(),
                    layouts,
                    attempted: false,
                }));
            }
            CatalogEditorOutcome::ProjectSaved(project) => {
                if let CardBody::Project(card) = &mut self.body {
                    card.follow(*project);
                }
                self.notice = Some(Notice::Success(success));
            }
            CatalogEditorOutcome::WarningsUnacknowledged(warnings) => {
                if let Some(changes) = changes {
                    self.confirmation = Some(Confirmation::UpdateWarnings { changes, warnings });
                }
            }
            CatalogEditorOutcome::ProfileSaved { profile, failure } => {
                if let CardBody::Profile(card) = &mut self.body {
                    card.follow(*profile);
                }
                self.notice = Some(match failure {
                    Some(failure) => Notice::Failure(failure),
                    None => Notice::Success(success),
                });
            }
            CatalogEditorOutcome::ProjectCreated(session_name) => {
                return CardStep::Leave(Leave::Palette(PaletteOpening {
                    session: Some(HostSession::local(session_name.into())),
                    ..PaletteOpening::default()
                }));
            }
            CatalogEditorOutcome::ProfileCreated(id) => {
                return CardStep::Created {
                    target: CatalogEditorTarget::Profile(id),
                    notice: success,
                };
            }
            CatalogEditorOutcome::Deleted => return CardStep::Leave(Leave::Close),
            outcome => {
                let reason = failure_reason(outcome);
                if let CardBody::Unloaded { failure } = &mut self.body {
                    *failure = Some(reason);
                } else {
                    self.notice = Some(Notice::Failure(reason));
                }
            }
        }
        CardStep::Stay
    }

    /// The details an accepted update leaves the project with, and those it has now.
    pub(super) fn updated_metadata(
        &self,
        changes: &ProjectChanges,
    ) -> Option<(ProjectMetadata, ProjectMetadata)> {
        let CardBody::Project(card) = &self.body else {
            return None;
        };
        let current = ProjectMetadata::from(&card.project);
        Some((current.clone(), current.with_changes(changes.clone())))
    }
}

impl ProjectCard {
    fn new(project: Project, layouts: Vec<TerminalLayoutChoice>) -> Self {
        Self {
            inherited_color: project.configured_color().unwrap_or_default(),
            look: LookSaves::new(ProjectLook::from(project.appearance())),
            draft: ProjectDraft::from(&project),
            layouts,
            project,
        }
    }

    fn save_look(&self, look: ObservedChange<ProjectLook>) -> CatalogEditorRequestKind {
        CatalogEditorRequestKind::SaveProjectLook {
            project_id: self.project.id().clone(),
            look,
        }
    }

    fn follow_appearance(&mut self, appearance: &ProjectAppearance) {
        if appearance.color_override().is_none() {
            self.inherited_color = appearance.color();
        }
        self.look.observe(ProjectLook::from(appearance));
    }

    fn follow(&mut self, project: Project) {
        self.look.observe(ProjectLook::from(project.appearance()));
        self.inherited_color = project.configured_color().unwrap_or_default();
        self.draft.follow(&project);
        self.project = project;
    }
}

impl ProfileCard {
    fn new(profile: Profile, layouts: Vec<TerminalLayoutChoice>) -> Self {
        Self {
            look: LookSaves::new(profile.appearance()),
            draft: ProfileDraft::from(&profile),
            layouts,
            profile,
        }
    }

    const fn save_look(
        &self,
        look: ObservedChange<ProfileAppearance>,
        stored_before: Option<ProfileAppearance>,
    ) -> CatalogEditorRequestKind {
        CatalogEditorRequestKind::SaveProfileLook {
            profile_id: self.profile.id(),
            look,
            stored_before,
        }
    }

    fn follow(&mut self, profile: Profile) {
        self.draft.follow(&self.profile, &profile);
        self.profile = profile;
    }

    /// The other profiles' looks.
    pub(super) fn taken_looks(
        &self,
        context: &CatalogEditorContext<'_>,
    ) -> impl Iterator<Item = TakenLook> {
        context
            .profiles
            .iter()
            .filter(|profile| profile.id() != self.profile.id())
            .map(|profile| TakenLook {
                look: profile.appearance(),
                profile_name: profile.name().to_string(),
            })
    }

    fn taken(
        &self,
        look: ProfileAppearance,
        context: &CatalogEditorContext<'_>,
    ) -> Option<TakenLook> {
        self.taken_looks(context).find(|taken| taken.look == look)
    }
}

fn failure_reason(outcome: CatalogEditorOutcome) -> String {
    match outcome {
        CatalogEditorOutcome::Failed(reason) => reason,
        CatalogEditorOutcome::ProjectGone => "the project no longer exists".to_owned(),
        outcome => {
            tracing::warn!(?outcome, "the catalog editor ignored an unexpected reply");
            "the server answered something else".to_owned()
        }
    }
}
