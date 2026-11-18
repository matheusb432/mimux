use gtl_models::failure::PushFailure;

use super::{PushError, PushPlan, ViewerPushGit, check_commit_in_branch};

#[cqrsy::command]
pub fn execute(plan: &PushPlan, git: &impl ViewerPushGit) -> Result<(), PushError> {
    let current = git.inspect_push(&plan.path)?;
    if current.branch != plan.repository.branch {
        return Err(PushFailure::CheckoutChanged {
            current: current.branch,
        }
        .into());
    }
    if current.remote != plan.repository.remote
        || current.destination != plan.repository.destination
        || current.url != plan.repository.url
    {
        return Err(PushFailure::DestinationChanged.into());
    }
    check_commit_in_branch(git, &plan.path, &plan.commit, &current)?;
    git.push_commit(plan)
}
