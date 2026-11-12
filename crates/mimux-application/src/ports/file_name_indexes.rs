use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use mimux_models::files::file_name_index::FileNameIndex;

/// Lists the files beneath folders and keeps a bounded number of their indexes.
pub trait FileNameIndexes: Send + Sync + 'static {
    /// The index last listed for `root`, while it is kept.
    fn cached(&self, root: &Path) -> Option<FileNameIndexSnapshot>;

    /// Lists the files beneath `root` within `bounds` and keeps their index. A call that waits on
    /// another listing of `root` returns that listing instead of starting its own.
    fn relist(&self, root: &Path, bounds: FileListingBounds) -> FileNameIndexSnapshot;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileListingBounds {
    /// The depth of the deepest entry a listing reads, where those directly in its folder lie at
    /// depth one.
    pub depth_max: usize,
    pub entries_max: usize,
    pub elapsed_max: Duration,
}

#[derive(Clone, Debug)]
pub struct FileNameIndexSnapshot {
    pub index: Arc<FileNameIndex>,
    pub listed_at: Instant,
    pub listing_elapsed: Duration,
}
