//! Where mimux-server writes its structured log.

use std::path::{Path, PathBuf};

/// The structured log mimux-server writes beneath a state root.
///
/// The server selects the root; clients that report the log apply an installed server's
/// selection. Each caller looks up its own platform directories.
pub struct ServerLogFile;

impl ServerLogFile {
    /// The current segment's file name; rotated segments sit beside it.
    pub const NAME: &'static str = "mimux-server.jsonl";

    /// The log directory's name inside the server's state directory.
    pub const DIRECTORY_NAME: &'static str = "logs";

    /// The log directory beneath `state_root`.
    #[must_use]
    pub fn directory_in(state_root: &Path) -> PathBuf {
        state_root.join("mimux").join(Self::DIRECTORY_NAME)
    }
}
