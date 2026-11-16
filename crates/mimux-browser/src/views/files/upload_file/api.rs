use futures_util::{FutureExt as _, future};
use gloo_timers::future::TimeoutFuture;
use mimux_client::{
    MimuxClient, RpcError, request,
    resumable_upload::{self, ResumableUpload, ResumableUploadStep, UploadChunkRange},
    streamed_upload::{StreamedUpload, UploadProgress},
};
use mimux_models::UploadDirectoryPath;
use mimux_wire::pb::{
    CommitUploadSessionRequest, CreateUploadSessionRequest, DeleteUploadSessionRequest,
    GetUploadSessionRequest, UploadSessionProjectDestination, create_upload_session_request,
};
use num_traits::ToPrimitive as _;

use super::{UploadAttemptError, UploadDestination};
use crate::shared::{
    foreground::{ForegroundContext, ForegroundEvent},
    grpc::RequestError,
};

/// A server-side session an upload staged its bytes in, which a retry continues.
#[derive(Clone, Debug)]
pub(super) struct UploadSessionHandle {
    id: String,
    chunk_size_bytes_max: u64,
}

/// What an upload reports while it runs.
#[derive(Clone, Copy)]
pub(super) struct UploadObserver<Progress, Reconnecting, Session> {
    pub(super) on_progress: Progress,
    /// Whether the upload is waiting to retry after losing its connection.
    pub(super) on_reconnecting: Reconnecting,
    /// The session holding the staged bytes, absent once nothing remains to resume.
    pub(super) on_session: Session,
}

/// The file an upload sends and where it goes.
pub(super) struct UploadTarget<'a> {
    pub(super) grpc_client: &'a MimuxClient,
    pub(super) destination: &'a UploadDestination,
    pub(super) file_name: &'a str,
    pub(super) file: &'a web_sys::File,
    pub(super) size_bytes: u64,
}

/// Sends the file through a resumable session, continuing `resume` when an earlier attempt left
/// one, and returns the uploaded file's path. A server that predates sessions, and an upload into
/// another host, which sessions do not reach, send the file in one request.
pub(super) async fn upload_file(
    target: &UploadTarget<'_>,
    foreground: &ForegroundContext,
    resume: Option<UploadSessionHandle>,
    observer: UploadObserver<
        impl Fn(UploadProgress) + Copy + 'static,
        impl Fn(bool),
        impl Fn(Option<UploadSessionHandle>),
    >,
) -> Result<String, UploadAttemptError> {
    let Some(session_destination) = session_destination(target.destination) else {
        return upload_whole(target, observer.on_progress).await;
    };
    let mut upload = resume.as_ref().map_or_else(
        || ResumableUpload::new(target.size_bytes),
        |session| ResumableUpload::resume(target.size_bytes, session.chunk_size_bytes_max),
    );
    let mut session = resume;
    loop {
        let step = upload.next_step();
        let outcome = match step {
            ResumableUploadStep::CreateSession => {
                match create_session(target, session_destination.clone()).await {
                    Ok(created) => {
                        upload.record_session_created(created.chunk_size_bytes_max);
                        (observer.on_session)(Some(created.clone()));
                        session = Some(created);
                        Ok(())
                    }
                    Err(error) if session.is_none() && resumable_upload::is_unsupported(&error) => {
                        return upload_whole(target, observer.on_progress).await;
                    }
                    Err(error) => Err(error),
                }
            }
            ResumableUploadStep::Wait(delay) => {
                (observer.on_reconnecting)(true);
                wait_or_foreground(foreground, delay).await;
                Ok(())
            }
            ResumableUploadStep::ProbeSession => {
                probe_session(target, session_id(session.as_ref())?)
                    .await
                    .and_then(|staged_bytes| upload.record_staged(staged_bytes))
            }
            ResumableUploadStep::AppendChunk(range) => {
                let staged_before = upload.staged_bytes();
                let on_progress = observer.on_progress;
                let size_bytes = target.size_bytes;
                append_chunk(target, session_id(session.as_ref())?, range, move |sent| {
                    on_progress(UploadProgress::new(staged_before + sent, size_bytes));
                })
                .await?
                .and_then(|staged_bytes| upload.record_staged(staged_bytes))
            }
            ResumableUploadStep::Commit => {
                match commit_session(target, session_id(session.as_ref())?).await {
                    Ok(path) => {
                        (observer.on_session)(None);
                        return Ok(path);
                    }
                    Err(error) => Err(error),
                }
            }
        };
        match outcome {
            Ok(()) if !matches!(step, ResumableUploadStep::Wait(_)) => {
                (observer.on_reconnecting)(false);
                (observer.on_progress)(upload.progress(0));
            }
            Ok(()) => {}
            Err(error) => {
                if let Err(error) = upload.record_failure(error) {
                    (observer.on_reconnecting)(false);
                    return Err(RequestError::from(error).into());
                }
            }
        }
    }
}

/// A session request that stalls on a dropped mobile link fails at its deadline, which the upload
/// retries as a transient failure.
async fn probe_session(target: &UploadTarget<'_>, id: String) -> Result<u64, RpcError> {
    target
        .grpc_client
        .files()
        .get_upload_session(request(GetUploadSessionRequest {
            upload_session_id: id,
        }))
        .await
        .map(|response| response.into_inner().staged_size_bytes)
        .map_err(|status| RpcError::from_status(&status))
}

