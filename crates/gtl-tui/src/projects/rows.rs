use gtl_models::{
    projects::catalogue::ProjectStatus,
    repository::status::{
        RepositoryStatus, StatusChanges, StatusClass, StatusHead, StatusUpstream,
    },
};
use gtl_wire::viewer::projects::{
    ViewerProject, ViewerProjectBranchComparison, ViewerProjectStatus,
};

/// The last status a query or the watch reported for one project.
#[derive(Debug, Default)]
pub(in crate::projects) struct StatusRecord {
    pub value: Option<ViewerProjectStatus>,
    /// The latest refresh failed, so `value` may be out of date.
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::projects) enum Tone {
    Loading,
    Stale,
    Clean,
    Pending,
    Warning,
    Absent,
}

impl Tone {
    pub const fn glyph(self) -> &'static str {
        match self {
            Self::Loading => "…",
            Self::Stale => "?",
            Self::Clean => "✓",
            Self::Pending => "●",
            Self::Warning => "!",
            Self::Absent => "✗",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::projects) struct ProjectRow {
    pub branch: String,
    pub ahead: String,
    pub changes: String,
    pub review: String,
    pub warning: String,
    pub can_open: bool,
    pub can_push: bool,
}

pub(in crate::projects) type DescribeFailure = fn(&anyhow::Error) -> String;

pub(in crate::projects) fn tone(record: Option<&StatusRecord>) -> Tone {
    let Some(record) = record else {
        return Tone::Loading;
    };
    if record.stale {
        return Tone::Stale;
    }
    record
        .value
        .as_ref()
        .map_or(Tone::Loading, |status| match status.review_class() {
            StatusClass::Pending => Tone::Pending,
            StatusClass::Clean => Tone::Clean,
            StatusClass::Warn => Tone::Warning,
            StatusClass::Absent => Tone::Absent,
        })
}

pub(in crate::projects) fn row(
    record: Option<&StatusRecord>,
    describe_failure: DescribeFailure,
) -> ProjectRow {
    let stale = record.is_some_and(|record| record.stale);
    let Some(status) = record.and_then(|record| record.value.as_ref()) else {
        let review = if stale {
            "Git status unavailable"
        } else {
            "Loading Git status…"
        };
        return ProjectRow {
            review: review.into(),
            ..ProjectRow::default()
        };
    };
    let mut row = ProjectRow {
        can_open: matches!(
            status.status,
            RepositoryStatus::Present {
                changes: StatusChanges::Clean | StatusChanges::Changed { .. },
                ..
            }
        ),
        can_push: !stale && unpushed_upstream_commits(status) > 0,
        ..ProjectRow::default()
    };
    describe_repository(&mut row, &status.status);
    describe_comparison(&mut row, status, describe_failure);
    row.review = if stale {
        "Git status is stale; refresh to retry".into()
    } else {
        review_text(status, row.can_open).into()
    };
    row
}

fn unpushed_upstream_commits(status: &ViewerProjectStatus) -> u64 {
    match (&status.status, &status.branch_comparison) {
        (
            RepositoryStatus::Present {
                head:
                    StatusHead::Branch {
                        upstream: StatusUpstream::Tracking { ahead, .. },
                        ..
                    },
                ..
            },
            ViewerProjectBranchComparison::Upstream,
        ) => ahead.into_inner(),
        _ => 0,
    }
}

fn review_text(status: &ViewerProjectStatus, can_open: bool) -> &'static str {
    let ahead_available = matches!(
        (&status.status, &status.branch_comparison),
        (_, ViewerProjectBranchComparison::Branch { .. })
            | (
                RepositoryStatus::Present {
                    head: StatusHead::Branch {
                        upstream: StatusUpstream::Tracking { .. },
                        ..
                    },
                    ..
                },
                ViewerProjectBranchComparison::Upstream,
            )
    );
    match status.review_class() {
        StatusClass::Pending => "Changes to review",
        StatusClass::Clean => "Up to date",
        StatusClass::Warn if can_open && !ahead_available => "Comparison unavailable",
        StatusClass::Warn => "Status unavailable",
        StatusClass::Absent => "Repository not found",
    }
}

