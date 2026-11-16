//! A batch's progress or result at the tab row's end, and the text a finished batch reports.

use super::{FileOutcome, UnpastedTab, UploadBatchId, UploadTarget};

/// A batch's progress or result at the tab row's end.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadStatusView {
    pub id: UploadBatchId,
    pub state: UploadStatusState,
    pub text: String,
    /// Each failure, or the stored paths no tab received, for the tooltip.
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UploadStatusState {
    Running {
        percent: u8,
    },
    Succeeded,
    /// Some file failed, or the paths reached no tab.
    Failed,
}

impl UploadStatusView {
    /// Whether the status waits for nothing more, so it may fade.
    #[must_use]
    pub const fn finished(&self) -> bool {
        !matches!(self.state, UploadStatusState::Running { .. })
    }
}

/// A batch the desktop finished, for the shell to paste.
#[derive(Debug)]
pub struct FinishedBatch {
    pub id: UploadBatchId,
    pub target: UploadTarget,
    pub outcomes: Vec<FileOutcome>,
}

impl FinishedBatch {
    /// The stored files' paths, in the batch's order.
    pub fn stored(&self) -> impl Iterator<Item = &str> {
        self.outcomes.iter().filter_map(|outcome| match outcome {
            FileOutcome::Stored(path) => Some(path.as_str()),
            FileOutcome::Failed { .. } => None,
        })
    }
}

pub(super) fn finished_status(
    batch: &FinishedBatch,
    pasted: Result<(), UnpastedTab>,
) -> UploadStatusView {
    let total = batch.outcomes.len();
    let stored: Vec<&str> = batch.stored().collect();
    let failures: Vec<(&str, &str)> = batch
        .outcomes
        .iter()
        .filter_map(|outcome| match outcome {
            FileOutcome::Failed { name, reason } => Some((name.as_str(), reason.as_str())),
            FileOutcome::Stored(_) => None,
        })
        .collect();
    let mut detail: Vec<String> = failures
        .iter()
        .map(|(name, reason)| format!("{name}: {reason}"))
        .collect();
    let session = batch.target.session.name();
    let text = if stored.is_empty() {
        match failures.as_slice() {
            [(name, _)] => format!("Could not upload {name}"),
            _ => format!("Could not upload {}", file_count(total)),
        }
    } else {
        let uploaded = if failures.is_empty() {
            format!("Uploaded {}", file_count(total))
        } else {
            format!("Uploaded {} of {total} files", stored.len())
        };
        let paths = if stored.len() == 1 {
            "its path was"
        } else {
            "their paths were"
        };
        let pasted_text = match pasted {
            Ok(()) if stored.len() == 1 => ", path pasted".to_owned(),
            Ok(()) => ", paths pasted".to_owned(),
            Err(unpasted) => {
                detail.push(format!("Stored at:\n{}", stored.join("\n")));
                match unpasted {
                    UnpastedTab::Closed => format!("; {session} closed before {paths} pasted"),
                    UnpastedTab::Stopped => format!("; {session} stopped, so {paths} not pasted"),
                    UnpastedTab::Reconnecting => {
                        format!("; {session} is reconnecting, so {paths} not pasted")
                    }
                }
            }
        };
        let failed = match failures.as_slice() {
            [] => String::new(),
            [(name, _)] => format!("; {name} failed"),
            many => format!("; {} failed", many.len()),
        };
        format!("{uploaded}{pasted_text}{failed}")
    };
    UploadStatusView {
        id: batch.id,
        state: if failures.is_empty() && pasted.is_ok() {
            UploadStatusState::Succeeded
        } else {
            UploadStatusState::Failed
        },
        text,
        detail: (!detail.is_empty()).then(|| detail.join("\n")),
    }
}

pub(super) fn file_count(files: usize) -> String {
    if files == 1 {
        "1 file".to_owned()
    } else {
        format!("{files} files")
    }
}

/// The share of `total_bytes` done, rounded down, so 100 means every byte.
pub(super) fn percent(done_bytes: u64, total_bytes: u64) -> u8 {
    if total_bytes == 0 {
        return 0;
    }
    let share = u128::from(done_bytes.min(total_bytes)) * 100 / u128::from(total_bytes);
    u8::try_from(share).unwrap_or(100)
}