/// Sends one chunk straight from the file, reporting how many of its bytes left the browser.
/// Returns the server's staged length, or the request's failure.
async fn append_chunk(
    target: &UploadTarget<'_>,
    id: String,
    range: UploadChunkRange,
    on_sent: impl Fn(u64) + 'static,
) -> Result<Result<u64, RpcError>, UploadAttemptError> {
    let chunk = target
        .file
        .slice_with_f64_and_f64(
            range.offset_bytes.to_f64().unwrap_or_default(),
            range.end_bytes.to_f64().unwrap_or_default(),
        )
        .map_err(|_| UploadAttemptError::Read)?;
    let append = StreamedUpload::append_upload_chunk(id, range.offset_bytes, range.size_bytes())?;
    Ok(target
        .grpc_client
        .send_streamed_upload(&append, &chunk, move |progress| {
            on_sent(progress.sent_bytes().min(range.size_bytes()));
        })
        .await
        .map(|response| response.staged_size_bytes))
}

async fn commit_session(target: &UploadTarget<'_>, id: String) -> Result<String, RpcError> {
    target
        .grpc_client
        .files()
        .commit_upload_session(request(CommitUploadSessionRequest {
            upload_session_id: id,
        }))
        .await
        .map(|response| response.into_inner().path)
        .map_err(|status| RpcError::from_status(&status))
}

/// Releases the staged bytes of an upload the user abandoned.
pub(super) async fn delete_session(grpc_client: &MimuxClient, session: UploadSessionHandle) {
    // A session that cannot be deleted now expires on the server.
    let _ = grpc_client
        .files()
        .delete_upload_session(request(DeleteUploadSessionRequest {
            upload_session_id: session.id,
        }))
        .await;
}

fn session_id(session: Option<&UploadSessionHandle>) -> Result<String, UploadAttemptError> {
    session
        .map(|session| session.id.clone())
        .ok_or_else(|| RequestError::invalid_response().into())
}

/// Where a session stores the file, absent for another host, which sessions do not reach.
fn session_destination(
    destination: &UploadDestination,
) -> Option<create_upload_session_request::Destination> {
    match destination {
        UploadDestination::Directory(path) => Some(
            create_upload_session_request::Destination::DirectoryPath(path_text(path)),
        ),
        UploadDestination::Project { project_id, path } => Some(
            create_upload_session_request::Destination::Project(UploadSessionProjectDestination {
                project_id: project_id.to_string(),
                directory_path: Some(path_text(path)),
            }),
        ),
        UploadDestination::RemoteProject { .. } => None,
    }
}

async fn create_session(
    target: &UploadTarget<'_>,
    destination: create_upload_session_request::Destination,
) -> Result<UploadSessionHandle, RpcError> {
    let response = target
        .grpc_client
        .files()
        .create_upload_session(request(CreateUploadSessionRequest {
            destination: Some(destination),
            file_name: target.file_name.to_owned(),
            size_bytes: target.size_bytes,
        }))
        .await
        .map_err(|status| RpcError::from_status(&status))?
        .into_inner();
    Ok(UploadSessionHandle {
        id: response.upload_session_id,
        chunk_size_bytes_max: response.chunk_size_bytes_max,
    })
}

/// Waits `delay`, or less when the page returns to the foreground or the network comes back,
/// since a phone suspends the page's timers while it is away.
async fn wait_or_foreground(foreground: &ForegroundContext, delay: std::time::Duration) {
    let (sender, receiver) = futures_channel::oneshot::channel();
    let sender = std::cell::Cell::new(Some(sender));
    let _subscription = foreground.subscribe(move |event| {
        if matches!(event, ForegroundEvent::Resumed)
            && let Some(sender) = sender.take()
        {
            let _ = sender.send(());
        }
    });
    let delay_ms = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
    future::select(TimeoutFuture::new(delay_ms), receiver.map(|_| ())).await;
}

/// Sends the file in one request, for a server without resumable uploads or another host's
/// project.
async fn upload_whole(
    target: &UploadTarget<'_>,
    on_progress: impl FnMut(UploadProgress) + 'static,
) -> Result<String, UploadAttemptError> {
    let file_name = target.file_name.to_owned();
    let size_bytes = target.size_bytes;
    let project_upload = match target.destination {
        UploadDestination::Directory(path) => {
            let upload = StreamedUpload::upload_file(path_text(path), file_name, size_bytes)?;
            let response = target
                .grpc_client
                .send_streamed_upload(&upload, target.file, on_progress)
                .await
                .map_err(RequestError::from)?;
            return Ok(response.path);
        }
        UploadDestination::Project { project_id, path } => StreamedUpload::upload_project_file(
            project_id.to_string(),
            path_text(path),
            file_name,
            size_bytes,
        )?,
        UploadDestination::RemoteProject {
            host, project_id, ..
        } => StreamedUpload::upload_remote_project_file(
            project_id.to_string(),
            host.to_string(),
            file_name,
            size_bytes,
        )?,
    };
    let response = target
        .grpc_client
        .send_streamed_upload(&project_upload, target.file, on_progress)
        .await
        .map_err(RequestError::from)?;
    Ok(response.path)
}

fn path_text(path: &UploadDirectoryPath) -> String {
    path.as_path().to_string_lossy().into_owned()
}