fn describe_repository(row: &mut ProjectRow, status: &RepositoryStatus) {
    let RepositoryStatus::Present { head, changes } = status else {
        row.warning = "Repository not found".into();
        return;
    };
    match head {
        StatusHead::Branch { name, upstream } => {
            row.branch = name.to_string();
            if let StatusUpstream::Tracking { ahead, .. } = upstream {
                row.ahead = match ahead.into_inner() {
                    0 => "Nothing to push".into(),
                    1 => "1 unpushed commit".into(),
                    count => format!("{count} unpushed commits"),
                };
            }
        }
        StatusHead::Detached => row.branch = "Detached HEAD".into(),
        StatusHead::Unavailable => row.warning = "Branch status unavailable".into(),
    }
    row.changes = match changes {
        StatusChanges::Clean => "Working tree clean".into(),
        StatusChanges::Changed { tracked, untracked } => format!("!{tracked} ?{untracked}"),
        StatusChanges::Unavailable => {
            if row.warning.is_empty() {
                row.warning = "Working-tree status unavailable".into();
            }
            "Working tree unknown".into()
        }
    };
}

fn describe_comparison(
    row: &mut ProjectRow,
    status: &ViewerProjectStatus,
    describe_failure: DescribeFailure,
) {
    match &status.branch_comparison {
        ViewerProjectBranchComparison::Branch {
            commits_ahead,
            compared_with: base,
        } => {
            row.ahead = match commits_ahead.into_inner() {
                0 => format!("Nothing ahead of {base}"),
                1 => format!("1 commit ahead of {base}"),
                count => format!("{count} commits ahead of {base}"),
            };
        }
        ViewerProjectBranchComparison::Unavailable { failure } => {
            row.warning = describe_failure(&anyhow::Error::new(
                gtl_client::ViewerClientError::Failed(failure.clone()),
            ));
        }
        ViewerProjectBranchComparison::Upstream => {
            if row.warning.is_empty()
                && matches!(
                    status.status,
                    RepositoryStatus::Present {
                        head: StatusHead::Branch {
                            upstream: StatusUpstream::Missing,
                            ..
                        } | StatusHead::Detached,
                        ..
                    }
                )
            {
                row.warning = "No upstream configured".into();
            }
        }
    }
}

pub(in crate::projects) const fn is_paused(project: &ViewerProject) -> bool {
    matches!(project.status, ProjectStatus::Paused)
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::CommitCount,
        projects::catalogue::ProjectId,
        repository::{
            PathCount,
            status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
        },
    };
    use gtl_wire::viewer::projects::{ViewerProjectBranchComparison, ViewerProjectStatus};

    use super::*;

    fn describe(_: &anyhow::Error) -> String {
        "described".into()
    }

    fn status(
        upstream: StatusUpstream,
        changes: StatusChanges,
        comparison: ViewerProjectBranchComparison,
    ) -> StatusRecord {
        StatusRecord {
            value: Some(ViewerProjectStatus {
                project_id: ProjectId::try_new("EXMP".to_owned()).unwrap(),
                status: RepositoryStatus::Present {
                    head: StatusHead::Branch {
                        name: "feature".to_owned().try_into().unwrap(),
                        upstream,
                    },
                    changes,
                },
                comparison_branch: "main".to_owned().try_into().unwrap(),
                branch_comparison: comparison,
            }),
            stale: false,
        }
    }

    fn tracking(ahead: u64) -> StatusUpstream {
        StatusUpstream::Tracking {
            reference: "refs/remotes/origin/feature".parse().unwrap(),
            ahead: CommitCount::new(ahead),
        }
    }

    #[test]
    fn upstream_commits_are_pushable_and_described_like_the_viewer() {
        let record = status(
            tracking(2),
            StatusChanges::from_counts(PathCount::new(3), PathCount::new(1)),
            ViewerProjectBranchComparison::Upstream,
        );
        assert_eq!(tone(Some(&record)), Tone::Pending);
        assert_eq!(
            row(Some(&record), describe),
            ProjectRow {
                branch: "feature".into(),
                ahead: "2 unpushed commits".into(),
                changes: "!3 ?1".into(),
                review: "Changes to review".into(),
                warning: String::new(),
                can_open: true,
                can_push: true,
            }
        );
    }

    #[test]
    fn branch_comparisons_and_stale_or_missing_statuses_cannot_push() {
        let branch = status(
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
        let described = row(Some(&branch), describe);
        assert_eq!(described.ahead, "1 commit ahead of origin/main");
        assert!(described.can_open && !described.can_push);

        let mut stale = status(
            tracking(4),
            StatusChanges::Clean,
            ViewerProjectBranchComparison::Upstream,
        );
        stale.stale = true;
        assert_eq!(tone(Some(&stale)), Tone::Stale);
        assert!(!row(Some(&stale), describe).can_push);

        let missing = status(
            StatusUpstream::Missing,
            StatusChanges::Clean,
            ViewerProjectBranchComparison::Upstream,
        );
        assert_eq!(
            row(Some(&missing), describe).warning,
            "No upstream configured"
        );
        assert_eq!(tone(None), Tone::Loading);
        assert_eq!(row(None, describe).review, "Loading Git status…");
    }
}
