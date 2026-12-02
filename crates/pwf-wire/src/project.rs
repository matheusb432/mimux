use pwf_models::project::{Project, ProjectName, ProjectSource, ProjectTasks};
pub use pwf_models::project::{
    ProjectId, ProjectIdSet, ProjectIdSetError, ProjectLanding, ProjectLandingCommand,
    ProjectSelector, ProjectSelectorError, ProjectStatus,
};

/// Requests one managed project by its ID or title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectProject {
    pub selector: ProjectSelector,
    /// Project statuses eligible for the lookup.
    pub status: ProjectStatusFilter,
}

/// Requests one managed project by project ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetProject {
    /// Project ID.
    pub id: ProjectId,
    /// Project statuses eligible for the lookup.
    pub status: ProjectStatusFilter,
}

impl GetProject {
    #[must_use]
    pub fn new(id: impl Into<ProjectId>, status: ProjectStatusFilter) -> Self {
        Self {
            id: id.into(),
            status,
        }
    }
}

/// Requests replacement of one managed project's identity and locations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameProject {
    /// Existing project ID.
    pub current_id: ProjectId,
    /// Replacement project fields.
    pub fields: ProjectFields,
}

/// Requests changes to a managed project's configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateProject {
    /// Project ID.
    pub id: ProjectId,
    /// Replacement source location.
    pub source: crate::patch_field::PatchField<ProjectSource>,
    pub obsidian_vault: crate::patch_field::PatchField<pwf_models::project::ObsidianVault>,
    pub snapshot_enabled: crate::set_field::SetField<bool>,
    pub landing: crate::set_field::SetField<pwf_models::project::ProjectLanding>,
}

/// Selects whether projects that are not active are eligible for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectStatusFilter {
    /// Includes only active projects.
    ActiveOnly,
    /// Includes every project, paused and unmanaged ones too.
    IncludingPaused,
}

impl ProjectStatusFilter {
    #[must_use]
    pub const fn includes_paused(self) -> bool {
        matches!(self, Self::IncludingPaused)
    }
}

/// The projects task lists and the terminal UI cover by default: the box's active mimux profile's
/// shown projects, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScopeDefault {
    pub profile_name: String,
    pub projects: Vec<ProjectId>,
}

/// Describes the current project and whether a requested state transition changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStateChange {
    /// Current persisted project.
    pub project: Project,
    /// Reports whether the requested transition changed persisted state.
    pub changed: bool,
}

/// Carries the values required to create or replace a managed project's public fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectFields {
    pub id: ProjectId,
    pub title: ProjectName,
    pub source: Option<ProjectSource>,
    pub tasks: ProjectTasks,
    pub obsidian_vault: Option<pwf_models::project::ObsidianVault>,
    pub snapshot_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct AddVaultProject {
    pub vault_path: pwf_models::project::ObsidianVault,
    pub id: ProjectId,
    pub tasks_path: pwf_models::project::ProjectTasksRelativePath,
    pub title: Option<ProjectName>,
    pub source_path: Option<pwf_models::project::ProjectSourceValue>,
}
