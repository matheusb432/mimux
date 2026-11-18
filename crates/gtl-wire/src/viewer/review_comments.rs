pub use gtl_models::diffs::{
    ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentId, ReviewCommentLines,
    ReviewCommentSide, ReviewCommentText,
};
use gtl_models::paths::AbsoluteFilePath;
use serde::{Deserialize, Serialize};

use super::{ViewerDiffFileId, ViewerViewIdentity};

/// A comment on one file of the shown comparison, placed in its identity's rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerReviewComment {
    pub id: ReviewCommentId,
    pub anchor: ReviewCommentAnchor,
    pub text: ReviewCommentText,
    pub placement: ViewerReviewCommentPlacement,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "placement", rename_all = "snake_case")]
pub enum ViewerReviewCommentPlacement {
    /// Written on the shown content. The thread follows `thread_row`; `covered_rows` is absent
    /// when the shown density omits every anchored line.
    Current {
        thread_row: u32,
        covered_rows: Option<ViewerRowSpan>,
    },
    /// Written on other content at this path; the excerpt keeps the rows it covered then.
    Outdated { excerpt: ReviewCommentExcerpt },
}

/// An inclusive, ascending run of row indices within one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ViewerRowSpanFields", into = "ViewerRowSpanFields")]
pub struct ViewerRowSpan {
    first: u32,
    last: u32,
}

#[derive(Serialize, Deserialize)]
struct ViewerRowSpanFields {
    first: u32,
    last: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewerRowSpanError;

impl std::fmt::Display for ViewerRowSpanError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a row span's last row precedes its first row")
    }
}

impl std::error::Error for ViewerRowSpanError {}

impl ViewerRowSpan {
    pub const fn try_new(first: u32, last: u32) -> Result<Self, ViewerRowSpanError> {
        if last < first {
            return Err(ViewerRowSpanError);
        }
        Ok(Self { first, last })
    }

    #[must_use]
    pub const fn first(self) -> u32 {
        self.first
    }

    #[must_use]
    pub const fn last(self) -> u32 {
        self.last
    }

    #[must_use]
    pub const fn contains(self, row: u32) -> bool {
        self.first <= row && row <= self.last
    }
}

impl TryFrom<ViewerRowSpanFields> for ViewerRowSpan {
    type Error = ViewerRowSpanError;

    fn try_from(fields: ViewerRowSpanFields) -> Result<Self, Self::Error> {
        Self::try_new(fields.first, fields.last)
    }
}

impl From<ViewerRowSpan> for ViewerRowSpanFields {
    fn from(span: ViewerRowSpan) -> Self {
        Self {
            first: span.first,
            last: span.last,
        }
    }
}

/// Comments on lines of one file in the identity's current content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateViewerReviewComment {
    pub identity: ViewerViewIdentity,
    pub file: ViewerDiffFileId,
    pub anchor: ReviewCommentAnchor,
    pub text: ReviewCommentText,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditViewerReviewComment {
    pub id: ReviewCommentId,
    pub text: ReviewCommentText,
}

/// Deletes a comment; deleting one that no longer exists succeeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteViewerReviewComment {
    pub id: ReviewCommentId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewerReviewExportFormat {
    /// Locations, diff excerpts, and comment text for an agent or a pull request.
    Markdown,
    /// The offline HTML document with comments beneath their lines.
    Artifact,
}

/// Exports every comment on the identity's files, whatever the viewer's file filters hide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportViewerReview {
    pub identity: ViewerViewIdentity,
    pub format: ViewerReviewExportFormat,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "format", content = "value", rename_all = "snake_case")]
pub enum ViewerReviewExport {
    Markdown(String),
    Artifact(AbsoluteFilePath),
}
