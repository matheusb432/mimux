//! Uploads the window asks for, answered off the desktop's loop: reading where a project's
//! uploads land for the drop card, and uploading a batch one file at a time into the project's
//! current upload folder, on this machine or through the server on the session's host.
//!
//! The quake answers the same requests through these functions.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use mimux_client::{MimuxClient, RpcError, request, upload_request};
use mimux_models::{Project, ProjectId, RemoteHost, UploadFileBytes, UploadFileName};
use mimux_wire::pb;
use tokio::{io::AsyncReadExt as _, sync::mpsc};

use crate::{
    server_access::ServerAccess,
    window_shell::{
        ShellCommand,
        uploads::{
            FileOutcome, UploadBatch, UploadDestination, UploadDestinationRequest, UploadReply,
            UploadRequest, upload_folder,
        },
    },
};

/// Bounds reading a destination; the server bounds each upload itself.
const DESTINATION_DURATION_MAX: Duration = Duration::from_secs(10);
const BYTES_PER_MEBIBYTE: usize = 1024 * 1024;

/// Answers `request` in the background, reporting to the window through `commands`.
pub(crate) fn answer(
    access: &ServerAccess,
    request: UploadRequest,
    commands: &mpsc::Sender<ShellCommand>,
) {
    let access = access.clone();
    let commands = commands.clone();
    match request {
        UploadRequest::Destination(request) => {
            tokio::spawn(destination(access, request, commands));
        }
        UploadRequest::Send(batch) => {
            tokio::spawn(upload(access, batch, commands));
        }
    }
}

/// Reads the project and names the folder its uploads land in; a failed read names the project
/// by its ID and no folder.
async fn destination(
    access: ServerAccess,
    request: UploadDestinationRequest,
    commands: mpsc::Sender<ShellCommand>,
) {
    let read = tokio::time::timeout(
        DESTINATION_DURATION_MAX,
        read_project(&access, &request.project),
    )
    .await
    .context("the server did not answer in time")
    .and_then(|project| project);
    let destination = match read {
        Ok(project) => UploadDestination {
            project_name: project.display_name().to_string(),
            folder: upload_folder(&project, request.host.as_ref(), home().as_deref()),
        },
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                project = %request.project,
                "the upload destination was not read"
            );
            UploadDestination {
                project_name: request.project.to_string(),
                folder: None,
            }
        }
    };
    let _ = commands
        .send(ShellCommand::Upload(UploadReply::Destination {
            request,
            destination,
        }))
        .await;
}

async fn read_project(access: &ServerAccess, project: &ProjectId) -> anyhow::Result<Project> {
    let project = access
        .connect()
        .await?
        .projects()
        .get_project(request(pb::GetProjectRequest {
            project_id: project.to_string(),
        }))
        .await
        .map_err(RpcError::from)?
        .into_inner()
        .project
        .with_context(|| format!("project {project} no longer exists"))?;
    Ok(Project::try_from(project)?)
}

fn home() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|directories| directories.home_dir().to_owned())
}

/// Uploads every file in order, reporting progress after each, then every file's outcome.
async fn upload(access: ServerAccess, batch: UploadBatch, commands: mpsc::Sender<ShellCommand>) {
    let mut sizes = Vec::with_capacity(batch.files.len());
    for file in &batch.files {
        sizes.push(regular_file_size(file).await);
    }
    let total_bytes = sizes.iter().filter_map(|size| size.as_ref().ok()).sum();
    let client = access.connect().await;
    let mut done_bytes = 0;
    let mut outcomes = Vec::with_capacity(batch.files.len());
    for (file, size) in batch.files.iter().zip(sizes) {
        let stored = match (&client, size) {
            (_, Err(reason)) => Err(reason),
            (Err(error), Ok(_)) => Err(format!("the server did not accept a connection: {error}")),
            (Ok(client), Ok(size_bytes)) => {
                let stored = upload_file(client, &batch.project, batch.host.as_ref(), file).await;
                done_bytes += size_bytes;
                stored
            }
        };
        outcomes.push(match stored {
            Ok(path) => FileOutcome::Stored(path),
            Err(reason) => FileOutcome::Failed {
                name: display_name(file),
                reason,
            },
        });
        let progress = UploadReply::Progress {
            id: batch.id,
            done_bytes,
            total_bytes,
        };
        if commands.send(ShellCommand::Upload(progress)).await.is_err() {
            return;
        }
    }
    let _ = commands
        .send(ShellCommand::Upload(UploadReply::Finished {
            id: batch.id,
            outcomes,
        }))
        .await;
}

