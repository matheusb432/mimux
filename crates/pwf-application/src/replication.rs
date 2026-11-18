//! Converges the project registry, task groups, and fold choices between boxes without a
//! runtime authority. Each box versions its own registry writes with a hybrid logical clock and
//! pulls its peers' states; resources merge last-writer-wins with tombstones for removals, and
//! task-ID allocation counters merge by maximum.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path},
};

use pwf_models::{
    change::BoxName,
    project::{HomeDirectory, ProjectId},
};
use pwf_wire::replication::ReplicaEntries;

pub mod get_replica_state;
pub mod local_changes;
pub mod merge;
pub mod merge_peer_replica;

/// This box's versioned registry state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalReplica {
    pub entries: ReplicaEntries,
    pub task_sequences: BTreeMap<ProjectId, u16>,
    pub first_synced_peers: BTreeSet<BoxName>,
}

/// Writes a path below `home` in the `~/` form that every box resolves against its own home
/// directory; other paths are returned unchanged.
#[must_use]
pub fn home_relative_path(path: &str, home: &HomeDirectory) -> String {
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return path.to_string();
    }
    let Ok(remainder) = candidate.strip_prefix(home.as_path()) else {
        return path.to_string();
    };
    let parts = remainder
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>();
    match parts {
        Some(parts) if !parts.is_empty() => format!("~/{}", parts.join("/")),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn paths_below_home_use_the_home_relative_form() {
        let home = HomeDirectory::new(PathBuf::from("/home/someone"));
        for (path, expected) in [
            ("/home/someone/projects/tasks", "~/projects/tasks"),
            ("/home/someone//projects/tasks/", "~/projects/tasks"),
            ("~/projects/tasks", "~/projects/tasks"),
            ("/home/someone", "/home/someone"),
            ("/home/someone-else/tasks", "/home/someone-else/tasks"),
            ("/srv/tasks", "/srv/tasks"),
            ("relative/tasks", "relative/tasks"),
        ] {
            assert_eq!(home_relative_path(path, &home), expected, "{path}");
        }
    }
}
