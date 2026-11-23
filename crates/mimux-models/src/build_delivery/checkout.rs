use std::{fmt, path::PathBuf};

use thiserror::Error;

/// A full commit hash as Git reports it; it displays abbreviated.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommitId(String);

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("`{value}` is not a full commit hash")]
pub struct CommitIdError {
    value: String,
}

impl CommitId {
    pub fn try_new(value: String) -> Result<Self, CommitIdError> {
        let is_full_hash = matches!(value.len(), 40 | 64)
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_full_hash {
            return Err(CommitIdError { value });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CommitId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.0.get(..7).unwrap_or(&self.0))
    }
}

/// The branch a checkout has checked out, as Git names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckoutBranch(String);

impl CheckoutBranch {
    #[must_use]
    pub const fn new(name: String) -> Self {
        Self(name)
    }
}

impl fmt::Display for CheckoutBranch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A checkout's state as one box sees it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeliveryCheckout {
    pub root: PathBuf,
    pub head: CommitId,
    /// `None` when `HEAD` is detached.
    pub branch: Option<CheckoutBranch>,
    /// Tracked files differ from `HEAD`; untracked files do not count.
    pub has_changes: bool,
    /// The commit a delivery last installed from the checkout.
    pub installed: Option<CommitId>,
}

/// Whether this box's `HEAD` contains a commit another box reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Containment {
    Contained,
    /// This box lacks the commit, or it is not an ancestor of this box's `HEAD`.
    Newer,
}

/// Whether this box's `HEAD` contains another box's `HEAD` and its recorded build.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TargetContainment {
    pub head: Containment,
    pub installed: Option<Containment>,
}

/// Why another box keeps its build instead of fast-forwarding to this box's commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Divergence {
    SourceDetached,
    Detached,
    OtherBranch(CheckoutBranch),
    Changes,
    NewerCheckout,
    NewerInstall(CommitId),
}

impl fmt::Display for Divergence {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SourceDetached => formatter.write_str("this checkout's HEAD is detached"),
            Self::Detached => formatter.write_str("its checkout's HEAD is detached"),
            Self::OtherBranch(branch) => write!(formatter, "its checkout is on branch {branch}"),
            Self::Changes => formatter.write_str("its checkout has uncommitted changes"),
            Self::NewerCheckout => formatter.write_str("its checkout has commits this box lacks"),
            Self::NewerInstall(commit) => write!(
                formatter,
                "its installed build {commit} has commits this box lacks"
            ),
        }
    }
}

/// What another box does with this box's commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DeliveryPlan {
    AlreadyInstalled,
    FastForward,
    Keep(Divergence),
    /// `--force` installs this box's commit from a temporary worktree beside the checkout.
    InstallInWorktree(Divergence),
}

