use anyhow::Context as _;
use gtl_application::ports::GitWorktree;
use gtl_models::{
    diffs::CommitId,
    git::{BranchName, GitHead},
    paths::RepositoryRoot,
};

pub(super) fn list(path: &RepositoryRoot) -> anyhow::Result<Vec<RepositoryRoot>> {
    Ok(list_facts(path)?
        .into_iter()
        .map(|worktree| worktree.path)
        .collect())
}

pub(super) fn list_facts(path: &RepositoryRoot) -> anyhow::Result<Vec<GitWorktree>> {
    let output = crate::git_process::run_bounded(
        path,
        &["worktree", "list", "--porcelain", "-z"],
        std::time::Duration::from_secs(10),
    )?;
    anyhow::ensure!(output.success(), "{}", output.error_line());
    parse(&output.stdout)
}

/// Reads the directory `git worktree list` enumerates, so nothing here can go stale.
/// Anything unreadable answers `true`, leaving the decision to the list itself.
pub(super) fn may_have_linked(path: &RepositoryRoot) -> bool {
    let Ok(repository) = gix::discover(path.as_ref()) else {
        return true;
    };
    match std::fs::read_dir(repository.common_dir().join("worktrees")) {
        Ok(mut entries) => entries.next().is_some(),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn parse(output: &str) -> anyhow::Result<Vec<GitWorktree>> {
    output
        .split("\0\0")
        .filter(|record| !record.is_empty())
        .enumerate()
        .filter(|(_, record)| !record.split('\0').any(|field| field == "bare"))
        .map(|(index, record)| {
            let path = record
                .split('\0')
                .find_map(|field| field.strip_prefix("worktree "))
                .context("Git worktree record omitted its path")?;
            let path = RepositoryRoot::try_new(path.into())
                .context("Git worktree path was not absolute")?;
            let fields = record.split('\0').collect::<Vec<_>>();
            let unavailable = fields.iter().any(|field| field.starts_with("prunable"));
            let head = if unavailable {
                None
            } else if fields.contains(&"detached") {
                Some(GitHead::Detached)
            } else {
                fields
                    .iter()
                    .find_map(|field| field.strip_prefix("branch refs/heads/"))
                    .map(BranchName::try_new)
                    .transpose()?
                    .map(GitHead::Branch)
            };
            let commit = fields
                .iter()
                .find_map(|field| field.strip_prefix("HEAD "))
                .filter(|id| !unavailable && !id.bytes().all(|byte| byte == b'0'))
                .map(CommitId::try_new)
                .transpose()?;
            Ok(GitWorktree {
                path,
                is_primary: index == 0,
                head,
                commit,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_preserves_heads_and_unavailable_worktrees() -> anyhow::Result<()> {
        let id = "1234567890123456789012345678901234567890";
        let facts = parse(&format!(
            "worktree //fixture.invalid/repo with space\0HEAD {id}\0branch refs/heads/topic\0\0worktree //fixture.invalid/detached\0HEAD {id}\0detached\0\0worktree //fixture.invalid/missing\0HEAD {id}\0branch refs/heads/missing\0prunable gitdir file points to non-existent location\0\0worktree //fixture.invalid/bare\0bare\0\0"
        ))?;
        assert_eq!(facts.len(), 3);
        assert!(facts[0].is_primary);
        assert!(!facts[1].is_primary);
        let bare = parse(&format!(
            "worktree //fixture.invalid/bare\0bare\0\0worktree //fixture.invalid/linked\0HEAD {id}\0detached\0\0"
        ))?;
        assert!(!bare[0].is_primary);
        assert_eq!(
            facts[0].path.as_ref(),
            std::path::Path::new("//fixture.invalid/repo with space")
        );
        assert_eq!(
            facts[0].head,
            Some(GitHead::Branch(BranchName::try_new("topic")?))
        );
        assert_eq!(facts[0].commit, Some(CommitId::try_new(id)?));
        assert_eq!(facts[1].head, Some(GitHead::Detached));
        assert_eq!(facts[2].head, None);
        assert_eq!(facts[2].commit, None);
        Ok(())
    }

    #[test]
    fn linked_worktree_check_agrees_with_the_list_through_a_worktree_lifecycle()
    -> anyhow::Result<()> {
        let primary = crate::testing::TestRepository::new();
        primary.write("tracked", "initial");
        primary.commit_all("initial");
        let root = primary.root();
        let assert_agrees = |expected: bool| -> anyhow::Result<()> {
            assert_eq!(may_have_linked(&root), expected);
            assert_eq!(list_facts(&root)?.len() > 1, expected);
            Ok(())
        };
        assert_agrees(false)?;

        let directory = tempfile::tempdir()?;
        let linked = directory.path().join("linked");
        let linked_path = linked.to_str().unwrap();
        primary.git(&["worktree", "add", "-q", "--detach", linked_path]);
        assert_agrees(true)?;
        let linked_root = RepositoryRoot::try_new(linked.canonicalize()?)?;
        assert!(may_have_linked(&linked_root));

        std::fs::remove_dir_all(&linked)?;
        assert_agrees(true)?;
        primary.git(&["worktree", "prune"]);
        assert_agrees(false)?;

        primary.git(&["worktree", "add", "-q", "--detach", linked_path]);
        primary.git(&["worktree", "remove", linked_path]);
        assert_agrees(false)?;
        Ok(())
    }

    #[test]
    fn linked_worktree_check_defers_to_the_list_when_it_cannot_tell() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let root = RepositoryRoot::try_new(directory.path().canonicalize()?)?;
        assert!(may_have_linked(&root));
        Ok(())
    }

    #[test]
    fn porcelain_rejects_invalid_facts_and_accepts_unborn_heads() -> anyhow::Result<()> {
        assert!(parse("HEAD invalid\0\0").is_err());
        assert!(parse("worktree relative\0\0").is_err());
        assert!(parse("worktree //fixture.invalid/repo\0HEAD invalid\0\0").is_err());
        let facts = parse(
            "worktree //fixture.invalid/repo\0HEAD 0000000000000000000000000000000000000000\0branch refs/heads/main\0\0",
        )?;
        assert_eq!(facts[0].commit, None);
        Ok(())
    }
}
