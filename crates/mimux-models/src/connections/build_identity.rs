//! Which source a build of Mimux came from, so a client and a server built apart can say which
//! of them is newer.

use std::{cmp::Ordering, fmt};

/// A build's commit and when it was committed, which builds from one history order by.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildIdentity {
    commit: BuildCommit,
    committed_at: jiff::Timestamp,
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum BuildIdentityError {
    #[error("a build commit is 4 to 40 lowercase hexadecimal digits")]
    Commit,
    #[error("a build's commit time is out of range")]
    CommittedAt,
}

/// How one build stands against another.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BuildOrder {
    Older,
    Newer,
    /// The builds name the same commit or commits made in the same second, so their order is
    /// unknown.
    Unordered,
}

impl BuildIdentity {
    /// # Errors
    ///
    /// Returns an error when `commit` is not an abbreviated or full commit hash, or when
    /// `committed_at_unix_seconds` is outside the range a timestamp holds.
    pub fn parse(commit: &str, committed_at_unix_seconds: i64) -> Result<Self, BuildIdentityError> {
        Ok(Self {
            commit: BuildCommit::parse(commit)?,
            committed_at: jiff::Timestamp::from_second(committed_at_unix_seconds)
                .map_err(|_| BuildIdentityError::CommittedAt)?,
        })
    }

    /// Reads the identity an install build recorded in its compile-time environment, as
    /// `option_env!` returns it; a build without one, such as a development build, has none.
    #[must_use]
    pub fn from_build_environment(
        commit: Option<&str>,
        committed_at_unix_seconds: Option<&str>,
    ) -> Option<Self> {
        let committed_at_unix_seconds = committed_at_unix_seconds?.trim().parse().ok()?;
        Self::parse(commit?.trim(), committed_at_unix_seconds).ok()
    }

    #[must_use]
    pub fn commit(&self) -> &BuildCommit {
        &self.commit
    }

    #[must_use]
    pub const fn committed_at(&self) -> jiff::Timestamp {
        self.committed_at
    }

    /// How this build stands against `other`, by when their commits were made.
    #[must_use]
    pub fn order_against(&self, other: &Self) -> BuildOrder {
        if self.commit == other.commit {
            return BuildOrder::Unordered;
        }
        match self.committed_at.cmp(&other.committed_at) {
            Ordering::Less => BuildOrder::Older,
            Ordering::Greater => BuildOrder::Newer,
            Ordering::Equal => BuildOrder::Unordered,
        }
    }
}

/// An abbreviated or full git commit hash.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildCommit(String);

impl BuildCommit {
    const LENGTH_MIN: usize = 4;
    const LENGTH_MAX: usize = 40;

    /// # Errors
    ///
    /// Returns [`BuildIdentityError::Commit`] if the hash has invalid digits or length.
    pub fn parse(commit: &str) -> Result<Self, BuildIdentityError> {
        let hexadecimal = commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if hexadecimal && (Self::LENGTH_MIN..=Self::LENGTH_MAX).contains(&commit.len()) {
            Ok(Self(commit.to_owned()))
        } else {
            Err(BuildIdentityError::Commit)
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BuildCommit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{BuildIdentity, BuildIdentityError, BuildOrder};

    fn build(commit: &str, committed_at_unix_seconds: i64) -> BuildIdentity {
        BuildIdentity::parse(commit, committed_at_unix_seconds).unwrap()
    }

    #[test]
    fn builds_order_by_when_their_commits_were_made() {
        let older = build("0123abcd", 1_795_000_000);
        let newer = build("4567cdef", 1_795_100_000);
        assert_eq!(older.order_against(&newer), BuildOrder::Older);
        assert_eq!(newer.order_against(&older), BuildOrder::Newer);
    }

    #[test]
    fn one_commit_or_one_commit_second_leaves_the_order_unknown() {
        let built = build("0123abcd", 1_795_000_000);
        assert_eq!(built.order_against(&built.clone()), BuildOrder::Unordered);
        assert_eq!(
            built.order_against(&build("4567cdef", 1_795_000_000)),
            BuildOrder::Unordered
        );
    }

    #[test]
    fn only_a_commit_hash_and_a_representable_time_identify_a_build() {
        assert_eq!(
            BuildIdentity::parse("0123ABCD", 0),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("abc", 0),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("main", 0),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("0123abcd", i64::MAX),
            Err(BuildIdentityError::CommittedAt)
        );
    }

    #[test]
    fn a_build_without_a_recorded_identity_has_none() {
        assert_eq!(
            BuildIdentity::from_build_environment(Some("0123abcd"), Some("1795000000\n")),
            Some(build("0123abcd", 1_795_000_000))
        );
        assert_eq!(
            BuildIdentity::from_build_environment(None, Some("1795000000")),
            None
        );
        assert_eq!(
            BuildIdentity::from_build_environment(Some("0123abcd"), Some("yesterday")),
            None
        );
    }
}
