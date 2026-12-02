//! Explicit protobuf mappings for project operations.

use pwf_models::project::{
    Project, ProjectId, ProjectLanding, ProjectLandingCommand, ProjectLandingCommandError,
    ProjectName, ProjectSource, ProjectSourceKind, ProjectSourceValue, ProjectStatus, ProjectTasks,
    ProjectTasksKind, ProjectTasksPath,
};
use tonic::Status;

use super::{invalid, parse, required};
use crate::{patch_field::PatchField, pb, project, set_field::SetField};

/// Reports a landing message that names no mode or an invalid command.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeProjectLandingError {
    #[error("landing names no mode")]
    MissingMode,
    #[error(transparent)]
    Command(#[from] ProjectLandingCommandError),
}

impl From<ProjectLanding> for pb::ProjectLanding {
    fn from(landing: ProjectLanding) -> Self {
        let mode = match landing {
            ProjectLanding::Off => pb::project_landing::Mode::Off(pb::ProjectLandingOff {}),
            ProjectLanding::Builtin => {
                pb::project_landing::Mode::Builtin(pb::ProjectLandingBuiltin {})
            }
            ProjectLanding::Command(command) => {
                pb::project_landing::Mode::Command(command.into_inner())
            }
        };
        Self { mode: Some(mode) }
    }
}

impl TryFrom<pb::ProjectLanding> for ProjectLanding {
    type Error = DecodeProjectLandingError;

    fn try_from(message: pb::ProjectLanding) -> Result<Self, Self::Error> {
        match message.mode.ok_or(DecodeProjectLandingError::MissingMode)? {
            pb::project_landing::Mode::Off(_) => Ok(Self::Off),
            pb::project_landing::Mode::Builtin(_) => Ok(Self::Builtin),
            pb::project_landing::Mode::Command(command) => {
                Ok(Self::Command(ProjectLandingCommand::try_new(command)?))
            }
        }
    }
}

/// Decodes a project response's landing, which every server response carries.
pub fn decode_project_landing(
    message: Option<pb::ProjectLanding>,
) -> Result<ProjectLanding, DecodeProjectLandingError> {
    message
        .ok_or(DecodeProjectLandingError::MissingMode)
        .and_then(ProjectLanding::try_from)
}

/// Reports a project response whose status the server left unspecified or this client does not
/// know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("project status {value} is not one this client knows")]
pub struct DecodeProjectStatusError {
    pub value: i32,
}

/// Decodes a project response's status, which every server response carries.
pub fn decode_project_status(value: i32) -> Result<ProjectStatus, DecodeProjectStatusError> {
    match pb::ProjectStatus::try_from(value).ok() {
        Some(pb::ProjectStatus::Active) => Ok(ProjectStatus::Active),
        Some(pb::ProjectStatus::Paused) => Ok(ProjectStatus::Paused),
        Some(pb::ProjectStatus::Unmanaged) => Ok(ProjectStatus::Unmanaged),
        Some(pb::ProjectStatus::Unspecified) | None => Err(DecodeProjectStatusError { value }),
    }
}

pub fn add_project_request(
    request: pb::AddProjectRequest,
) -> Result<project::ProjectFields, Status> {
    project_fields(required("fields", request.fields)?)
}

pub fn add_vault_project_request(
    request: pb::AddVaultProjectRequest,
) -> Result<project::AddVaultProject, Status> {
    Ok(project::AddVaultProject {
        vault_path: parse("vault_path", &request.vault_path)?,
        id: parse("id", &request.id)?,
        tasks_path: parse("tasks_path", &request.tasks_path)?,
        title: request
            .title
            .map(|value| ProjectName::try_new(value).map_err(|error| invalid("title", error)))
            .transpose()?,
        source_path: request
            .source_path
            .map(|value| {
                ProjectSourceValue::try_new(value).map_err(|error| invalid("source_path", error))
            })
            .transpose()?,
    })
}

#[must_use]
pub fn add_vault_project_response(id: ProjectId) -> pb::AddVaultProjectResponse {
    pb::AddVaultProjectResponse {
        id: id.into_inner(),
    }
}

pub fn delete_project_request(request: pb::DeleteProjectRequest) -> Result<ProjectId, Status> {
    let pb::DeleteProjectRequest { id } = request;
    parse("id", &id)
}

#[must_use]
pub fn delete_project_response() -> pb::DeleteProjectResponse {
    pb::DeleteProjectResponse {}
}

