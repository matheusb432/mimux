//! Files dropped on, or picked for, a session tab, without a toolkit.
//!
//! The tab the files land on decides what happens, as [`drop_plan`] does: a session in a project
//! uploads them into the project's current upload folder on the session's machine, and the tab's
//! terminal then receives their stored paths; a session outside every project on this machine
//! receives the files' own paths; one outside every project on another host refuses them, since
//! that host has no folder to put them in. While files hover over the terminal the
//! [`DropCardView`] says which, and a running batch, then its result, shows as an
//! [`UploadStatusView`] at the tab row's end.
//!
//! The window shell gathers the tab and applies what [`Uploads`] decides: it sends the
//! [`UploadRequest`]s, which the desktop answers with [`UploadReply`]s, and pastes a finished
//! batch's paths into the tab the files landed on, even when another tab shows by then.

mod plan;
mod preview;
mod protocol;
mod shell;
mod status;

use std::path::PathBuf;

use mimux_models::{ProjectId, terminal_catalog::TerminalCatalog};
pub use plan::{
    DropPlan, DropRefusal, DropTab, TerminalReadiness, UnpastedTab, UploadTarget, drop_plan,
    paste_blocker, pasted_paths,
};
pub(super) use preview::upload_offer;
pub use preview::{DropCardView, upload_folder};
pub use protocol::{
    FileOutcome, UploadBatch, UploadCancellation, UploadDestination, UploadDestinationRequest,
    UploadReply, UploadRequest,
};
pub use status::{FinishedBatch, UploadStatusState, UploadStatusView};
use status::{file_count, finished_status, percent};

use super::tabs::NativeTabId;

/// Bounds the files one drop or pick takes, which upload one at a time.
pub const DROPPED_FILES_MAX: usize = 64;

/// Identifies one upload batch, or a refused pick's status, so a late report cannot change a
/// newer one.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct UploadBatchId(u64);

struct Drag {
    files: Option<usize>,
    /// The destination asked for while dragging over a project's tab, and the answer.
    destination: Option<(UploadDestinationRequest, Option<UploadDestination>)>,
}

struct RunningBatch {
    target: UploadTarget,
    /// The batch's progress, which shows while no notice covers it.
    status: UploadStatusView,
    cancellation: UploadCancellation,
}

/// The window's drag, its running batch, and the status at the tab row's end.
pub struct Uploads {
    drag: Option<Drag>,
    running: Option<RunningBatch>,
    /// A finished batch's result or a refused pick's reason, which shows over a running batch's
    /// progress until it fades.
    notice: Option<UploadStatusView>,
    id_next: u64,
}

impl Default for Uploads {
    fn default() -> Self {
        Self {
            drag: None,
            running: None,
            notice: None,
            id_next: 1,
        }
    }
}

