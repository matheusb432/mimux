//! Which source a build of Mimux came from, so a client and a server built apart can say which
//! of them is newer.

use std::{cmp::Ordering, fmt};

/// A recorded commit and its workspace version, absent on legacy builds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildIdentity {
    version: Option<semver::Version>,
    commit: BuildCommit,
    committed_at: jiff::Timestamp,
}

#[derive(Debug, thiserror::Error, Eq, PartialEq)]
pub enum BuildIdentityError {
    #[error("a build version must be a semantic version")]
    Version,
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
    /// Neither version nor commit distinguishes which build is newer.
    Unordered,
}

impl BuildIdentity {
    /// # Errors
    ///
    /// Rejects a malformed version or commit hash and timestamps outside the supported range.
    pub fn parse(
        commit: &str,
        committed_at_unix_seconds: i64,
        version: Option<&str>,
    ) -> Result<Self, BuildIdentityError> {
        Ok(Self {
            version: version
                .map(semver::Version::parse)
                .transpose()
                .map_err(|_| BuildIdentityError::Version)?,
            commit: BuildCommit::parse(commit)?,
            committed_at: jiff::Timestamp::from_second(committed_at_unix_seconds)
                .map_err(|_| BuildIdentityError::CommittedAt)?,
        })
    }

    /// Combines the workspace version with the commit recorded at compile time.
    /// A development build without a recorded commit has no identity.
    #[must_use]
    pub fn from_build_environment(
        commit: Option<&str>,
        committed_at_unix_seconds: Option<&str>,
    ) -> Option<Self> {
        let committed_at_unix_seconds = committed_at_unix_seconds?.trim().parse().ok()?;
        Self::parse(
            commit?.trim(),
            committed_at_unix_seconds,
            Some(env!("CARGO_PKG_VERSION")),
        )
        .ok()
    }

    #[must_use]
    pub fn version_string(&self) -> Option<String> {
        self.version.as_ref().map(ToString::to_string)
    }

    #[must_use]
    pub fn commit(&self) -> &BuildCommit {
        &self.commit
    }

    #[must_use]
    pub const fn committed_at(&self) -> jiff::Timestamp {
        self.committed_at
    }

    /// Versioned builds follow legacy builds. Commit times break ties within a version,
    /// including between two legacy builds, since releases can come from a backdated mirror.
    #[must_use]
    pub fn order_against(&self, other: &Self) -> BuildOrder {
        let precedence = match (&self.version, &other.version) {
            (Some(left), Some(right)) => left.cmp_precedence(right),
            (Some(_), None) => Ordering::Greater,
            (None, Some(_)) => Ordering::Less,
            (None, None) => Ordering::Equal,
        };
        match precedence.then_with(|| {
            if self.commit == other.commit {
                Ordering::Equal
            } else {
                self.committed_at.cmp(&other.committed_at)
            }
        }) {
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
        BuildIdentity::parse(
            commit,
            committed_at_unix_seconds,
            Some(env!("CARGO_PKG_VERSION")),
        )
        .unwrap()
    }

    #[test]
    fn a_backdated_release_follows_private_builds_and_earlier_releases() {
        let release = BuildIdentity::parse("0123abcd", 100, Some("0.38.0")).unwrap();
        for version in [None, Some("0.1.0"), Some("0.9.0"), Some("0.38.0-rc.1")] {
            let older = BuildIdentity::parse("4567cdef", 200, version).unwrap();
            assert_eq!(release.order_against(&older), BuildOrder::Newer);
            assert_eq!(older.order_against(&release), BuildOrder::Older);
        }
    }

    #[test]
    fn commit_time_breaks_ties_for_legacy_builds_and_equal_version_precedence() {
        for (first, second) in [(None, None), (Some("1.0.0+z"), Some("1.0.0+a"))] {
            let older = BuildIdentity::parse("0123abcd", 100, first).unwrap();
            let newer = BuildIdentity::parse("4567cdef", 200, second).unwrap();
            assert_eq!(older.order_against(&newer), BuildOrder::Older);
        }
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
    fn malformed_build_fields_are_rejected() {
        assert_eq!(
            BuildIdentity::parse("0123abcd", 0, Some("0.38")),
            Err(BuildIdentityError::Version)
        );
        assert_eq!(
            BuildIdentity::parse("0123ABCD", 0, None),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("abc", 0, None),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("main", 0, None),
            Err(BuildIdentityError::Commit)
        );
        assert_eq!(
            BuildIdentity::parse("0123abcd", i64::MAX, None),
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
