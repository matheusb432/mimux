//! What the editor asks of the desktop and the replies that answer it.

use mimux_models::{
    NewProject, Profile, ProfileId, ProfileName, Project, ProjectChanges, ProjectId,
    ProjectMuxSessionName, ProjectUpdateWarnings,
    profiles::{appearance::ProfileAppearance, update::ObservedChange},
    terminal_layout::TerminalLayoutId,
};

use super::{ProfileDetailChanges, ProjectLook};

/// Identifies one editor request, so a late reply cannot finish a newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CatalogEditorRequestId(pub(super) u64);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEditorRequest {
    pub id: CatalogEditorRequestId,
    pub kind: CatalogEditorRequestKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CatalogEditorRequestKind {
    LoadProject(ProjectId),
    /// Reads the project again after another client may have changed it.
    RefreshProject(ProjectId),
    LoadProfile(ProfileId),
    /// Reads what a new project chooses from.
    LoadNewProject,
    /// Changes the parts of the look that differ from what the card observed, keeping the rest as
    /// the server has it.
    SaveProjectLook {
        project_id: ProjectId,
        look: ObservedChange<ProjectLook>,
    },
    SaveProfileLook {
        profile_id: ProfileId,
        look: ObservedChange<ProfileAppearance>,
        /// The look stored before the running save, for the last look of a card that closes during
        /// that save and can show neither its failure nor another client's look.
        stored_before: Option<ProfileAppearance>,
    },
    SaveProject {
        project_id: ProjectId,
        changes: Box<ProjectChanges>,
        /// The warnings the user accepted.
        acknowledged: ProjectUpdateWarnings,
    },
    SaveProfile(ProfileDetailChanges),
    /// Creates the project in the profile, or outside every profile.
    CreateProject {
        project: Box<NewProject>,
        profile_id: Option<ProfileId>,
    },
    CreateProfile(ProfileName),
    PauseProject(ProjectId),
    ResumeProject(ProjectId),
    DeleteProject(ProjectId),
    DeleteProfile(ProfileId),
}

#[derive(Debug)]
pub struct CatalogEditorReply {
    pub id: CatalogEditorRequestId,
    pub outcome: CatalogEditorOutcome,
}

#[derive(Debug)]
pub enum CatalogEditorOutcome {
    LoadedProject {
        project: Box<Project>,
        layouts: Vec<TerminalLayoutChoice>,
    },
    LoadedProfile {
        profile: Box<Profile>,
        layouts: Vec<TerminalLayoutChoice>,
    },
    LoadedNewProject {
        layouts: Vec<TerminalLayoutChoice>,
    },
    ProjectRefreshed(Box<Project>),
    ProjectGone,
    /// The look the server now has.
    ProjectLookSaved(ProjectLook),
    ProfileLookSaved(ProfileAppearance),
    /// Another client changed the look first, to this one.
    ProfileLookConflicted(ProfileAppearance),
    /// The project as the server now has it, after its details or availability changed.
    ProjectSaved(Box<Project>),
    /// The server saves the project once the user accepts what the changes leave behind.
    WarningsUnacknowledged(ProjectUpdateWarnings),
    /// The profile as the server now has it, and why some change was not saved.
    ProfileSaved {
        profile: Box<Profile>,
        failure: Option<String>,
    },
    /// The new project's session name, which the card's Create leaves to open.
    ProjectCreated(ProjectMuxSessionName),
    ProfileCreated(ProfileId),
    Deleted,
    /// The request failed; the message explains how.
    Failed(String),
}

/// A terminal layout a project or profile can choose.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayoutChoice {
    pub id: TerminalLayoutId,
    pub title: String,
}
