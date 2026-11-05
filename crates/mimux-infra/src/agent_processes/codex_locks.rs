//! Codex's thread writer locks: a Codex process that has a thread loaded holds an exclusive
//! `flock` on `<home>/thread-writer-locks/<thread>.lock`, which the kernel releases when the
//! process exits. A lock is read as held from the kernel's lock table rather than by trying to
//! take it, since a probe that took it, however briefly, could keep a Codex process starting at
//! that moment from its own thread.

use std::{collections::HashMap, path::PathBuf};
#[cfg(target_os = "linux")]
use std::{collections::HashSet, path::Path};

use mimux_models::agents::{AgentConversationId, AgentProcessLiveness};

#[cfg(target_os = "linux")]
const LOCKS_DIRECTORY_NAME: &str = "thread-writer-locks";
#[cfg(target_os = "linux")]
const LOCK_TABLE_PATH: &str = "/proc/locks";
/// Bounds the lock table read; a table cut short could miss a held lock, so none is read.
#[cfg(target_os = "linux")]
const LOCK_TABLE_BYTES_MAX: u64 = 4 << 20;

/// Whether a Codex process holds each of `conversations`, by its lock in any of `homes`: running
/// while one holds it, gone once its lock is there and free in every home, and absent when no
/// home has its lock, since a Codex that keeps none says nothing.
#[must_use]
pub fn codex_thread_liveness<'a>(
    homes: &[PathBuf],
    conversations: impl IntoIterator<Item = &'a AgentConversationId>,
) -> HashMap<AgentConversationId, AgentProcessLiveness> {
    #[cfg(target_os = "linux")]
    {
        let held = read_lock_table().map(|table| held_inodes(&table));
        liveness_in(homes, conversations, held.as_ref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (homes, conversations);
        HashMap::new()
    }
}

/// The liveness of each conversation's locks in `homes`, given the inodes the lock table holds
/// locks on, or `None` when it could not be read.
#[cfg(target_os = "linux")]
fn liveness_in<'a>(
    homes: &[PathBuf],
    conversations: impl IntoIterator<Item = &'a AgentConversationId>,
    held: Option<&HashSet<u64>>,
) -> HashMap<AgentConversationId, AgentProcessLiveness> {
    conversations
        .into_iter()
        .filter_map(|conversation| {
            // Conversation IDs are letters, digits, hyphens, and underscores: one path component.
            let lock = format!("{conversation}.lock");
            let records: Vec<_> = homes
                .iter()
                .filter_map(|home| {
                    lock_liveness(&home.join(LOCKS_DIRECTORY_NAME).join(&lock), held)
                })
                .collect();
            (!records.is_empty()).then(|| {
                (
                    conversation.clone(),
                    AgentProcessLiveness::combined(records),
                )
            })
        })
        .collect()
}

/// What the lock at `path` says, or `None` when there is none.
#[cfg(target_os = "linux")]
fn lock_liveness(path: &Path, held: Option<&HashSet<u64>>) -> Option<AgentProcessLiveness> {
    use std::os::unix::fs::MetadataExt as _;

    let inode = match std::fs::metadata(path) {
        Ok(metadata) => metadata.ino(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => return Some(AgentProcessLiveness::Unknown),
    };
    Some(match held {
        Some(held) if held.contains(&inode) => AgentProcessLiveness::Running,
        Some(_) => AgentProcessLiveness::Gone,
        None => AgentProcessLiveness::Unknown,
    })
}

/// The kernel's lock table, or `None` when it cannot be read whole.
#[cfg(target_os = "linux")]
fn read_lock_table() -> Option<String> {
    use std::io::Read as _;

    let mut table = String::new();
    std::fs::File::open(LOCK_TABLE_PATH)
        .ok()?
        .take(LOCK_TABLE_BYTES_MAX + 1)
        .read_to_string(&mut table)
        .ok()?;
    u64::try_from(table.len())
        .is_ok_and(|length| length <= LOCK_TABLE_BYTES_MAX)
        .then_some(table)
}

/// The inodes the lock table's held locks are on, of any kind, from lines such as
/// `1: FLOCK  ADVISORY  WRITE 1592369 00:2a:918592 0 EOF`; a `->` line waits for a lock and holds
/// none. Inodes are matched without their device, which a stacked filesystem such as btrfs
/// names differently here than to `stat`; an inode locked on another device only keeps a thread
/// running.
#[cfg(target_os = "linux")]
fn held_inodes(table: &str) -> HashSet<u64> {
    let is_hex = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_hexdigit());
    table
        .lines()
        .filter(|line| !line.split_whitespace().any(|field| field == "->"))
        .filter_map(|line| {
            line.split_whitespace().find_map(|field| {
                let mut parts = field.split(':');
                let (major, minor, inode) = (parts.next()?, parts.next()?, parts.next()?);
                (parts.next().is_none() && is_hex(major) && is_hex(minor))
                    .then(|| inode.parse().ok())
                    .flatten()
            })
        })
        .collect()
}

