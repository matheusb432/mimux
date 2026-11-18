use gix::{bstr::ByteSlice as _, revision::plumbing::Spec};
use gtl_models::git::{AheadBehind, CommitCount, GitRange, GitRevision};

const LINEAR_WALK_COMMITS_MAX: u64 = 1024;

/// Counts symmetric differences when either tip reaches the other without a merge.
/// Other graph shapes and repositories overriding parentage retain Git's exact traversal.
pub(super) fn ahead_behind_linear(
    repository: &gix::Repository,
    range: &GitRange,
) -> anyhow::Result<Option<AheadBehind>> {
    if !has_original_parentage(repository)? {
        return Ok(None);
    }
    let Spec::Merge { theirs, ours } = repository
        .rev_parse(range.as_ref().as_bytes().as_bstr())?
        .detach()
    else {
        return Ok(None);
    };
    let base = peel_to_commit(repository, theirs)?;
    let tip = peel_to_commit(repository, ours)?;
    if let Some(ahead) = linear_distance(repository, tip, base)? {
        return Ok(Some(AheadBehind {
            behind: CommitCount::default(),
            ahead: CommitCount::new(ahead),
        }));
    }
    Ok(
        linear_distance(repository, base, tip)?.map(|behind| AheadBehind {
            behind: CommitCount::new(behind),
            ahead: CommitCount::default(),
        }),
    )
}

fn has_original_parentage(repository: &gix::Repository) -> anyhow::Result<bool> {
    if repository.shallow_file()?.try_exists()?
        || repository.common_dir().join("info/grafts").try_exists()?
        || std::env::var_os("GIT_GRAFT_FILE").is_some()
        || std::env::var_os("GIT_SHALLOW_FILE").is_some()
        || std::env::var_os("GIT_REPLACE_REF_BASE").is_some()
    {
        return Ok(false);
    }
    Ok(repository
        .references()?
        .prefixed("refs/replace/")?
        .next()
        .is_none())
}

/// Counts a two-dot range whose tip reaches its base through single-parent commits.
///
/// Returns `None` for other ranges, which need Git's exact traversal.
pub(super) fn count_linear_range(
    repository: &gix::Repository,
    range: &GitRange,
) -> anyhow::Result<Option<CommitCount>> {
    if !has_original_parentage(repository)? {
        return Ok(None);
    }
    let Spec::Range { from, to } = repository
        .rev_parse(range.as_ref().as_bytes().as_bstr())?
        .detach()
    else {
        return Ok(None);
    };
    let base = peel_to_commit(repository, from)?;
    let tip = peel_to_commit(repository, to)?;
    Ok(linear_distance(repository, tip, base)?.map(CommitCount::new))
}

/// Finds the merge base when one revision reaches the other through single-parent commits.
pub(super) fn linear_merge_base(
    repository: &gix::Repository,
    left: &GitRevision,
    right: &GitRevision,
) -> anyhow::Result<Option<gix::ObjectId>> {
    if !has_original_parentage(repository)? {
        return Ok(None);
    }
    let left = commit_id(repository, left)?;
    let right = commit_id(repository, right)?;
    if linear_distance(repository, right, left)?.is_some() {
        return Ok(Some(left));
    }
    Ok(linear_distance(repository, left, right)?.map(|_| right))
}

fn commit_id(
    repository: &gix::Repository,
    revision: &GitRevision,
) -> anyhow::Result<gix::ObjectId> {
    let id = repository
        .rev_parse_single(revision.as_ref().as_bytes().as_bstr())?
        .detach();
    peel_to_commit(repository, id)
}

fn peel_to_commit(
    repository: &gix::Repository,
    id: gix::ObjectId,
) -> anyhow::Result<gix::ObjectId> {
    Ok(repository.find_object(id)?.peel_to_commit()?.id)
}

fn linear_distance(
    repository: &gix::Repository,
    tip: gix::ObjectId,
    ancestor: gix::ObjectId,
) -> anyhow::Result<Option<u64>> {
    let mut current = tip;
    for distance in 0..=LINEAR_WALK_COMMITS_MAX {
        if current == ancestor {
            return Ok(Some(distance));
        }
        let commit = repository.find_commit(current)?;
        let mut parents = commit.parent_ids();
        let (Some(parent), None) = (parents.next(), parents.next()) else {
            return Ok(None);
        };
        current = parent.detach();
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use gtl_application::ports::GitClient as _;

    use super::*;
    use crate::{git_client::HybridGitClient, testing::TestRepository};

    #[test]
    fn ahead_behind_matches_git_when_local_branches_move_and_diverge() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write("file", "base");
        repository.commit_all("base");
        repository.git(&["branch", "comparison"]);
        let root = repository.root();
        let _scope = super::super::status_context::StatusContextScope::retained();
        let check = || -> anyhow::Result<()> {
            for range in ["comparison...HEAD", "HEAD...comparison"] {
                let expected = repository.git(&["rev-list", "--count", "--left-right", range]);
                let (behind, ahead) = expected.split_once(char::is_whitespace).unwrap();
                assert_eq!(
                    HybridGitClient.ahead_behind(&root, &GitRange::try_new(range)?)?,
                    Some(AheadBehind {
                        behind: CommitCount::new(behind.parse()?),
                        ahead: CommitCount::new(ahead.trim().parse()?),
                    })
                );
            }
            Ok(())
        };
        check()?;
        repository.write("file", "ahead");
        repository.commit_all("ahead");
        check()?;
        repository.git(&["checkout", "comparison"]);
        repository.write("other", "divergent");
        repository.commit_all("divergent");
        repository.git(&["checkout", "-"]);
        check()?;
        repository.git(&["merge", "--no-edit", "comparison"]);
        check()?;
        Ok(())
    }

    #[test]
    fn changed_parentage_disables_the_native_fast_path() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write("file", "base");
        repository.commit_all("base");
        let opened = gix::open(repository.path())?;
        let range = GitRange::try_new("HEAD...HEAD")?;
        let linear_range = GitRange::try_new("HEAD..HEAD")?;
        let head_revision = GitRevision::try_new("HEAD")?;
        let disabled = || -> anyhow::Result<()> {
            assert!(ahead_behind_linear(&opened, &range)?.is_none());
            assert!(count_linear_range(&opened, &linear_range)?.is_none());
            assert!(linear_merge_base(&opened, &head_revision, &head_revision)?.is_none());
            Ok(())
        };
        assert!(ahead_behind_linear(&opened, &range)?.is_some());
        let head = repository.git(&["rev-parse", "HEAD"]);
        repository.git(&["update-ref", &format!("refs/replace/{head}"), &head]);
        disabled()?;
        repository.git(&["update-ref", "-d", &format!("refs/replace/{head}")]);
        for path in ["info/grafts", "shallow"] {
            let path = opened.common_dir().join(path);
            std::fs::write(&path, format!("{head}\n"))?;
            disabled()?;
            std::fs::remove_file(path)?;
        }
        assert!(ahead_behind_linear(&opened, &range)?.is_some());
        Ok(())
    }
}