pub fn get_project_request(
    request: pb::GetProjectRequest,
) -> Result<project::SelectProject, Status> {
    let pb::GetProjectRequest { project, status } = request;
    Ok(project::SelectProject {
        selector: parse("project", &project)?,
        status: project_status_filter(status)?,
    })
}

pub fn list_projects_request(
    request: pb::ListProjectsRequest,
) -> Result<project::ProjectStatusFilter, Status> {
    project_status_filter(request.status)
}

pub fn pause_project_request(request: pb::PauseProjectRequest) -> Result<ProjectId, Status> {
    let pb::PauseProjectRequest { id } = request;
    parse("id", &id)
}

pub fn rename_project_request(
    request: pb::RenameProjectRequest,
) -> Result<project::RenameProject, Status> {
    Ok(project::RenameProject {
        current_id: parse("current_id", &request.current_id)?,
        fields: project_fields(required("fields", request.fields)?)?,
    })
}

pub fn resume_project_request(request: pb::ResumeProjectRequest) -> Result<ProjectId, Status> {
    let pb::ResumeProjectRequest { id } = request;
    parse("id", &id)
}

pub fn update_project_request(
    request: pb::UpdateProjectRequest,
) -> Result<project::UpdateProject, Status> {
    let source_value = match source_value_update(request.source_value)? {
        PatchField::Set(source_value) => PatchField::Set(ProjectSource::new(
            ProjectSourceKind::Directory,
            source_value,
        )),
        PatchField::Clear => PatchField::Clear,
        PatchField::NoAction => PatchField::NoAction,
    };
    let obsidian_vault = match request.obsidian_vault {
        None => PatchField::NoAction,
        Some(update) => match required("obsidian_vault.operation", update.operation)? {
            pb::string_patch_field::Operation::Clear(_) => PatchField::Clear,
            pb::string_patch_field::Operation::Set(value) => PatchField::Set(
                pwf_models::project::ObsidianVault::try_new(value)
                    .map_err(|error| invalid("obsidian_vault", error))?,
            ),
        },
    };
    let snapshot_enabled = SetField::from(request.snapshot_enabled);
    let landing = SetField::from(
        request
            .landing
            .map(ProjectLanding::try_from)
            .transpose()
            .map_err(|error| invalid("landing", error))?,
    );
    if source_value.is_unchanged()
        && matches!(obsidian_vault, PatchField::NoAction)
        && snapshot_enabled.is_unchanged()
        && landing.is_unchanged()
    {
        return Err(invalid("project", "at least one update is required"));
    }
    Ok(project::UpdateProject {
        id: parse("id", &request.id)?,
        source: source_value,
        obsidian_vault,
        snapshot_enabled,
        landing,
    })
}

#[must_use]
pub fn add_project_response(project: Project) -> pb::AddProjectResponse {
    let Project {
        id,
        title,
        source,
        tasks,
        created_at,
        status,
        obsidian_vault,
        snapshot_enabled,
        landing,
    } = project;
    pb::AddProjectResponse {
        id: id.into_inner(),
        title: title.into_inner(),
        source_kind: source.as_ref().map(|source| source.kind().to_string()),
        source_value: source.map(|source| source.value().to_string()),
        tasks_kind: tasks.kind().to_string(),
        tasks_path: tasks.path().to_string(),
        created_at: created_at.into_inner(),
        status: project_status_message(status) as i32,
        obsidian_vault: obsidian_vault.map(pwf_models::project::ObsidianVault::into_inner),
        snapshot_enabled,
        landing: Some(landing.into()),
    }
}

#[must_use]
pub fn get_project_response(project: Project) -> pb::GetProjectResponse {
    let Project {
        id,
        title,
        source,
        tasks,
        created_at,
        status,
        obsidian_vault,
        snapshot_enabled,
        landing,
    } = project;
    pb::GetProjectResponse {
        id: id.into_inner(),
        title: title.into_inner(),
        source_kind: source.as_ref().map(|source| source.kind().to_string()),
        source_value: source.map(|source| source.value().to_string()),
        tasks_kind: tasks.kind().to_string(),
        tasks_path: tasks.path().to_string(),
        created_at: created_at.into_inner(),
        status: project_status_message(status) as i32,
        obsidian_vault: obsidian_vault.map(pwf_models::project::ObsidianVault::into_inner),
        snapshot_enabled,
        landing: Some(landing.into()),
    }
}

