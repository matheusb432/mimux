//! The modules' feeds the browser follows: the git module's branch state and the tasks module's
//! task changes, each sent in its module's own message.

use mimux_wire::pb;
use tonic::Status;

use super::Updates;
use crate::state::AppState;

pub(super) fn git_branches(
    state: &AppState,
) -> Result<Updates<gtl_wire::v1::WatchProjectBranchesResponse>, Status> {
    let watches = state
        .git
        .branch_watches()
        .ok_or_else(|| Status::unavailable("the git module did not start on this computer"))?;
    Ok(Box::pin(watches.watch(
        gtl_models::projects::scope::ProjectScopeFilter::DefaultScope,
    )?))
}

pub(super) async fn task_changes(
    state: &AppState,
    request: pb::WatchTaskChangesStreamRequest,
) -> Result<Updates<pwf_wire::pb::WatchTaskChangesResponse>, Status> {
    let module = state
        .tasks
        .get()
        .ok_or_else(|| Status::unavailable("the tasks module did not start on this computer"))?;
    module.watch_task_changes(request.after_seq).await
}
