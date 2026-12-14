//! A Codex process holds an exclusive `flock` while it has a thread loaded. Reading the kernel's
//! lock table avoids taking the lock, which could block Codex from loading the thread.

#[cfg(target_os = "linux")]
use std::{collections::HashSet, sync::Arc};
use std::{
    io,
    path::{Path, PathBuf},
};

/// `CODEX_HOME` when it is absolute, else `~/.codex`.
#[must_use]
pub fn default_codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .or_else(|| {
            std::env::home_dir()
                .filter(|home| !home.as_os_str().is_empty())
                .map(|home| home.join(".codex"))
        })
}

/// One snapshot of the Linux lock table, shared across threads and Codex homes.
pub struct CodexLocks {
    #[cfg(target_os = "linux")]
    held: Result<HashSet<u64>, Arc<io::Error>>,
}

impl CodexLocks {
    /// Retains a read failure so missing lock files can still be identified.
    #[must_use]
    pub fn read() -> Self {
        Self {
            #[cfg(target_os = "linux")]
            held: read_lock_table().map_err(Arc::new),
        }
    }

    /// Whether the snapshot shows a holder for this thread's writer lock. Returns `None`
    /// if there is no lock file or the platform does not expose the Linux lock table.
    ///
    /// # Errors
    ///
    /// Returns `InvalidInput` for an empty ID or characters outside ASCII letters, digits,
    /// hyphens and underscores. An inaccessible file or incomplete snapshot leaves the lock
    /// state unknown and returns an error.
    pub fn is_held(&self, home: &Path, thread: &str) -> io::Result<Option<bool>> {
        if thread.is_empty()
            || !thread
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid Codex thread ID",
            ));
        }
        #[cfg(target_os = "linux")]
        {
            let directory = home.join("thread-writer-locks");
            self.lock_is_held(&directory.join(format!("{thread}.lock")))
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = home;
            Ok(None)
        }
    }

    #[cfg(target_os = "linux")]
    fn lock_is_held(&self, path: &Path) -> io::Result<Option<bool>> {
        use std::os::unix::fs::MetadataExt as _;

        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "expected a Codex lock file",
            ));
        }
        let held = self
            .held
            .as_ref()
            .map_err(|error| io::Error::new(error.kind(), Arc::clone(error)))?;
        Ok(Some(held.contains(&metadata.ino())))
    }
}

#[cfg(target_os = "linux")]
fn read_lock_table() -> io::Result<HashSet<u64>> {
    use std::io::Read as _;

    const LOCK_TABLE_BYTES_MAX: u64 = 4 << 20;

    let mut table = String::new();
    std::fs::File::open("/proc/locks")?
        .take(LOCK_TABLE_BYTES_MAX + 1)
        .read_to_string(&mut table)?;
    // A truncated table could make a held lock appear free.
    if table.len() as u64 > LOCK_TABLE_BYTES_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Linux lock table exceeds read limit",
        ));
    }
    Ok(held_inodes(&table))
}

/// A `->` line represents a waiter. Filesystems such as btrfs can report a different device
/// to `stat` than to the lock table. Matching by inode can conservatively count a lock on
/// another device.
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
mod tests {
    use super::*;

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
    fn unsafe_thread_names_are_rejected_before_lookup() {
        let locks = CodexLocks::read();
        for name in [
            "",
            ".",
            "..",
            ".coordination",
            "../thread",
            "/thread",
            "a/b",
            r"a\b",
            "a\0b",
        ] {
            assert_eq!(
                locks.is_held(Path::new("."), name).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{name:?}"
            );
        }
    }

    #[test]
    fn unreadable_table_leaves_existing_locks_unknown_and_missing_locks_absent() {
        let locks = CodexLocks {
            held: Err(Arc::new(io::ErrorKind::PermissionDenied.into())),
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            locks
                .lock_is_held(&root.join("Cargo.toml"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(locks.is_held(root, "no-such-thread").unwrap(), None);
    }
}
