use std::{future::Future, sync::Arc};

use pwf_models::{project::Project, settings::TaskSearchBackend};
use pwf_search::SearchDocument;

use super::task_vault::TaskSummaryRecord;
use crate::task::task_projection;

pub struct TaskSearchRecord {
    pub(crate) summary: TaskSummaryRecord,
    pub(crate) document: Arc<SearchDocument>,
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct TaskSearchRecordError(#[from] task_projection::TaskProjectionError);

impl TaskSearchRecord {
    /// Validates stored metadata and prepares the same heading used in task projections.
    ///
    /// # Errors
    /// Returns an error for an invalid stored title, effort, or priority.
    pub fn try_new(
        mut summary: TaskSummaryRecord,
        body: &str,
    ) -> Result<Self, TaskSearchRecordError> {
        let heading = task_projection::task_heading(&summary.id, &summary.title)?;
        task_projection::task_effort(&summary.id, summary.effort.as_deref())?;
        task_projection::task_priority(&summary.id, summary.priority.as_deref())?;
        if !summary.title.trim().is_empty() {
            summary.title = heading.to_string();
        }
        let document = SearchDocument::new(
            summary.id.as_ref(),
            &summary.title,
            body,
            summary.created_at.map(|timestamp| timestamp.to_string()),
        );
        Ok(Self {
            summary,
            document: Arc::new(document),
        })
    }

    #[must_use]
    pub fn summary(&self) -> &TaskSummaryRecord {
        &self.summary
    }

    /// Allocation capacity retained by the record, excluding allocator bookkeeping.
    #[must_use]
    pub fn allocated_bytes(&self) -> usize {
        let summary = &self.summary;
        summary.id.as_ref().len()
            + summary.locator.as_path().as_os_str().len()
            + summary.title.capacity()
            + summary.tags.as_ref().map_or(0, |tags| tags.as_ref().len())
            + summary.effort.as_ref().map_or(0, String::capacity)
            + summary.priority.as_ref().map_or(0, String::capacity)
            + self.document.allocated_bytes()
            + size_of::<SearchDocument>()
            + 2 * size_of::<usize>()
    }
}

pub trait TaskSearchReader: Send + Sync + 'static {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Reconciles current file membership and revisions before returning prepared text.
    fn read_search_records(
        &self,
        project: &Project,
    ) -> Result<Vec<Arc<TaskSearchRecord>>, Self::Error>;
}

pub trait TaskSearchRanker: Send + Sync + 'static {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Returns semantically relevant candidate IDs in order, up to the limit.
    /// An empty success adds no semantic matches; the caller retains heading matches separately.
    /// Errors leave the caller's local ranking available as a fallback.
    fn rank(
        &self,
        backend: &TaskSearchBackend,
        query: &str,
        candidates: &[(&str, &str)],
        limit: usize,
    ) -> impl Future<Output = Result<Vec<String>, Self::Error>> + Send;
}