/// Decides what the `target` box does with the `source` box's commit: a box whose checkout or
/// recorded build has work the source lacks keeps its build unless `force`d.
#[must_use]
pub fn plan_delivery(
    source: &DeliveryCheckout,
    target: &DeliveryCheckout,
    containment: TargetContainment,
    force: bool,
) -> DeliveryPlan {
    if !force && target.installed.as_ref() == Some(&source.head) {
        return DeliveryPlan::AlreadyInstalled;
    }
    let divergence = match (&source.branch, &target.branch) {
        (None, _) => Some(Divergence::SourceDetached),
        (Some(_), None) => Some(Divergence::Detached),
        (Some(source_branch), Some(target_branch)) if source_branch != target_branch => {
            Some(Divergence::OtherBranch(target_branch.clone()))
        }
        _ if target.has_changes => Some(Divergence::Changes),
        _ if containment.head == Containment::Newer => Some(Divergence::NewerCheckout),
        _ => match (&target.installed, containment.installed) {
            (Some(installed), Some(Containment::Newer)) => {
                Some(Divergence::NewerInstall(installed.clone()))
            }
            _ => None,
        },
    };
    match (divergence, force) {
        (None, _) => DeliveryPlan::FastForward,
        (Some(divergence), true) => DeliveryPlan::InstallInWorktree(divergence),
        (Some(divergence), false) => DeliveryPlan::Keep(divergence),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        CheckoutBranch, CommitId, Containment, DeliveryCheckout, DeliveryPlan, Divergence,
        TargetContainment, plan_delivery,
    };

    const SOURCE_HEAD: &str = "1111111111111111111111111111111111111111";
    const OLDER: &str = "2222222222222222222222222222222222222222";
    const NEWER: &str = "3333333333333333333333333333333333333333";

    const CONTAINED: TargetContainment = TargetContainment {
        head: Containment::Contained,
        installed: None,
    };

    fn commit(hash: &str) -> CommitId {
        CommitId::try_new(hash.to_owned()).unwrap()
    }

    fn branch(name: &str) -> CheckoutBranch {
        CheckoutBranch::new(name.to_owned())
    }

    fn checkout(head: &str, branch_name: Option<&str>) -> DeliveryCheckout {
        DeliveryCheckout {
            root: PathBuf::from("/home/u/projects/acme"),
            head: commit(head),
            branch: branch_name.map(branch),
            has_changes: false,
            installed: None,
        }
    }

    #[test]
    fn a_box_behind_on_the_same_clean_branch_fast_forwards() {
        let source = checkout(SOURCE_HEAD, Some("main"));
        let mut target = checkout(OLDER, Some("main"));
        target.installed = Some(commit(OLDER));
        let containment = TargetContainment {
            installed: Some(Containment::Contained),
            ..CONTAINED
        };

        assert_eq!(
            plan_delivery(&source, &target, containment, false),
            DeliveryPlan::FastForward
        );
    }

    #[test]
    fn an_installed_source_commit_is_left_alone_unless_forced() {
        let source = checkout(SOURCE_HEAD, Some("main"));
        let mut target = checkout(SOURCE_HEAD, Some("main"));
        target.installed = Some(commit(SOURCE_HEAD));
        let containment = TargetContainment {
            installed: Some(Containment::Contained),
            ..CONTAINED
        };

        assert_eq!(
            plan_delivery(&source, &target, containment, false),
            DeliveryPlan::AlreadyInstalled
        );
        assert_eq!(
            plan_delivery(&source, &target, containment, true),
            DeliveryPlan::FastForward
        );
    }

    #[test]
    fn a_box_with_work_this_box_lacks_keeps_its_build_unless_forced() {
        let source = checkout(SOURCE_HEAD, Some("main"));
        let detached = checkout(OLDER, None);
        let other_branch = checkout(OLDER, Some("feature"));
        let mut changed = checkout(OLDER, Some("main"));
        changed.has_changes = true;
        let ahead = checkout(NEWER, Some("main"));
        let ahead_containment = TargetContainment {
            head: Containment::Newer,
            installed: None,
        };
        let mut newer_install = checkout(OLDER, Some("main"));
        newer_install.installed = Some(commit(NEWER));
        for (target, containment, divergence) in [
            (&detached, CONTAINED, Divergence::Detached),
            (
                &other_branch,
                CONTAINED,
                Divergence::OtherBranch(branch("feature")),
            ),
            (&changed, CONTAINED, Divergence::Changes),
            (&ahead, ahead_containment, Divergence::NewerCheckout),
            (
                &newer_install,
                TargetContainment {
                    installed: Some(Containment::Newer),
                    ..CONTAINED
                },
                Divergence::NewerInstall(commit(NEWER)),
            ),
        ] {
            assert_eq!(
                plan_delivery(&source, target, containment, false),
                DeliveryPlan::Keep(divergence.clone())
            );
            assert_eq!(
                plan_delivery(&source, target, containment, true),
                DeliveryPlan::InstallInWorktree(divergence)
            );
        }
    }

    #[test]
    fn a_detached_source_fast_forwards_no_other_box() {
        let source = checkout(SOURCE_HEAD, None);
        let target = checkout(OLDER, Some("main"));

        assert_eq!(
            plan_delivery(&source, &target, CONTAINED, false),
            DeliveryPlan::Keep(Divergence::SourceDetached)
        );
    }

    #[test]
    fn commit_ids_accept_only_full_lowercase_hashes() {
        assert_eq!(commit(SOURCE_HEAD).to_string(), "1111111");
        for invalid in ["", "abc1234", &"A".repeat(40), &"g".repeat(40)] {
            assert!(CommitId::try_new(invalid.to_owned()).is_err(), "{invalid}");
        }
        assert!(CommitId::try_new("a".repeat(64)).is_ok());
    }
}
