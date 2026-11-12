use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use mimux_application::ports::{FileListingBounds, FileNameIndexSnapshot, FileNameIndexes};
use mimux_models::files::file_name_index::FileNameIndex;

use super::file_listing::FileLister;

/// Bounds the folders whose indexes are kept, each up to a listing's entry bound.
const FOLDERS_KEPT_MAX: usize = 8;

/// Keeps the file-name indexes of the folders listed last.
#[derive(Default)]
pub struct CachedFileNameIndexes {
    lister: FileLister,
    /// Least recently used first.
    folders: Mutex<Vec<(PathBuf, Arc<FolderIndex>)>>,
}

#[derive(Default)]
struct FolderIndex {
    /// Held while listing, so concurrent relists of a folder list it once.
    listing: Mutex<()>,
    kept: Mutex<KeptIndex>,
}

#[derive(Default)]
struct KeptIndex {
    snapshot: Option<FileNameIndexSnapshot>,
    /// Counts listings, so a relist that waited on another can tell one finished meanwhile.
    listings: u64,
}

impl CachedFileNameIndexes {
    fn folder_index(&self, root: &Path) -> Arc<FolderIndex> {
        let mut folders = lock(&self.folders);
        let kept = folders
            .iter()
            .position(|(folder, _)| folder == root)
            .map(|position| folders.remove(position));
        let (folder, index) = kept.unwrap_or_else(|| (root.to_path_buf(), Arc::default()));
        folders.push((folder, Arc::clone(&index)));
        if folders.len() > FOLDERS_KEPT_MAX {
            folders.remove(0);
        }
        index
    }
}

impl FileNameIndexes for CachedFileNameIndexes {
    fn cached(&self, root: &Path) -> Option<FileNameIndexSnapshot> {
        let index = lock(&self.folders)
            .iter()
            .find(|(folder, _)| folder == root)
            .map(|(_, index)| Arc::clone(index))?;
        lock(&index.kept).snapshot.clone()
    }

    fn relist(&self, root: &Path, bounds: FileListingBounds) -> FileNameIndexSnapshot {
        let index = self.folder_index(root);
        let listings_seen = lock(&index.kept).listings;
        let _listing = lock(&index.listing);
        {
            let kept = lock(&index.kept);
            if kept.listings != listings_seen
                && let Some(snapshot) = &kept.snapshot
            {
                return snapshot.clone();
            }
        }
        let listed_at = Instant::now();
        let listing = self.lister.list_files(root, bounds);
        let listing_elapsed = listed_at.elapsed();
        tracing::debug!(
            root = %root.display(),
            files = listing.files.len(),
            truncated = listing.is_truncated,
            elapsed_ms = listing_elapsed.as_millis(),
            "listed a folder's files"
        );
        let snapshot = FileNameIndexSnapshot {
            index: Arc::new(FileNameIndex::new(listing.files)),
            listed_at,
            listing_elapsed,
        };
        let mut kept = lock(&index.kept);
        kept.snapshot = Some(snapshot.clone());
        kept.listings += 1;
        snapshot
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use mimux_models::files::{FilePathSuffix, file_name_index::FileNameMatch};

    fn find<'snapshot>(
        snapshot: &'snapshot FileNameIndexSnapshot,
        suffix: &FilePathSuffix,
    ) -> FileNameMatch<'snapshot> {
        FileNameMatch::from_matches(snapshot.index.matches(suffix).collect::<Vec<_>>())
    }

    use super::*;

    const BOUNDS: FileListingBounds = FileListingBounds {
        depth_max: 8,
        entries_max: 1_000,
        elapsed_max: Duration::from_secs(10),
    };

    #[test]
    fn relists_replace_the_kept_index_and_only_the_last_folders_stay() {
        let folders = (0..=FOLDERS_KEPT_MAX)
            .map(|_| tempfile::tempdir().unwrap())
            .collect::<Vec<_>>();
        let indexes = CachedFileNameIndexes::default();
        let first = folders[0].path();
        assert!(indexes.cached(first).is_none());

        let suffix = FilePathSuffix::try_new("add.sql".into()).unwrap();
        let empty = indexes.relist(first, BOUNDS);
        assert_eq!(find(&empty, &suffix), FileNameMatch::Missing);
        std::fs::create_dir(first.join("db")).unwrap();
        std::fs::write(first.join("db/add.sql"), "").unwrap();
        let cached = indexes.cached(first).unwrap();
        assert_eq!(find(&cached, &suffix), FileNameMatch::Missing);
        let relisted = indexes.relist(first, BOUNDS);
        assert_eq!(
            find(&relisted, &suffix),
            FileNameMatch::Found(Path::new("db/add.sql"))
        );

        for folder in &folders[1..] {
            indexes.relist(folder.path(), BOUNDS);
        }
        assert!(indexes.cached(first).is_none());
        assert!(indexes.cached(folders[1].path()).is_some());
    }
}