/// The size of a regular file within the upload limit, checked before reading it; otherwise why
/// it cannot upload.
async fn regular_file_size(file: &Path) -> Result<u64, String> {
    let metadata = tokio::fs::metadata(file)
        .await
        .map_err(|error| format!("cannot be read: {error}"))?;
    match file_refusal(metadata.is_dir(), metadata.is_file(), metadata.len()) {
        Some(reason) => Err(reason),
        None => Ok(metadata.len()),
    }
}

/// Why a file cannot upload: a folder, anything but a regular file, or a file beyond the upload
/// limit; `None` for one that can.
fn file_refusal(is_directory: bool, is_file: bool, size_bytes: u64) -> Option<String> {
    if is_directory {
        return Some("folders cannot be uploaded".to_owned());
    }
    if !is_file {
        return Some("only regular files can be uploaded".to_owned());
    }
    (size_bytes > UploadFileBytes::SIZE_BYTES_MAX_U64).then(|| {
        format!(
            "larger than the {} MiB upload limit",
            UploadFileBytes::SIZE_BYTES_MAX / BYTES_PER_MEBIBYTE
        )
    })
}

/// Reads `file` within the upload limit and uploads it; returns the stored file's absolute path
/// on the machine that keeps it.
async fn upload_file(
    client: &MimuxClient,
    project: &ProjectId,
    host: Option<&RemoteHost>,
    file: &Path,
) -> Result<String, String> {
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "its name is not UTF-8".to_owned())
        .and_then(|name| {
            UploadFileName::try_new(name.to_owned()).map_err(|error| error.to_string())
        })?;
    let data = read_bounded(file)
        .await
        .map_err(|error| format!("cannot be read: {error}"))?;
    let data = UploadFileBytes::try_new(data).map_err(|error| error.to_string())?;
    let size_bytes = data.size_bytes_u64();
    client
        .files()
        .upload_project_file(upload_request(
            pb::UploadProjectFileRequest {
                project_id: project.to_string(),
                file_name: name.as_str().to_owned(),
                data: data.into_inner(),
                host: host.map(ToString::to_string),
                directory_path: None,
            },
            size_bytes,
        ))
        .await
        .map(|response| response.into_inner().path)
        .map_err(|status| RpcError::from(status).to_string())
}

/// Reads one byte past the upload limit, so a file that grew past it fails without being read
/// whole.
async fn read_bounded(file: &Path) -> std::io::Result<Vec<u8>> {
    let mut data = Vec::new();
    tokio::fs::File::open(file)
        .await?
        .take(UploadFileBytes::SIZE_BYTES_MAX_U64 + 1)
        .read_to_end(&mut data)
        .await?;
    Ok(data)
}

/// Names a file in the status: its own name, or its whole path without one.
fn display_name(file: &Path) -> String {
    file.file_name().map_or_else(
        || file.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_regular_files_within_the_upload_limit_upload() {
        let limit = UploadFileBytes::SIZE_BYTES_MAX_U64;
        assert_eq!(file_refusal(false, true, 0), None);
        assert_eq!(file_refusal(false, true, limit), None);
        assert_eq!(
            file_refusal(false, true, limit + 1).as_deref(),
            Some("larger than the 100 MiB upload limit")
        );
        assert_eq!(
            file_refusal(true, false, 4096).as_deref(),
            Some("folders cannot be uploaded")
        );
        assert_eq!(
            file_refusal(false, false, 0).as_deref(),
            Some("only regular files can be uploaded")
        );
    }

    #[test]
    fn a_file_is_named_by_its_own_name() {
        assert_eq!(
            display_name(Path::new("/srv/demo/notes (2).md")),
            "notes (2).md"
        );
        assert_eq!(display_name(Path::new("/")), "/");
    }
}
