//! What a projects dashboard row shows of a managed project and its last Git status.

use gtl_models::{
    projects::catalogue::{ProjectId, ProjectStatus},
    repository::status::{
        RepositoryStatus, StatusChanges, StatusClass, StatusHead, StatusUpstream,
    },
};
use gtl_wire::viewer::projects::{
    ViewerProject, ViewerProjectBranchComparison, ViewerProjectStatus,
};

/// The last Git status the dashboard read for a project. A stale record keeps the last value it
/// read, which the row still shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectStatusRecord {
    pub value: Option<ViewerProjectStatus>,
    pub stale: bool,
}

/// How a row's status dot reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectReview {
    Loading,
    /// Uncommitted changes or commits to push.
    Pending,
    Clean,
    Warning,
    /// The repository is gone from its path.
    Absent,
    /// The last status read failed; the row shows the read before it.
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts a row shows"
)]
pub struct ProjectRow {
    pub id: ProjectId,
    pub name: String,
    pub path: String,
    pub paused: bool,
    pub favorite: bool,
    pub review: ProjectReview,
    /// The status dot's tooltip.
    pub review_text: String,
    pub branch: Option<String>,
    /// Commits to push, or ahead of the comparison branch.
    pub ahead_count: u64,
    pub ahead_text: Option<String>,
    pub changes_text: Option<String>,
    pub tracked_count: u64,
    pub untracked_count: u64,
    pub warning: Option<String>,
    pub can_open: bool,
    pub can_push: bool,
}

const LOADING: &str = "Loading Git status";
const STALE: &str = "Git status is stale. Last successful values are shown. Retry Git status.";

impl ProjectRow {
    #[must_use]
    pub fn new(project: &ViewerProject, record: Option<&ProjectStatusRecord>) -> Self {
        let mut row = Self {
            id: project.id.clone(),
            name: project.name.to_string(),
            path: project.path.to_string(),
            paused: project.status == ProjectStatus::Paused,
            favorite: project.favorite,
            review: ProjectReview::Loading,
            review_text: LOADING.to_owned(),
            branch: None,
            ahead_count: 0,
            ahead_text: None,
            changes_text: None,
            tracked_count: 0,
            untracked_count: 0,
            warning: None,
            can_open: false,
            can_push: false,
        };
        let stale = record.is_some_and(|record| record.stale);
        let Some(status) = record.and_then(|record| record.value.as_ref()) else {
            if stale {
                row.review = ProjectReview::Stale;
                "Git status unavailable".clone_into(&mut row.review_text);
                row.warning = Some(row.review_text.clone());
            }
            return row;
        };
        row.apply_status(status, stale);
        row
    }

    fn apply_status(&mut self, status: &ViewerProjectStatus, stale: bool) {
        let class = status.review_class();
        self.review = if stale {
            ProjectReview::Stale
        } else {
            match class {
                StatusClass::Absent => ProjectReview::Absent,
                StatusClass::Clean => ProjectReview::Clean,
                StatusClass::Pending => ProjectReview::Pending,
                StatusClass::Warn => ProjectReview::Warning,
            }
        };
        self.can_open = matches!(
            status.status,
            RepositoryStatus::Present {
                changes: StatusChanges::Clean | StatusChanges::Changed { .. },
                ..
            }
        );
        let upstream_ahead = match &status.status {
            RepositoryStatus::Present {
                head:
                    StatusHead::Branch {
                        upstream: StatusUpstream::Tracking { ahead, .. },
                        ..
                    },
                ..
            } => Some(ahead.into_inner()),
            _ => None,
        };
        self.can_push = !stale
            && status.branch_comparison == ViewerProjectBranchComparison::Upstream
            && upstream_ahead.is_some_and(|ahead| ahead > 0);
        self.apply_presence(&status.status);
        self.apply_comparison(status);
        self.review_text = match self.review {
            ProjectReview::Pending => "Changes to review".to_owned(),
            ProjectReview::Clean => "Up to date".to_owned(),
            ProjectReview::Warning if self.can_open && self.ahead_text.is_none() => {
                "Comparison unavailable".to_owned()
            }
            ProjectReview::Warning => "Status unavailable".to_owned(),
            ProjectReview::Absent => "Repository not found".to_owned(),
            ProjectReview::Stale => STALE.to_owned(),
            ProjectReview::Loading => LOADING.to_owned(),
        };
        if stale {
            self.warning = Some(STALE.to_owned());
        }
    }

