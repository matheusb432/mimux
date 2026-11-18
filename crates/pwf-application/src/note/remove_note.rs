//! Removes one note from a managed project.
use pwf_models::{
    note::NoteSelector,
    project::{ProjectId, ProjectName},
};
use pwf_wire::{
    confirmation::RemoveNoteConfirmation,
    note::{MutatedNote, RemoveNote, RemovedNoteOutcome},
};

use crate::{
    ports::{
        confirmation::{ConfirmationClient, ConfirmationClientError},
        project_note::{DeleteProjectNoteError, ProjectNotes},
        project_store::ProjectStore,
    },
    project::{get_active_project, get_project::GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum RemoveNoteError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error("Note id '{selector}' does not belong to project {project_id}.")]
    ProjectMismatch {
        selector: NoteSelector,
        project_id: ProjectId,
    },
    #[error("No such note {id} in {project}.")]
    NoSuchNote {
        id: pwf_models::note::NoteId,
        project: ProjectName,
    },
    #[error("note {id} changed since confirmation was prepared")]
    Changed { id: pwf_models::note::NoteId },
    #[error(transparent)]
    Store(anyhow::Error),
    #[error(transparent)]
    Confirmation(#[from] ConfirmationClientError),
}

/// Resolves and deletes one note after confirming its representation exists.
#[cqrsy::command]
pub async fn execute(
    command: RemoveNote,
    store: &impl ProjectNotes,
    project_store: &impl ProjectStore,
    confirmation_client: &mut dyn ConfirmationClient<Confirmation = RemoveNoteConfirmation>,
) -> Result<RemovedNoteOutcome, RemoveNoteError> {
    let project = get_active_project::execute(command.project_id, project_store).await?;
    let id =
        command
            .selector
            .resolve(&project.id)
            .ok_or_else(|| RemoveNoteError::ProjectMismatch {
                selector: command.selector,
                project_id: project.id.clone(),
            })?;
    let note = store
        .get_note(&project, &id)
        .map_err(|error| RemoveNoteError::Store(anyhow::Error::new(error)))?;
    let Some(note) = note else {
        return Err(RemoveNoteError::NoSuchNote {
            id,
            project: project.title,
        });
    };
    let confirmation = RemoveNoteConfirmation {
        note_identifier: id.clone(),
        project: project.title.clone(),
        title: note.note.title.clone(),
    };
    if !confirmation_client.confirm(confirmation).await? {
        return Ok(RemovedNoteOutcome::Aborted { note_id: id });
    }
    confirmation_client.lock_task_writers().await?;
    store
        .delete_note(&project, &id, &note.revision)
        .map_err(|error| match error {
            DeleteProjectNoteError::Changed { id } => RemoveNoteError::Changed { id },
            DeleteProjectNoteError::Store(error) => {
                RemoveNoteError::Store(anyhow::Error::new(error))
            }
        })?;
    Ok(RemovedNoteOutcome::Removed(MutatedNote {
        id,
        project: project.title,
        title: note.note.title,
    }))
}
