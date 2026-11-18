use gtl_models::repository::{PathCount, status::StatusChanges};

use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message omitted repository status changes")]
pub struct StatusChangesCodecError;

#[must_use]
pub fn encode_changes(changes: StatusChanges) -> v1::RepositoryStatusChanges {
    use v1::repository_status_changes::State;
    let state = match changes {
        StatusChanges::Clean => State::Clean(v1::RepositoryChangesClean {}),
        StatusChanges::Changed { tracked, untracked } => {
            State::Changed(v1::RepositoryChangesChanged {
                tracked_paths: tracked.value(),
                untracked_paths: untracked.value(),
            })
        }
        StatusChanges::Unavailable => State::Unavailable(v1::RepositoryChangesUnavailable {}),
    };
    v1::RepositoryStatusChanges { state: Some(state) }
}

pub fn decode_changes(
    changes: v1::RepositoryStatusChanges,
) -> Result<StatusChanges, StatusChangesCodecError> {
    use v1::repository_status_changes::State;
    Ok(match changes.state.ok_or(StatusChangesCodecError)? {
        State::Clean(_) => StatusChanges::Clean,
        State::Changed(counts) => StatusChanges::from_counts(
            PathCount::new(counts.tracked_paths),
            PathCount::new(counts.untracked_paths),
        ),
        State::Unavailable(_) => StatusChanges::Unavailable,
    })
}