    fn apply_presence(&mut self, status: &RepositoryStatus) {
        let RepositoryStatus::Present { head, changes } = status else {
            self.warning = Some("Repository not found".to_owned());
            return;
        };
        self.apply_head(head);
        let (tracked, untracked) = changes.counts();
        self.tracked_count = tracked.value();
        self.untracked_count = untracked.value();
        self.changes_text = Some(match changes {
            StatusChanges::Clean => "Working tree clean".to_owned(),
            StatusChanges::Changed { .. } => format!("!{} ?{}", tracked.value(), untracked.value()),
            StatusChanges::Unavailable => {
                let text = "Working-tree status unavailable".to_owned();
                self.warning.get_or_insert_with(|| text.clone());
                text
            }
        });
    }

    fn apply_head(&mut self, head: &StatusHead) {
        match head {
            StatusHead::Branch { name, upstream } => {
                self.branch = Some(name.to_string());
                if let StatusUpstream::Tracking { ahead, .. } = upstream {
                    self.ahead_count = ahead.into_inner();
                    self.ahead_text = Some(unpushed_text(self.ahead_count));
                }
            }
            StatusHead::Detached => self.branch = Some("Detached HEAD".to_owned()),
            StatusHead::Unavailable => {
                self.warning = Some("Branch status unavailable".to_owned());
            }
        }
    }

    fn apply_comparison(&mut self, status: &ViewerProjectStatus) {
        match &status.branch_comparison {
            ViewerProjectBranchComparison::Branch {
                commits_ahead,
                compared_with: base,
            } => {
                self.ahead_count = commits_ahead.into_inner();
                self.ahead_text = Some(match self.ahead_count {
                    0 => format!("Nothing ahead of {base}"),
                    1 => format!("1 commit ahead of {base}"),
                    count => format!("{count} commits ahead of {base}"),
                });
            }
            ViewerProjectBranchComparison::Unavailable { failure } => {
                self.warning = Some(failure.to_string());
            }
            ViewerProjectBranchComparison::Upstream => {
                let without_upstream = matches!(
                    &status.status,
                    RepositoryStatus::Present {
                        head: StatusHead::Detached
                            | StatusHead::Branch {
                                upstream: StatusUpstream::Missing,
                                ..
                            },
                        ..
                    }
                );
                if without_upstream {
                    self.warning = Some("No upstream configured".to_owned());
                }
            }
        }
    }

