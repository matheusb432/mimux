use std::{collections::HashMap, path::Path};

use gtl_models::{
    failure::{ErrorMeta, Failure, ViewerFailure},
    settings::DiffFilesSort,
    viewer::{DiffDensity, DiffLayout},
};
use gtl_wire::viewer::{
    ViewerDiffLayout,
    review_comments::{ExportViewerReview, ViewerReviewExport, ViewerReviewExportFormat},
};

use super::{OrderedComments, ReviewComment, ReviewComparison, markdown, order_file_comments};
use crate::{
    diffs::{FileDiff, FullContextDiffState, View},
    ports::{
        ArtifactCurrentReviewComment, ArtifactFileReview, ArtifactReview, ArtifactReviewComment,
        ArtifactStore, Clock, HtmlRenderer, ReviewCommentReader, UserSettingsLoadError,
        UserSettingsReader,
    },
    viewer::{ViewerState, ViewerStateError, diff_view::selected_lines, shell},
};

const REVIEW_ARTIFACTS_MAX: usize = 64;

pub struct ExportViewerReviewPorts<'ports, Comments, Renderer, Artifacts, Time> {
    pub data_root: &'ports Path,
    pub comments: &'ports Comments,
    pub renderer: &'ports Renderer,
    pub artifacts: &'ports Artifacts,
    pub clock: &'ports Time,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ExportViewerReviewError {
    #[error(transparent)]
    #[meta(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
    #[error("the viewer identity changed")]
    #[meta(failure = Failure::Changed)]
    Changed,
    #[error("the diff source is still being prepared")]
    #[meta(failure = ViewerFailure::SourcePreparing)]
    Preparing,
    #[error("the tab's comparison cannot be encoded as a review key")]
    #[meta(private(Internal))]
    ComparisonUnavailable,
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub fn execute<Comments, Renderer, Artifacts, Time>(
    request: ExportViewerReview,
    state: &ViewerState,
    settings: &impl UserSettingsReader,
    ports: &ExportViewerReviewPorts<'_, Comments, Renderer, Artifacts, Time>,
) -> Result<ViewerReviewExport, ExportViewerReviewError>
where
    Comments: ReviewCommentReader,
    Renderer: HtmlRenderer,
    Artifacts: ArtifactStore,
    Time: Clock,
{
    let settings = settings.load()?;
    let options = settings.viewer_render_options();
    let (snapshot, recipe, comparison_name) = state
        .inspect(|session| {
            let current = session.active_content_identity()?;
            if !shell::identity_matches(request.identity, current, options) {
                return None;
            }
            let tab = session.tab(current.tab_id())?;
            let (recipe, comparison_name) = (tab.recipe.clone(), tab.comparison_name.clone());
            Some((session.active_content_snapshot()?, recipe, comparison_name))
        })?
        .ok_or(ExportViewerReviewError::Changed)?;
    let view = snapshot.view();
    if options.density() == DiffDensity::Full
        && matches!(view.full_context, FullContextDiffState::Deferred(_))
    {
        return Err(ExportViewerReviewError::Preparing);
    }
    let comparison = ReviewComparison::for_recipe(&recipe)
        .ok_or(ExportViewerReviewError::ComparisonUnavailable)?;
    let paths = view
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect::<Vec<_>>();
    let mut stored = HashMap::<_, Vec<ReviewComment>>::new();
    for comment in ports.comments.review_comments(&comparison, &paths)? {
        stored
            .entry(comment.path.clone())
            .or_default()
            .push(comment);
    }
    let density = request.identity.render_options.density;
    let ordered = view
        .files
        .iter()
        .map(|file| {
            order_file_comments(
                view,
                file,
                selected_lines(file, density),
                ViewerDiffLayout::Unified,
                stored.remove(&file.path).unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    match request.format {
        ViewerReviewExportFormat::Markdown => Ok(ViewerReviewExport::Markdown(markdown::render(
            &markdown::comparison_title(&crate::recipes::recipe_label::compared(
                &recipe,
                view,
                comparison_name.as_ref(),
            )),
            &markdown_files(view, &ordered, settings.diff_files_sort()),
        ))),
        ViewerReviewExportFormat::Artifact => {
            let html = ports.renderer.build_review_html(
                view,
                &artifact_review(ordered),
                options.with_layout(DiffLayout::Unified),
                settings.theme(),
                settings.language(),
            )?;
            let artifact = ports.artifacts.place_standalone(
                &crate::diffs::artifacts::review_root(ports.data_root),
                &ports.clock.now().map_err(anyhow::Error::from)?,
                &html,
                REVIEW_ARTIFACTS_MAX,
            )?;
            Ok(ViewerReviewExport::Artifact(artifact.path().clone()))
        }
    }
}

/// Files with comments in the viewer's document order.
fn markdown_files<'view>(
    view: &'view View,
    ordered: &'view [OrderedComments],
    sort: DiffFilesSort,
) -> Vec<markdown::MarkdownFile<'view>> {
    let mut files = view.files.iter().zip(ordered).collect::<Vec<_>>();
    if sort == DiffFilesSort::Changes {
        files.sort_by_key(|(file, _)| std::cmp::Reverse(changed_lines(file)));
    }
    files
        .into_iter()
        .filter(|(_, comments)| !comments.current.is_empty() || !comments.outdated.is_empty())
        .map(|(file, comments)| markdown::MarkdownFile {
            path: &file.path,
            current: comments
                .current
                .iter()
                .map(|(comment, _)| comment)
                .collect(),
            outdated: comments.outdated.iter().collect(),
        })
        .collect()
}

fn changed_lines(file: &FileDiff) -> gtl_models::diffs::DiffLineCount {
    file.added.saturating_add(file.removed)
}

fn artifact_review(ordered: Vec<OrderedComments>) -> ArtifactReview {
    let artifact_comment = |comment: ReviewComment| ArtifactReviewComment {
        anchor: comment.anchor,
        text: comment.text,
        excerpt: comment.excerpt,
    };
    ArtifactReview {
        files: ordered
            .into_iter()
            .map(|comments| ArtifactFileReview {
                current: comments
                    .current
                    .into_iter()
                    .map(|(comment, placement)| ArtifactCurrentReviewComment {
                        thread_row: placement.thread_row as usize,
                        comment: artifact_comment(comment),
                    })
                    .collect(),
                outdated: comments
                    .outdated
                    .into_iter()
                    .map(artifact_comment)
                    .collect(),
            })
            .collect(),
    }
}
