//! Pushing a project's branch, or every branch Push all covers, to GitHub through the git
//! module, and what each push did.

use std::{collections::BTreeSet, time::Duration};

use gtl_models::projects::catalogue::ProjectId;
use gtl_wire::v1;
use mimux_client::MimuxClient;
use tonic::Status;

/// A push waits on GitHub, as `gtl push` does.
const PUSH_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PushOutcome {
    Pushed,
    /// Push all's dry run would push it.
    WouldPush,
    UpToDate,
    Skipped,
    Warned,
    Failed,
}

impl PushOutcome {
    /// Whether GitHub has the branch as the checkout does after this push.
    pub(crate) fn left_github_matching(self) -> bool {
        matches!(self, Self::Pushed | Self::UpToDate)
    }

    fn from_wire(status: i32) -> Self {
        match v1::RepositorySyncStatus::try_from(status) {
            Ok(v1::RepositorySyncStatus::Pushed) => Self::Pushed,
            Ok(v1::RepositorySyncStatus::WouldPush) => Self::WouldPush,
            Ok(v1::RepositorySyncStatus::UpToDate) => Self::UpToDate,
            Ok(v1::RepositorySyncStatus::Skip) => Self::Skipped,
            Ok(v1::RepositorySyncStatus::Warning) => Self::Warned,
            _ => Self::Failed,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PushResult {
    pub(crate) project: String,
    pub(crate) branch: Option<String>,
    pub(crate) outcome: PushOutcome,
    /// Git's or the module's words for it.
    pub(crate) detail: String,
}

impl PushResult {
    fn from_wire(result: v1::RepositorySyncResult) -> Self {
        Self {
            outcome: PushOutcome::from_wire(result.status),
            project: result.project_name,
            branch: result.branch,
            detail: result.detail,
        }
    }

    /// Such as `mimux main`.
    pub(crate) fn subject(&self) -> String {
        match &self.branch {
            Some(branch) => format!("{} {branch}", self.project),
            None => self.project.clone(),
        }
    }
}

/// What Push all did, or would do in its dry run: each project's result, and the projects
/// push-all exclusions leave out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct PushAllResults {
    pub(crate) results: Vec<PushResult>,
    pub(crate) excluded: Vec<String>,
}

impl PushAllResults {
    /// The branches the dry run would push.
    pub(crate) fn planned(&self) -> Vec<String> {
        self.results
            .iter()
            .filter(|result| result.outcome == PushOutcome::WouldPush)
            .map(PushResult::subject)
            .collect()
    }

    /// The projects, by name, whose branch GitHub has as the checkout does after the push.
    pub(crate) fn left_github_matching(&self) -> BTreeSet<&str> {
        self.results
            .iter()
            .filter(|result| result.outcome.left_github_matching())
            .map(|result| result.project.as_str())
            .collect()
    }

    pub(crate) fn pushed(&self) -> usize {
        self.results
            .iter()
            .filter(|result| result.outcome == PushOutcome::Pushed)
            .count()
    }

    /// Each push that failed or warned, as `project: detail`.
    pub(crate) fn failures(&self) -> Vec<String> {
        self.results
            .iter()
            .filter(|result| matches!(result.outcome, PushOutcome::Failed | PushOutcome::Warned))
            .map(|result| format!("{}: {}", result.project, result.detail))
            .collect()
    }
}

fn push_request<T>(message: T) -> tonic::Request<T> {
    let mut request = tonic::Request::new(message);
    request.set_timeout(PUSH_TIMEOUT);
    request
}

/// Pushes `project`'s checked-out branch to GitHub without forcing.
pub(crate) async fn push_branch(
    client: &MimuxClient,
    project: &ProjectId,
) -> Result<PushResult, Status> {
    let result = client
        .git_projects()
        .push_project_branch(push_request(v1::PushProjectBranchRequest {
            project_id: project.to_string(),
        }))
        .await?
        .into_inner()
        .result
        .ok_or_else(|| Status::data_loss("the git module sent no push result"))?;
    Ok(PushResult::from_wire(result))
}

/// Pushes, or with `dry_run` plans, every branch of the default scope that push-all exclusions
/// leave in, as `gtl push` does.
pub(crate) async fn push_all(
    client: &MimuxClient,
    dry_run: bool,
) -> Result<PushAllResults, Status> {
    let response = client
        .git_projects()
        .push_project_repositories(push_request(v1::PushProjectRepositoriesRequest {
            dry_run,
            scope_filter: v1::ProjectScopeFilter::DefaultScope.into(),
        }))
        .await?
        .into_inner();
    Ok(PushAllResults {
        results: response
            .selected
            .into_iter()
            .map(PushResult::from_wire)
            .collect(),
        excluded: response.excluded_project_names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(project: &str, outcome: PushOutcome, detail: &str) -> PushResult {
        PushResult {
            project: project.to_owned(),
            branch: Some("main".to_owned()),
            outcome,
            detail: detail.to_owned(),
        }
    }

    #[test]
    fn push_all_lists_what_it_would_push_and_what_failed() {
        let results = PushAllResults {
            results: vec![
                result("ab", PushOutcome::WouldPush, ""),
                result("cd", PushOutcome::UpToDate, ""),
                result("ef", PushOutcome::Pushed, ""),
                result("gh", PushOutcome::Failed, "rejected"),
            ],
            excluded: vec!["ij".to_owned()],
        };

        assert_eq!(results.planned(), ["ab main"]);
        assert_eq!(results.pushed(), 1);
        assert_eq!(results.failures(), ["gh: rejected"]);
        assert_eq!(results.left_github_matching(), BTreeSet::from(["cd", "ef"]));
    }
}
