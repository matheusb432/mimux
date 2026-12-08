use gtl_models::{
    git::{BranchName, RemoteName},
    projects::comparison::ComparisonRef,
};

use crate::v1;

#[must_use]
pub fn encode_comparison_ref(reference: &ComparisonRef) -> v1::ComparisonRef {
    match reference {
        ComparisonRef::Local(branch) => v1::ComparisonRef {
            branch: branch.to_string(),
            remote: None,
        },
        ComparisonRef::RemoteTracking { remote, branch } => v1::ComparisonRef {
            branch: branch.to_string(),
            remote: Some(remote.to_string()),
        },
    }
}

/// None when the branch or remote name is blank.
#[must_use]
pub fn decode_comparison_ref(reference: v1::ComparisonRef) -> Option<ComparisonRef> {
    let branch = BranchName::try_new(reference.branch).ok()?;
    Some(match reference.remote {
        None => ComparisonRef::Local(branch),
        Some(remote) => ComparisonRef::RemoteTracking {
            remote: RemoteName::try_new(remote).ok()?,
            branch,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_local_and_remote_tracking_branches_and_rejects_blank_names() {
        for reference in [
            ComparisonRef::Local(BranchName::try_new("origin/main").unwrap()),
            ComparisonRef::RemoteTracking {
                remote: RemoteName::origin(),
                branch: BranchName::main(),
            },
        ] {
            assert_eq!(
                decode_comparison_ref(encode_comparison_ref(&reference)),
                Some(reference)
            );
        }
        for invalid in [
            v1::ComparisonRef {
                branch: " ".into(),
                remote: None,
            },
            v1::ComparisonRef {
                branch: "main".into(),
                remote: Some(String::new()),
            },
        ] {
            assert_eq!(decode_comparison_ref(invalid), None);
        }
    }
}
