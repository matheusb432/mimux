use nutype::nutype;
use serde::{Deserialize, Serialize};

use crate::git::{BranchName, GitRevision, RemoteName};

#[nutype(
    validate(predicate = valid_comparison_branch),
    default = "main".to_owned(),
    derive(Debug, Clone, Default, PartialEq, Eq, AsRef, Display, TryFrom, Serialize, Deserialize)
)]
pub struct ComparisonBranch(String);

fn valid_comparison_branch(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 1024
        && !matches!(value, "HEAD" | "@")
        && !value.starts_with('-')
        && !value.starts_with("refs/")
        && !value.ends_with('.')
        && !value.contains(['\\', '~', '^', ':', '?', '*', '['])
        && !value.contains("..")
        && !value.contains("@{")
        && !value.bytes().any(|byte| byte <= b' ' || byte == 127)
        && value.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .rsplit_once('.')
                    .is_none_or(|(_, suffix)| suffix != "lock")
        })
}

impl ComparisonBranch {
    #[must_use]
    pub fn revision(&self) -> GitRevision {
        GitRevision::comparison_branch(self)
    }

    /// The local branch it names.
    #[must_use]
    pub fn branch_name(&self) -> BranchName {
        crate::git::known_valid(BranchName::try_new(self.to_string()))
    }
}

/// The branch a comparison branch setting resolved to in one repository.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComparisonRef {
    Local(BranchName),
    /// A remote's branch as the last fetch recorded it.
    RemoteTracking {
        remote: RemoteName,
        branch: BranchName,
    },
}

impl ComparisonRef {
    #[must_use]
    pub fn revision(&self) -> GitRevision {
        match self {
            Self::Local(branch) => GitRevision::local_branch(branch),
            Self::RemoteTracking { remote, branch } => GitRevision::remote_branch(remote, branch),
        }
    }
}

/// Names a comparison branch setting and, when it resolved to a branch of another name, that
/// branch, such as `'main'` or `'main' (resolved to origin/trunk)`.
#[must_use]
pub fn describe_resolution(branch: &ComparisonBranch, reference: &ComparisonRef) -> String {
    if reference.to_string() == branch.to_string() {
        format!("'{branch}'")
    } else {
        format!("'{branch}' (resolved to {reference})")
    }
}

/// The branch as a user writes it, such as `main` or `origin/main`.
impl std::fmt::Display for ComparisonRef {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(branch) => write!(formatter, "{branch}"),
            Self::RemoteTracking { remote, branch } => write!(formatter, "{remote}/{branch}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ComparisonBranch;

    #[test]
    fn accepts_only_local_branch_names_at_construction_and_decoding() {
        for name in ["main", "develop", "release/next", "révision", "a\u{a0}b"] {
            let branch = ComparisonBranch::try_new(name).unwrap();
            assert_eq!(branch.branch_name().as_ref(), name);
        }
        for name in [
            "",
            "\u{a0}",
            "HEAD",
            "@",
            "-main",
            "refs/heads/main",
            "main~1",
            "a..b",
            "a@{1}",
            "a b",
            "a//b",
            "a/.b",
            "a.lock/b",
            "a/",
            "a.",
            "a\\b",
        ] {
            assert!(ComparisonBranch::try_new(name).is_err(), "{name}");
            let encoded = serde_json::to_string(name).unwrap();
            assert!(serde_json::from_str::<ComparisonBranch>(&encoded).is_err());
        }
    }
}