#[cfg(all(test, target_os = "linux"))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use std::os::unix::fs::MetadataExt as _;

    use super::*;

    fn conversation(raw: &str) -> AgentConversationId {
        AgentConversationId::try_new(raw.to_owned()).unwrap()
    }

    fn lock(home: &Path, raw: &str) -> std::fs::File {
        let directory = home.join(LOCKS_DIRECTORY_NAME);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::File::create(directory.join(format!("{raw}.lock"))).unwrap()
    }

    #[test]
    fn the_lock_table_holds_the_inodes_of_every_held_lock_but_not_of_waiters() {
        let table = "1: FLOCK  ADVISORY  WRITE 1775546 00:3d:34795 0 EOF\n\
                     1: -> FLOCK  ADVISORY  WRITE 1775600 00:3d:34796 0 EOF\n\
                     2: POSIX  ADVISORY  READ 540409 103:05:1449882 128 128\n\
                     3: OFDLCK ADVISORY  WRITE -1 fd:01:77 0 EOF\n\
                     garbled line\n\
                     4: FLOCK  ADVISORY  WRITE 1 zz:01:12 0 EOF\n";
        assert_eq!(held_inodes(table), HashSet::from([34_795, 1_449_882, 77]));
    }

    #[test]
    fn a_thread_runs_while_any_home_holds_its_lock_and_is_gone_once_every_lock_is_free() {
        let root = tempfile::tempdir().unwrap();
        let (main, account) = (root.path().join(".codex"), root.path().join(".codex-work"));
        let homes = [main.clone(), account.clone()];
        let held_here = lock(&main, "held").metadata().unwrap().ino();
        lock(&account, "held");
        lock(&main, "free");
        lock(&account, ".coordination");
        let threads = [
            conversation("held"),
            conversation("free"),
            conversation("unrecorded"),
        ];

        let liveness = liveness_in(&homes, &threads, Some(&HashSet::from([held_here])));
        assert_eq!(
            liveness,
            HashMap::from([
                (conversation("held"), AgentProcessLiveness::Running),
                (conversation("free"), AgentProcessLiveness::Gone),
            ])
        );
        let unreadable = liveness_in(&homes, &threads, None);
        assert_eq!(
            unreadable,
            HashMap::from([
                (conversation("held"), AgentProcessLiveness::Unknown),
                (conversation("free"), AgentProcessLiveness::Unknown),
            ])
        );
    }

    #[test]
    fn a_flock_this_process_holds_reads_as_a_running_thread_from_the_kernels_table() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join(".codex");
        let file = lock(&home, "loaded");
        file.lock().unwrap();
        let liveness = codex_thread_liveness(&[home], &[conversation("loaded")]);
        file.unlock().unwrap();
        assert_eq!(
            liveness,
            HashMap::from([(conversation("loaded"), AgentProcessLiveness::Running)])
        );
    }
}
