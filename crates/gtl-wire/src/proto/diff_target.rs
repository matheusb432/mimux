use crate::{diff_target::DiffTarget, v1};

#[must_use]
pub fn encode_diff_target(target: &DiffTarget) -> v1::DiffTarget {
    let selection = match target {
        DiffTarget::Unpushed => v1::diff_target::Selection::Unpushed(v1::Empty {}),
        DiffTarget::Base(revision) => {
            v1::diff_target::Selection::BaseRevision(revision.to_string())
        }
        DiffTarget::Commit(revision) => {
            v1::diff_target::Selection::CommitRevision(revision.to_string())
        }
        DiffTarget::Range(range) => v1::diff_target::Selection::RevisionRange(range.to_string()),
        DiffTarget::Merge(base) => v1::diff_target::Selection::MergeBase(base.to_string()),
        DiffTarget::Last(count) => v1::diff_target::Selection::LastCommitCount(count.get()),
    };
    v1::DiffTarget {
        selection: Some(selection),
    }
}
