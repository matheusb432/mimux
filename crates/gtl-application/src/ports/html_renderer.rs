use gtl_models::{
    diffs::{ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentText},
    settings::ViewerLanguage,
    viewer::{RenderOptions, Theme},
};

use crate::diffs::View;

/// Renders a diff [`View`] to a self-contained HTML document.
pub trait HtmlRenderer: Clone + Send + Sync + 'static {
    /// The complete `file://`-ready HTML for `view`.
    fn build_html(
        &self,
        view: &View,
        options: RenderOptions,
        theme: Option<Theme>,
        language: ViewerLanguage,
    ) -> anyhow::Result<String>;

    /// Renders several views in one document with a linked section per repository.
    fn build_tabbed_html(
        &self,
        title: &str,
        views: &[View],
        options: RenderOptions,
        theme: Option<Theme>,
        language: ViewerLanguage,
    ) -> anyhow::Result<String>;

    /// Renders `view` like [`Self::build_html`] with `review`'s comments in its files.
    fn build_review_html(
        &self,
        view: &View,
        review: &ArtifactReview,
        options: RenderOptions,
        theme: Option<Theme>,
        language: ViewerLanguage,
    ) -> anyhow::Result<String>;
}

/// Review comments for an artifact, indexed like the view's files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactReview {
    pub files: Vec<ArtifactFileReview>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactFileReview {
    /// Comments on the rendered content, in thread order.
    pub current: Vec<ArtifactCurrentReviewComment>,
    /// Comments written on other content at this path, shown beneath the file header.
    pub outdated: Vec<ArtifactReviewComment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactCurrentReviewComment {
    /// The unified row, among the rendered density's rows, that the thread follows.
    pub thread_row: usize,
    pub comment: ArtifactReviewComment,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactReviewComment {
    pub anchor: ReviewCommentAnchor,
    pub text: ReviewCommentText,
    pub excerpt: ReviewCommentExcerpt,
}