#[must_use]
pub fn get_default_scope_response(
    scope: Option<project::ProjectScopeDefault>,
) -> pb::GetDefaultScopeResponse {
    match scope {
        Some(scope) => pb::GetDefaultScopeResponse {
            profile_name: Some(scope.profile_name),
            project_ids: scope.projects.iter().map(ToString::to_string).collect(),
        },
        None => pb::GetDefaultScopeResponse::default(),
    }
}

pub fn list_projects_response(projects: Vec<Project>) -> pb::ListProjectsResponse {
    pb::ListProjectsResponse {
        projects: projects.into_iter().map(project_message).collect(),
    }
}

#[must_use]
pub fn pause_project_response(change: project::ProjectStateChange) -> pb::PauseProjectResponse {
    pb::PauseProjectResponse {
        project: Some(project_message(change.project)),
        changed: change.changed,
    }
}

#[must_use]
pub fn rename_project_response(project: Project) -> pb::RenameProjectResponse {
    let Project {
        id,
        title,
        source,
        tasks,
        created_at,
        status,
        obsidian_vault,
        snapshot_enabled,
        landing,
    } = project;
    pb::RenameProjectResponse {
        id: id.into_inner(),
        title: title.into_inner(),
        source_kind: source.as_ref().map(|source| source.kind().to_string()),
        source_value: source.map(|source| source.value().to_string()),
        tasks_kind: tasks.kind().to_string(),
        tasks_path: tasks.path().to_string(),
        created_at: created_at.into_inner(),
        status: project_status_message(status) as i32,
        obsidian_vault: obsidian_vault.map(pwf_models::project::ObsidianVault::into_inner),
        snapshot_enabled,
        landing: Some(landing.into()),
    }
}

#[must_use]
pub fn resume_project_response(change: project::ProjectStateChange) -> pb::ResumeProjectResponse {
    pb::ResumeProjectResponse {
        project: Some(project_message(change.project)),
        changed: change.changed,
    }
}

#[must_use]
pub fn update_project_response() -> pb::UpdateProjectResponse {
    pb::UpdateProjectResponse {}
}

fn project_fields(fields: pb::ProjectFields) -> Result<project::ProjectFields, Status> {
    let source = match (fields.source_kind, fields.source_value) {
        (None, None) => None,
        (Some(kind), Some(value)) => Some(ProjectSource::new(
            ProjectSourceKind::try_from(kind.as_str())
                .map_err(|error| invalid("fields.source_kind", error))?,
            ProjectSourceValue::try_new(value)
                .map_err(|error| invalid("fields.source_value", error))?,
        )),
        _ => {
            return Err(invalid(
                "fields.source",
                "kind and value must both be present or absent",
            ));
        }
    };
    let tasks_kind = ProjectTasksKind::try_from(fields.tasks_kind.as_str())
        .map_err(|error| invalid("fields.tasks_kind", error))?;
    Ok(project::ProjectFields {
        snapshot_enabled: fields.snapshot_enabled,
        id: ProjectId::try_new(fields.id)
            .map_err(|_| invalid("fields.id", "expected two to four ASCII letters"))?,
        title: ProjectName::try_new(fields.title)
            .map_err(|error| invalid("fields.title", error))?,
        source,
        obsidian_vault: fields
            .obsidian_vault
            .map(|value| {
                pwf_models::project::ObsidianVault::try_new(value)
                    .map_err(|error| invalid("fields.obsidian_vault", error))
            })
            .transpose()?,
        tasks: ProjectTasks::new(
            tasks_kind,
            ProjectTasksPath::try_new(fields.tasks_path)
                .map_err(|_| invalid("fields.tasks_path", "must not be blank"))?,
        ),
    })
}

fn source_value_update(
    update: Option<pb::StringPatchField>,
) -> Result<PatchField<ProjectSourceValue>, Status> {
    let Some(update) = update else {
        return Ok(PatchField::NoAction);
    };
    match required("source_value.operation", update.operation)? {
        pb::string_patch_field::Operation::Set(value) => ProjectSourceValue::try_new(value)
            .map(PatchField::Set)
            .map_err(|_| invalid("source_value", "must not be blank")),
        pb::string_patch_field::Operation::Clear(_) => Ok(PatchField::Clear),
    }
}

