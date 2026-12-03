//! `git for-each-ref` listings of a repository's branches and tags, as the box sync compares a
//! peer's own with this box's record of them.

use anyhow::Context as _;
use gtl_models::{
    git::{BranchName, GitObjectId, TagName},
    projects::branches::CheckoutRefs,
};

/// The `for-each-ref` format [`read_line`] reads: each ref's object and full name.
pub(crate) const FORMAT: &str = "%(objectname) %(refname)";
/// The refs a repository keeps its own branches below.
pub(crate) const HEADS_PREFIX: &str = "refs/heads/";
pub(crate) const TAGS: &str = "refs/tags";
const TAGS_PREFIX: &str = "refs/tags/";
/// The symbolic ref a fetch may leave beside a remote's branches, which names none of them.
const REMOTE_HEAD: &str = "HEAD";

/// Reads a whole listing in [`FORMAT`], as [`read_line`] reads each line.
pub(crate) fn parse(listing: &str, branches_prefix: &str) -> anyhow::Result<CheckoutRefs> {
    let mut refs = CheckoutRefs::default();
    for line in listing.lines().filter(|line| !line.is_empty()) {
        read_line(&mut refs, line, branches_prefix)?;
    }
    Ok(refs)
}

/// Adds the ref one line in [`FORMAT`] names to `refs`: a branch for a ref below
/// `branches_prefix`, named by the rest of its name, or a tag; any other ref is left out.
pub(crate) fn read_line(
    refs: &mut CheckoutRefs,
    line: &str,
    branches_prefix: &str,
) -> anyhow::Result<()> {
    let (object, name) = line
        .split_once(' ')
        .with_context(|| format!("Git listed the ref {line:?}"))?;
    if let Some(tag) = name.strip_prefix(TAGS_PREFIX) {
        refs.tags.insert(TagName::try_new(tag)?);
    } else if let Some(branch) = name.strip_prefix(branches_prefix)
        && branch != REMOTE_HEAD
    {
        refs.branches
            .insert(BranchName::try_new(branch)?, GitObjectId::try_new(object)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "1111111111111111111111111111111111111111";
    const SECOND: &str = "2222222222222222222222222222222222222222";

    #[test]
    fn a_listing_names_the_branches_below_its_prefix_and_every_tag() -> anyhow::Result<()> {
        let listing = [
            format!("{FIRST} refs/remotes/gus/HEAD"),
            format!("{FIRST} refs/remotes/gus/main"),
            format!("{SECOND} refs/remotes/gus/task/one"),
            format!("{SECOND} refs/remotes/gus-old/main"),
            format!("{SECOND} refs/tags/v1"),
        ]
        .join("\n");
        assert_eq!(
            parse(&listing, "refs/remotes/gus/")?,
            CheckoutRefs {
                branches: [("main", FIRST), ("task/one", SECOND)]
                    .into_iter()
                    .map(|(branch, tip)| Ok((BranchName::try_new(branch)?, tip.parse()?)))
                    .collect::<anyhow::Result<_>>()?,
                tags: [TagName::try_new("v1")?].into(),
            }
        );
        assert_eq!(parse("", HEADS_PREFIX)?, CheckoutRefs::default());
        assert!(parse("refs/heads/main", HEADS_PREFIX).is_err());
        assert!(parse("abc refs/heads/main", HEADS_PREFIX).is_err());
        Ok(())
    }
}
