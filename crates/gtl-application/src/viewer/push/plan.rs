use gtl_models::{diffs::CommitId, failure::PushFailure, git::GitHead, paths::RepositoryRoot};
use gtl_wire::viewer::push::CreateViewerPush;

use super::{PushError, PushPlan, ViewerPushGit, check_commit_in_branch};
use crate::{
    ports::UserSettingsReader,
    viewer::{ViewerState, source},
};

struct PushSelection {
    path: RepositoryRoot,
    commit: Option<CommitId>,
    head: Option<GitHead>,
}

pub(super) fn prepare(
    request: &CreateViewerPush,
    viewer: &ViewerState,
    settings: &impl UserSettingsReader,
    git: &impl ViewerPushGit,
) -> Result<PushPlan, PushError> {
    let PushSelection { path, commit, head } = select(request, viewer, settings)?;
    let repository = git.inspect_push(&path)?;
    if head.is_some_and(|head| head.branch() != Some(&repository.branch)) {
        return Err(PushFailure::CheckoutChanged {
            current: repository.branch,
        }
        .into());
    }
    let commit = commit.unwrap_or_else(|| repository.head.clone());
    check_commit_in_branch(git, &path, &commit, &repository)?;
    let count = git.count_commits(&path, &repository.upstream, &commit)?;
    if count == 0 {
        return Err(PushFailure::NothingToPush.into());
    }
    Ok(PushPlan {
        path,
        project: None,
        no_confirmation: false,
        repository,
        commit,
        count,
        uncommitted_paths: gtl_models::repository::PathCount::default(),
    })
}

fn select(
    request: &CreateViewerPush,
    viewer: &ViewerState,
    settings: &impl UserSettingsReader,
) -> Result<PushSelection, PushError> {
    Ok(match request {
        CreateViewerPush::Project { path } | CreateViewerPush::TerminalProject { path } => {
            PushSelection {
                path: path.clone(),
                commit: None,
                head: None,
            }
        }
        CreateViewerPush::View { identity } => {
            let snapshot = source::current(*identity, viewer, settings)?;
            let view = snapshot.view();
            let commit = view
                .commits
                .first()
                .ok_or(PushFailure::NothingToPush)?
                .id
                .clone();
            let origin = view.origin.repository().ok_or(PushFailure::NothingToPush)?;
            PushSelection {
                path: origin.root.clone(),
                commit: Some(commit),
                head: Some(origin.branch.clone()),
            }
        }
        CreateViewerPush::Terminal { checkout, commit } => PushSelection {
            path: checkout.repository.clone(),
            commit: Some(commit.clone()),
            head: Some(GitHead::Branch(checkout.branch.clone())),
        },
    })
}
