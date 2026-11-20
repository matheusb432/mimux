//! The environment an observing host's `ssh` gives `mimux agents watch`, which names the stream
//! the watcher opens. A Mimux that predates a variable ignores it, so an observer still follows
//! the stream it sends.

use mimux_models::agents::AgentSyncCursor;

use crate::pb;

/// `1` asks for changes after the first snapshot.
pub const AGENTS_WATCH_CHANGES_VARIABLE: &str = "MIMUX_AGENTS_WATCH_CHANGES";
/// Asks for this machine's rows, after `<incarnation>:<sync_rev>` or from [`SYNC_FROM_START`].
pub const AGENTS_WATCH_SYNC_VARIABLE: &str = "MIMUX_AGENTS_WATCH_SYNC";
/// `1` asks a sync for rows only, without agents.
pub const AGENTS_WATCH_ROWS_ONLY_VARIABLE: &str = "MIMUX_AGENTS_WATCH_ROWS_ONLY";
/// The sync variable's value before an observer's first pull.
pub const SYNC_FROM_START: &str = "start";

/// The sync variable's value for a pull after `cursor`, or from the start without one.
#[must_use]
pub fn sync_value(cursor: Option<AgentSyncCursor>) -> String {
    cursor.map_or_else(
        || SYNC_FROM_START.to_owned(),
        |cursor| format!("{}:{}", cursor.incarnation.get(), cursor.sync_rev.get()),
    )
}

/// The request a watcher opens for this machine's own agents, given its environment through
/// `variable`. A cursor it cannot read pulls from the start, which only costs rows the observer
/// holds already.
pub fn watch_request(variable: impl Fn(&str) -> Option<String>) -> pb::WatchAgentsRequest {
    let flag = |name: &str| variable(name).is_some_and(|value| value == "1");
    let sync = variable(AGENTS_WATCH_SYNC_VARIABLE).map(|value| pb::AgentSyncRequest {
        cursor: parse_cursor(&value),
        rows_only: flag(AGENTS_WATCH_ROWS_ONLY_VARIABLE),
    });
    pb::WatchAgentsRequest {
        held_summary_fingerprint: None,
        local_only: true,
        changes: flag(AGENTS_WATCH_CHANGES_VARIABLE),
        summary: false,
        sync,
        threads: false,
    }
}

fn parse_cursor(value: &str) -> Option<pb::AgentSyncCursor> {
    let (incarnation, sync_rev) = value.split_once(':')?;
    Some(pb::AgentSyncCursor {
        incarnation: incarnation.parse().ok()?,
        sync_rev: sync_rev.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{AgentStoreIncarnation, AgentSyncRevision};

    use super::*;

    fn request(variables: &[(&str, &str)]) -> pb::WatchAgentsRequest {
        watch_request(|name| {
            variables
                .iter()
                .find(|(variable, _)| *variable == name)
                .map(|(_, value)| (*value).to_owned())
        })
    }

    #[test]
    fn the_environment_names_the_stream_a_watcher_opens() {
        let plain = request(&[]);
        assert!(plain.local_only && !plain.changes && plain.sync.is_none());
        assert!(request(&[(AGENTS_WATCH_CHANGES_VARIABLE, "1")]).changes);

        let cursor = AgentSyncCursor {
            incarnation: AgentStoreIncarnation::new(u64::MAX),
            sync_rev: AgentSyncRevision::new(41),
        };
        let synced = request(&[
            (AGENTS_WATCH_SYNC_VARIABLE, &sync_value(Some(cursor))),
            (AGENTS_WATCH_ROWS_ONLY_VARIABLE, "1"),
        ]);
        let sync = synced.sync.unwrap();
        assert!(sync.rows_only);
        assert_eq!(sync.cursor.map(AgentSyncCursor::from), Some(cursor));

        for value in [SYNC_FROM_START, "12", "x:1", "1:-1"] {
            let sync = request(&[(AGENTS_WATCH_SYNC_VARIABLE, value)])
                .sync
                .unwrap();
            assert_eq!(sync.cursor, None, "{value}");
            assert!(!sync.rows_only);
        }
    }
}
