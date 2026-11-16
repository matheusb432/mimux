//! The requests the window sends the desktop about uploads, and the desktop's replies.

use std::{path::PathBuf, sync::Arc};

use mimux_models::{ProjectId, RemoteHost};
use tokio_util::sync::CancellationToken;

use super::UploadBatchId;

/// Stops one batch's upload: the shell cancels it when the batch's tab closes, since no terminal
/// is left to take the stored paths. Clones share it and are equal only to each other.
#[derive(Clone, Debug, Default)]
pub struct UploadCancellation(Arc<CancellationToken>);

impl UploadCancellation {
    pub fn cancel(&self) {
        self.0.cancel();
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    /// Runs `work` to its end, unless the batch is cancelled first, which drops `work` and
    /// returns `None`.
    pub async fn run_until_cancelled<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        self.0.run_until_cancelled(work).await
    }
}

impl PartialEq for UploadCancellation {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for UploadCancellation {}

/// What the window asks the desktop about uploads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadRequest {
    /// Reads where a project's uploads land, for the drop card.
    Destination(UploadDestinationRequest),
    /// Uploads files one at a time into a project's current upload folder.
    Send(UploadBatch),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDestinationRequest {
    pub project: ProjectId,
    /// The machine whose copy of the project stores the files; `None` is this one.
    pub host: Option<RemoteHost>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadBatch {
    pub id: UploadBatchId,
    pub project: ProjectId,
    pub host: Option<RemoteHost>,
    /// Files on this machine, uploaded in this order.
    pub files: Vec<PathBuf>,
    /// Stops the file uploading and those after it, which the batch reports as stopped.
    pub cancellation: UploadCancellation,
}

/// What the desktop reports about uploads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadReply {
    Destination {
        request: UploadDestinationRequest,
        destination: UploadDestination,
    },
    /// The files done so far, whether stored or failed, by their sizes.
    Progress {
        id: UploadBatchId,
        done_bytes: u64,
        total_bytes: u64,
    },
    /// Every file's outcome, in the batch's order.
    Finished {
        id: UploadBatchId,
        outcomes: Vec<FileOutcome>,
    },
}

/// Where a project's uploads land, as the drop card names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDestination {
    pub project_name: String,
    /// Absent when the folder is unknown, such as on another host.
    pub folder: Option<String>,
}

/// How one file of a batch ended.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileOutcome {
    /// The file's absolute path on the machine that stored it.
    Stored(String),
    Failed {
        name: String,
        reason: String,
    },
}
