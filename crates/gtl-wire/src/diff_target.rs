use std::num::NonZeroU32;

use gtl_models::git::{GitRange, GitRevision};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffTarget {
    Unpushed,
    Base(GitRevision),
    Commit(GitRevision),
    Range(GitRange),
    Merge(GitRevision),
    Last(NonZeroU32),
}
