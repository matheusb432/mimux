//! The environment an observing box's `ssh` gives `mimux workspace watch`, which names the
//! records the watcher asks its server for.

use mimux_replica_models::ReplicaCursor;

use crate::pb;

/// Asks for the records after `<incarnation>:<sync_rev>`, or from [`CURSOR_FROM_START`].
pub const WORKSPACE_WATCH_CURSOR_VARIABLE: &str = "MIMUX_WORKSPACE_WATCH_CURSOR";
/// Names the observing box's machine when it acknowledges the presence lists it takes.
pub const WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE: &str = "MIMUX_WORKSPACE_WATCH_ACKNOWLEDGES_AS";
/// The cursor variable's value before a box's first pull.
pub const CURSOR_FROM_START: &str = "start";
/// What `mimux workspace watch` writes to standard error when its server closes the stream
/// without answering, as a server that predates workspace replication does.
pub const SERVER_PREDATES_MESSAGE: &str = "the server predates workspace replication";

/// The cursor variable's value for a pull after `cursor`, or from the start without one.
#[must_use]
pub fn cursor_value(cursor: Option<ReplicaCursor>) -> String {
    cursor.map_or_else(
        || CURSOR_FROM_START.to_owned(),
        |cursor| format!("{}:{}", cursor.incarnation.get(), cursor.sync_rev.get()),
    )
}

/// The request a watcher opens, given its environment through `variable`. A cursor it cannot
/// read pulls from the start, which only costs records the observer holds already.
pub fn watch_request(variable: impl Fn(&str) -> Option<String>) -> pb::WatchWorkspaceRequest {
    pb::WatchWorkspaceRequest {
        cursor: variable(WORKSPACE_WATCH_CURSOR_VARIABLE).and_then(|value| parse_cursor(&value)),
        acknowledging_machine: variable(WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE)
            .filter(|machine| !machine.is_empty()),
    }
}

fn parse_cursor(value: &str) -> Option<pb::WorkspaceCursor> {
    let (incarnation, sync_rev) = value.split_once(':')?;
    Some(pb::WorkspaceCursor {
        incarnation: incarnation.parse().ok()?,
        sync_rev: sync_rev.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use mimux_replica_models::{ReplicaStoreIncarnation, ReplicaSyncRevision};

    use super::*;

    #[test]
    fn a_cursor_travels_in_the_environment_and_an_unreadable_one_pulls_from_the_start() {
        let cursor = ReplicaCursor {
            incarnation: ReplicaStoreIncarnation::new(u64::MAX),
            sync_rev: ReplicaSyncRevision::new(42),
        };
        let value = cursor_value(Some(cursor));
        assert_eq!(value, format!("{}:42", u64::MAX));
        let request = |value: &str| {
            watch_request(|name| {
                (name == WORKSPACE_WATCH_CURSOR_VARIABLE).then(|| value.to_owned())
            })
        };
        assert_eq!(
            request(&value).cursor,
            Some(pb::WorkspaceCursor {
                incarnation: u64::MAX,
                sync_rev: 42
            })
        );
        assert_eq!(request(CURSOR_FROM_START).cursor, None);
        assert_eq!(request("7").cursor, None);
        assert_eq!(watch_request(|_| None).cursor, None);
        assert_eq!(cursor_value(None), CURSOR_FROM_START);
    }

    #[test]
    fn only_an_observer_that_names_its_machine_acknowledges_presence() {
        let acknowledging = |value: Option<&str>| {
            watch_request(|name| {
                (name == WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE)
                    .then(|| value.map(str::to_owned))
                    .flatten()
            })
            .acknowledging_machine
        };
        assert_eq!(acknowledging(Some("tower")).as_deref(), Some("tower"));
        assert_eq!(acknowledging(Some("")), None);
        assert_eq!(acknowledging(None), None);
    }
}