impl Uploads {
    #[must_use]
    pub const fn running(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub const fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Files started hovering over a tab `plan` describes; asks where its project's uploads land.
    pub fn begin_drag(&mut self, plan: &DropPlan) -> Option<UploadRequest> {
        let request = match plan {
            DropPlan::Upload(target) => Some(UploadDestinationRequest {
                project: target.project.id.clone(),
                host: target.host().cloned(),
            }),
            DropPlan::PasteOriginal { .. } | DropPlan::Refuse(_) => None,
        };
        self.drag = Some(Drag {
            files: None,
            destination: request.clone().map(|request| (request, None)),
        });
        request.map(UploadRequest::Destination)
    }

    pub const fn count_dragged(&mut self, files: usize) {
        if let Some(drag) = &mut self.drag {
            drag.files = Some(files);
        }
    }

    /// How many files hover, once the toolkit read them.
    #[must_use]
    pub fn dragged_files(&self) -> Option<usize> {
        self.drag.as_ref()?.files
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// Starts uploading `files` into `target`'s project; the status counts them from now on and
    /// names the host, or on this machine the project, from `catalog`.
    pub fn start(
        &mut self,
        target: UploadTarget,
        files: Vec<PathBuf>,
        catalog: Option<&TerminalCatalog>,
    ) -> UploadRequest {
        let id = self.allocate_id();
        let place = target.host().map_or_else(
            || catalog_project_name(catalog, &target.project.id),
            ToString::to_string,
        );
        let cancellation = UploadCancellation::default();
        let batch = UploadBatch {
            id,
            project: target.project.id.clone(),
            host: target.host().cloned(),
            files,
            cancellation: cancellation.clone(),
        };
        let status = UploadStatusView {
            id,
            state: UploadStatusState::Running { percent: 0 },
            text: format!("Uploading {} to {place}", file_count(batch.files.len())),
            detail: None,
        };
        self.notice = None;
        self.running = Some(RunningBatch {
            target,
            status,
            cancellation,
        });
        UploadRequest::Send(batch)
    }

    /// Stops the running batch when `tab`, the tab its files landed on, closed; the batch then
    /// finishes at once, reporting the files it stored and the rest as stopped.
    pub fn tab_closed(&self, tab: NativeTabId) {
        if let Some(batch) = self
            .running
            .as_ref()
            .filter(|batch| batch.target.tab == tab)
        {
            batch.cancellation.cancel();
        }
    }

    /// Shows why picked files were refused, over a running batch's progress until it fades.
    pub fn refuse(&mut self, refusal: &DropRefusal) {
        let id = self.allocate_id();
        self.notice = Some(UploadStatusView {
            id,
            state: UploadStatusState::Failed,
            text: refusal.title(),
            detail: Some(refusal.reason()),
        });
    }

    /// Applies the desktop's report; returns a finished batch for the shell to paste and then
    /// [`Self::report`].
    pub fn reply(&mut self, reply: UploadReply) -> Option<FinishedBatch> {
        match reply {
            UploadReply::Destination {
                request,
                destination,
            } => {
                if let Some(drag) = &mut self.drag
                    && let Some((asked, answer)) = &mut drag.destination
                    && *asked == request
                {
                    *answer = Some(destination);
                }
                None
            }
            UploadReply::Progress {
                id,
                done_bytes,
                total_bytes,
            } => {
                if let Some(batch) = self.running.as_mut().filter(|batch| batch.status.id == id) {
                    batch.status.state = UploadStatusState::Running {
                        percent: percent(done_bytes, total_bytes),
                    };
                }
                None
            }
            UploadReply::Finished { id, outcomes } => {
                let batch = self.running.take_if(|batch| batch.status.id == id)?;
                Some(FinishedBatch {
                    id,
                    target: batch.target,
                    outcomes,
                })
            }
        }
    }

    /// Shows how a finished batch went; `pasted` tells whether its tab received the stored paths,
    /// or why not.
    pub fn report(&mut self, batch: &FinishedBatch, pasted: Result<(), UnpastedTab>) {
        self.notice = Some(finished_status(batch, pasted));
    }

    /// The notice while one shows, or else the running batch's progress.
    #[must_use]
    pub const fn status(&self) -> Option<&UploadStatusView> {
        match (&self.notice, &self.running) {
            (Some(notice), _) => Some(notice),
            (None, Some(batch)) => Some(&batch.status),
            (None, None) => None,
        }
    }

    /// Lets a finished status go once it faded; a running batch's status stays.
    pub fn clear_status(&mut self, id: UploadBatchId) {
        self.notice.take_if(|notice| notice.id == id);
    }

    const fn allocate_id(&mut self) -> UploadBatchId {
        let id = UploadBatchId(self.id_next);
        self.id_next = self.id_next.wrapping_add(1);
        id
    }
}

fn catalog_project_name(catalog: Option<&TerminalCatalog>, project: &ProjectId) -> String {
    catalog
        .and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| &entry.project == project)
        })
        .map_or_else(
            || project.to_string(),
            |entry| entry.project_name.to_string(),
        )
}

#[cfg(test)]
mod tests;
