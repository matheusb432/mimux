use std::collections::HashMap;

use gtl_models::failure::ErrorMeta;
use gtl_wire::viewer::ViewerShell;

use super::{
    ViewerState, ViewerStateError,
    diff_view::{file_by_id, selected_lines},
    ensure_view_full_context::{self, ReservedFullContext},
    review_comments::{ReviewComparison, order_file_comments},
    shell::{self, ProjectViewerShellError},
    work::{self, ReservedCommitWork},
};
use crate::ports::{UserSettingsLoadError, UserSettingsReader};

pub struct GetViewerShellOk {
    pub shell: ViewerShell,
    pub commit_reload: Option<ReservedCommitWork>,
    pub full_context: Option<ReservedFullContext>,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum GetViewerShellError {
    #[error(transparent)]
    #[meta(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
    #[error(transparent)]
    #[meta(transparent)]
    Projection(#[from] ProjectViewerShellError),
    #[error(transparent)]
    #[meta(transparent)]
    CommitReload(#[from] work::ReserveCommitError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Reviews(#[from] anyhow::Error),
}

#[cqrsy::query]
pub fn execute(
    state: &ViewerState,
    settings: &impl UserSettingsReader,
    reviews: &(impl crate::ports::DiffReviewReader + crate::ports::ReviewCommentReader),
) -> Result<GetViewerShellOk, GetViewerShellError> {
    let settings = settings.load()?;
    let commit_reload = work::reserve_selected_commit_reload(state)?;
    let full_context = ensure_view_full_context::reserve(state, settings.viewer_render_options())?;
    let (mut shell, displayed) =
        state.inspect(|session| shell::project_with_displayed_view(session, &settings))??;
    if let gtl_wire::viewer::ViewerActiveState::Ready { view } = &mut shell.active {
        if let Some(displayed) = displayed {
            attach_review_comments(view, &displayed, reviews)?;
        }
        let references = view
            .files
            .iter()
            .filter_map(|file| file.review.as_ref().map(|review| review.reference.clone()))
            .collect::<Vec<_>>();
        let reviewed = reviews.reviewed_files(&references)?;
        for review in view
            .files
            .iter_mut()
            .filter_map(|file| file.review.as_mut())
        {
            review.reviewed = reviewed.contains(&review.reference);
        }
    }
    Ok(GetViewerShellOk {
        shell,
        commit_reload,
        full_context,
    })
}

fn attach_review_comments(
    view: &mut gtl_wire::viewer::ViewerActiveView,
    displayed: &shell::DisplayedView,
    comments: &impl crate::ports::ReviewCommentReader,
) -> anyhow::Result<()> {
    let Some(comparison) = ReviewComparison::for_recipe(&displayed.recipe) else {
        return Ok(());
    };
    let content = &displayed.view;
    let paths = content
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect::<Vec<_>>();
    let mut stored = HashMap::<_, Vec<_>>::new();
    for comment in comments.review_comments(&comparison, &paths)? {
        stored
            .entry(comment.path.clone())
            .or_default()
            .push(comment);
    }
    let layout = view.identity.render_options.layout;
    let density = view.identity.render_options.density;
    for summary in &mut view.files {
        let Some(file) = file_by_id(content, &summary.id) else {
            continue;
        };
        let Some(file_comments) = stored.remove(&file.path) else {
            continue;
        };
        summary.review_comments = order_file_comments(
            content,
            file,
            selected_lines(file, density),
            layout,
            file_comments,
        )
        .into_viewer_comments();
    }
    Ok(())
}