fn project_message(project: Project) -> pb::Project {
    let Project {
        id,
        title,
        source,
        tasks,
        created_at,
        status,
        obsidian_vault,
        snapshot_enabled,
        landing,
    } = project;
    pb::Project {
        id: id.into_inner(),
        title: title.into_inner(),
        source_kind: source.as_ref().map(|source| source.kind().to_string()),
        source_value: source.map(|source| source.value().to_string()),
        tasks_kind: tasks.kind().to_string(),
        tasks_path: tasks.path().to_string(),
        created_at: created_at.into_inner(),
        status: project_status_message(status) as i32,
        obsidian_vault: obsidian_vault.map(pwf_models::project::ObsidianVault::into_inner),
        snapshot_enabled,
        landing: Some(landing.into()),
    }
}

const fn project_status_message(status: ProjectStatus) -> pb::ProjectStatus {
    match status {
        ProjectStatus::Active => pb::ProjectStatus::Active,
        ProjectStatus::Paused => pb::ProjectStatus::Paused,
        ProjectStatus::Unmanaged => pb::ProjectStatus::Unmanaged,
    }
}

fn project_status_filter(value: i32) -> Result<project::ProjectStatusFilter, Status> {
    match pb::ProjectStatusFilter::try_from(value).ok() {
        Some(pb::ProjectStatusFilter::ActiveOnly) => Ok(project::ProjectStatusFilter::ActiveOnly),
        Some(pb::ProjectStatusFilter::IncludingPaused) => {
            Ok(project::ProjectStatusFilter::IncludingPaused)
        }
        Some(pb::ProjectStatusFilter::Unspecified) | None => {
            Err(invalid("status", "must be specified"))
        }
    }
}

#[cfg(test)]
mod tests {
    use tonic::Code;

    use crate::pb::{StringPatchField, UpdateProjectRequest, string_patch_field};

    #[test]
    fn update_project_request_requires_one_valid_source_update() {
        let command = super::update_project_request(UpdateProjectRequest {
            obsidian_vault: None,
            snapshot_enabled: None,
            landing: None,
            id: "foo".to_string(),
            source_value: Some(StringPatchField {
                operation: Some(string_patch_field::Operation::Set("/work/new".to_string())),
            }),
        })
        .unwrap();

        assert_eq!(command.id.as_ref(), "FOO");
        assert_eq!(command.snapshot_enabled, super::SetField::NoAction);
        assert!(
            matches!(command.source, crate::patch_field::PatchField::Set(value) if value.value().as_ref() == "/work/new")
        );

        for source_value in [
            None,
            Some(StringPatchField { operation: None }),
            Some(StringPatchField {
                operation: Some(string_patch_field::Operation::Set(" ".to_string())),
            }),
        ] {
            let error = super::update_project_request(UpdateProjectRequest {
                obsidian_vault: None,
                snapshot_enabled: None,
                landing: None,
                id: "FOO".to_string(),
                source_value,
            })
            .unwrap_err();

            assert_eq!(error.code(), Code::InvalidArgument);
        }
    }

    #[test]
    fn update_project_request_accepts_each_snapshot_choice_without_other_updates() {
        for enabled in [false, true] {
            let command = super::update_project_request(UpdateProjectRequest {
                id: "FOO".to_string(),
                source_value: None,
                obsidian_vault: None,
                snapshot_enabled: Some(enabled),
                landing: None,
            })
            .unwrap();

            assert_eq!(command.snapshot_enabled, super::SetField::Set(enabled));
            assert_eq!(command.source, super::PatchField::NoAction);
            assert_eq!(command.obsidian_vault, super::PatchField::NoAction);
        }
    }

    #[test]
    fn update_project_request_parses_each_landing_and_rejects_invalid_ones() {
        let request = |mode| UpdateProjectRequest {
            id: "FOO".to_string(),
            source_value: None,
            obsidian_vault: None,
            snapshot_enabled: None,
            landing: Some(crate::pb::ProjectLanding { mode }),
        };
        for landing in [
            super::ProjectLanding::Off,
            super::ProjectLanding::Builtin,
            super::ProjectLanding::Command("just land".parse().unwrap()),
        ] {
            let message = crate::pb::ProjectLanding::from(landing.clone());
            let command = super::update_project_request(request(message.mode)).unwrap();
            assert_eq!(command.landing, super::SetField::Set(landing));
        }
        for mode in [
            None,
            Some(crate::pb::project_landing::Mode::Command(" ".to_string())),
        ] {
            let error = super::update_project_request(request(mode)).unwrap_err();
            assert_eq!(error.code(), Code::InvalidArgument);
        }
    }
}