    /// The Changes column's tooltip: a warning when there is one, else the ahead and change counts.
    #[must_use]
    pub fn changes_tooltip(&self) -> String {
        if let Some(warning) = &self.warning {
            return warning.clone();
        }
        [self.ahead_text.as_deref(), self.changes_text.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ")
    }
}

fn unpushed_text(count: u64) -> String {
    match count {
        0 => "Nothing to push".to_owned(),
        1 => "1 unpushed commit".to_owned(),
        count => format!("{count} unpushed commits"),
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::{BranchName, CommitCount, GitRefName},
        projects::comparison::ComparisonBranch,
        repository::PathCount,
    };

    use super::*;

    fn project() -> ViewerProject {
        ViewerProject {
            id: ProjectId::try_new("EX".to_owned()).unwrap(),
            path: gtl_models::paths::RepositoryRoot::try_new("/work/example".into()).unwrap(),
            name: gtl_models::paths::ProjectName::try_new("example".to_owned()).unwrap(),
            comparison_branch: ComparisonBranch::try_new("main".to_owned()).unwrap(),
            status: ProjectStatus::Active,
            favorite: false,
        }
    }

    fn status(
        upstream: StatusUpstream,
        changes: StatusChanges,
        comparison: ViewerProjectBranchComparison,
    ) -> ViewerProjectStatus {
        ViewerProjectStatus {
            project_id: ProjectId::try_new("EX".to_owned()).unwrap(),
            status: RepositoryStatus::Present {
                head: StatusHead::Branch {
                    name: BranchName::try_new("feature".to_owned()).unwrap(),
                    upstream,
                },
                changes,
            },
            comparison_branch: ComparisonBranch::try_new("main".to_owned()).unwrap(),
            branch_comparison: comparison,
        }
    }

    fn tracking(ahead: u64) -> StatusUpstream {
        StatusUpstream::Tracking {
            reference: GitRefName::try_new("refs/remotes/origin/feature".to_owned()).unwrap(),
            ahead: CommitCount::new(ahead),
        }
    }

    fn record(status: ViewerProjectStatus, stale: bool) -> ProjectStatusRecord {
        ProjectStatusRecord {
            value: Some(status),
            stale,
        }
    }

    #[test]
    fn a_row_without_a_status_read_is_loading_and_cannot_open_or_push() {
        let row = ProjectRow::new(&project(), None);

        assert_eq!(row.review, ProjectReview::Loading);
        assert_eq!(row.review_text, "Loading Git status");
        assert!(!row.can_open && !row.can_push);
    }

    #[test]
    fn unpushed_commits_on_a_tracked_branch_can_be_pushed() {
        let status = status(
            tracking(3),
            StatusChanges::from_counts(PathCount::new(2), PathCount::new(1)),
            ViewerProjectBranchComparison::Upstream,
        );

        let row = ProjectRow::new(&project(), Some(&record(status, false)));

        assert_eq!(row.review, ProjectReview::Pending);
        assert_eq!(row.branch.as_deref(), Some("feature"));
        assert_eq!(row.ahead_count, 3);
        assert_eq!(row.ahead_text.as_deref(), Some("3 unpushed commits"));
        assert_eq!(row.changes_text.as_deref(), Some("!2 ?1"));
        assert!(row.can_open && row.can_push);
        assert_eq!(row.changes_tooltip(), "3 unpushed commits; !2 ?1");
    }

    #[test]
    fn a_branch_comparison_counts_commits_ahead_and_is_never_pushable() {
        let status = status(
            StatusUpstream::Missing,
            StatusChanges::Clean,
            ViewerProjectBranchComparison::Branch {
                commits_ahead: CommitCount::new(1),
                compared_with: gtl_models::projects::comparison::ComparisonRef::RemoteTracking {
                    remote: gtl_models::git::RemoteName::origin(),
                    branch: gtl_models::git::BranchName::main(),
                },
            },
        );

        let row = ProjectRow::new(&project(), Some(&record(status, false)));

        assert_eq!(
            row.ahead_text.as_deref(),
            Some("1 commit ahead of origin/main")
        );
        assert_eq!(row.review, ProjectReview::Pending);
        assert!(!row.can_push);
        assert_eq!(row.warning, None);
    }

    #[test]
    fn a_stale_record_keeps_its_values_and_says_so() {
        let status = status(
            tracking(1),
            StatusChanges::Clean,
            ViewerProjectBranchComparison::Upstream,
        );

        let row = ProjectRow::new(&project(), Some(&record(status, true)));

        assert_eq!(row.review, ProjectReview::Stale);
        assert_eq!(row.ahead_count, 1);
        assert!(!row.can_push);
        assert!(
            row.warning
                .as_deref()
                .unwrap()
                .starts_with("Git status is stale")
        );
    }

    #[test]
    fn a_missing_upstream_warns() {
        let status = status(
            StatusUpstream::Missing,
            StatusChanges::Clean,
            ViewerProjectBranchComparison::Upstream,
        );

        let row = ProjectRow::new(&project(), Some(&record(status, false)));

        assert_eq!(row.review, ProjectReview::Warning);
        assert_eq!(row.warning.as_deref(), Some("No upstream configured"));
    }
}
