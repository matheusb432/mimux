use std::{collections::BTreeMap, time::Duration};

use anyhow::Context as _;
use gtl_application::ports::{GitBranchUpstreams, GitUpstreamTarget, RemoteTipsFingerprint};
use gtl_models::{
    diffs::CommitId,
    git::{BranchName, CommitCount, GitRefName, RemoteName},
    paths::RepositoryRoot,
    repository::worktree_status::UpstreamBranch,
};

const READ_TIMEOUT: Duration = Duration::from_secs(10);
const REMOTE_REFS_PREFIX: &str = "refs/remotes/";

pub(super) fn read(path: &RepositoryRoot) -> anyhow::Result<GitBranchUpstreams> {
    let output = crate::git_process::run_bounded(
        path,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:short)%00%(upstream:remotename)",
            "refs/heads",
            "refs/remotes",
        ],
        READ_TIMEOUT,
    )?;
    anyhow::ensure!(output.success(), "{}", output.error_line());
    parse(&output.stdout)
}

pub(super) fn count_local_only(
    path: &RepositoryRoot,
    commit: &CommitId,
) -> anyhow::Result<CommitCount> {
    let output = crate::git_process::run_bounded(
        path,
        &["rev-list", "--count", commit.as_ref(), "--not", "--remotes"],
        READ_TIMEOUT,
    )?;
    anyhow::ensure!(output.success(), "{}", output.error_line());
    Ok(CommitCount::new(output.stdout.trim().parse()?))
}

struct ConfiguredUpstream<'a> {
    branch: BranchName,
    reference: &'a str,
    short: &'a str,
    remote: &'a str,
}

fn parse(output: &str) -> anyhow::Result<GitBranchUpstreams> {
    let mut tips = BTreeMap::new();
    let mut configured = Vec::new();
    for line in output.lines().filter(|line| !line.is_empty()) {
        let mut fields = line.split('\0');
        let mut field = || fields.next().context("Git ref listing omitted a field");
        let (reference, object, upstream, short, remote) =
            (field()?, field()?, field()?, field()?, field()?);
        if let Some(branch) = reference.strip_prefix("refs/heads/")
            && !upstream.is_empty()
        {
            configured.push(ConfiguredUpstream {
                branch: BranchName::try_new(branch)?,
                reference: upstream,
                short,
                remote,
            });
        }
        tips.insert(reference, CommitId::try_new(object)?);
    }
    let remote_tips = RemoteTipsFingerprint::from_tips(
        tips.iter()
            .filter(|(reference, _)| reference.starts_with(REMOTE_REFS_PREFIX))
            .map(|(_, tip)| tip),
    );
    let upstreams = configured
        .into_iter()
        .map(|upstream| {
            let remote = match upstream.remote {
                "" | "." => None,
                remote => Some(RemoteName::try_new(remote)?),
            };
            let target = GitUpstreamTarget {
                branch: UpstreamBranch {
                    remote,
                    name: GitRefName::try_new(upstream.short)?,
                },
                tip: tips.get(upstream.reference).cloned(),
            };
            Ok((upstream.branch, target))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(GitBranchUpstreams {
        upstreams,
        remote_tips,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "1111111111111111111111111111111111111111";
    const SECOND: &str = "2222222222222222222222222222222222222222";

    fn upstream(remote: Option<&str>, name: &str) -> UpstreamBranch {
        UpstreamBranch {
            remote: remote.map(|remote| RemoteName::try_new(remote).unwrap()),
            name: GitRefName::try_new(name).unwrap(),
        }
    }

    #[test]
    fn listing_resolves_tracked_gone_and_local_upstreams() -> anyhow::Result<()> {
        let listing = [
            format!(
                "refs/heads/tracked\0{FIRST}\0refs/remotes/origin/tracked\0origin/tracked\0origin"
            ),
            format!("refs/heads/gone\0{FIRST}\0refs/remotes/origin/gone\0origin/gone\0origin"),
            format!("refs/heads/stacked\0{FIRST}\0refs/heads/trunk\0trunk\0."),
            format!("refs/heads/trunk\0{SECOND}\0\0\0"),
            format!("refs/remotes/origin/tracked\0{SECOND}\0\0\0"),
        ]
        .join("\n");
        let upstreams = parse(&listing)?;
        let target =
            |branch: &str| upstreams.upstreams[&BranchName::try_new(branch).unwrap()].clone();
        let second = CommitId::try_new(SECOND)?;
        assert_eq!(
            target("tracked"),
            GitUpstreamTarget {
                branch: upstream(Some("origin"), "origin/tracked"),
                tip: Some(second.clone()),
            }
        );
        assert_eq!(target("gone").tip, None);
        assert_eq!(
            target("stacked"),
            GitUpstreamTarget {
                branch: upstream(None, "trunk"),
                tip: Some(second.clone()),
            }
        );
        assert!(
            !upstreams
                .upstreams
                .contains_key(&BranchName::try_new("trunk")?)
        );
        assert_eq!(
            upstreams.remote_tips,
            RemoteTipsFingerprint::from_tips([&second])
        );
        Ok(())
    }

    #[test]
    fn listing_rejects_truncated_records_and_invalid_objects() {
        assert!(parse("refs/heads/main\0").is_err());
        assert!(parse("refs/heads/main\0invalid\0\0\0").is_err());
    }
}
