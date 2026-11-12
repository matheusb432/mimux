use std::{
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use mimux_models::{
    SessionName,
    files::{AbsolutePath, FilePathSuffix, file_name_index::FileNameMatch},
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use thiserror::Error;

use super::quick_read::{
    get_terminal_quick_read_policy::{self, GetTerminalQuickReadPolicy},
    home_relative, normalize_absolute_path,
};
use crate::ports::{
    FileListingBounds, FileNameIndexSnapshot, FileNameIndexes, FileSystemProbe, TerminalClient,
    TerminalClientError, app_db::AppDb,
};

/// Bounds a listing of a pane's directory, whose index then finds the files later names name.
const PANE_FILE_LISTING_BOUNDS: FileListingBounds = FileListingBounds {
    depth_max: 16,
    entries_max: 100_000,
    elapsed_max: Duration::from_secs(2),
};
/// How old a directory's index grows before a name it finds no file for lists the directory again.
const PANE_FILE_INDEX_AGE_MAX_MISSING: Duration = Duration::from_secs(1);
/// How old a directory's index grows before any name lists the directory again, which updates
/// which files are being worked on.
const PANE_FILE_INDEX_AGE_MAX_FOUND: Duration = Duration::from_secs(30);
/// How many listings' time an index is kept at least, so pointing at names spends at most a
/// tenth of the time listing a slow directory.
const PANE_FILE_INDEX_AGE_MIN_LISTINGS: u32 = 10;

#[derive(Debug)]
pub struct ResolveTerminalPath {
    pub session_name: SessionName,
    pub row_cells: TerminalRowCells,
    /// The cell under the pointer, whose column picks the token in `row_cells`.
    pub cell: TerminalCell,
}

#[derive(Debug, Eq, PartialEq)]
pub struct ResolvedTerminalPath {
    pub path: AbsolutePath,
    pub kind: TerminalPathKind,
    /// The token's columns in the row.
    pub columns: Range<u16>,
}

#[derive(Debug, Error)]
pub enum ResolveTerminalPathError {
    #[error("inspecting the terminal's panes")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal inspection worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Resolves the path-shaped token under a cell of a session's row on this machine: as an
/// absolute path, under the home directory for `~/`, or else from the working directory of the
/// pane under the cell. A relative token naming nothing there, such as a file an agent names
/// without its folder, resolves to the existing file beneath that directory whose path ends with
/// it and that [`FileNameMatch::from_matches`] ranks first in the directory's kept index. Files
/// must pass the session's project quick-read policy; folders
/// resolve unless that project disables quick-read. Anything else, including a missing path,
/// resolves to nothing.
#[cqrsy::query]
pub async fn execute(
    query: ResolveTerminalPath,
    db: &impl AppDb,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
    file_name_indexes: &impl FileNameIndexes,
) -> Result<Option<ResolvedTerminalPath>, ResolveTerminalPathError> {
    let ResolveTerminalPath {
        session_name,
        row_cells,
        cell,
    } = query;
    let Some(token) = row_cells.path_token_at(cell.column) else {
        return Ok(None);
    };
    let policy = get_terminal_quick_read_policy::execute(
        GetTerminalQuickReadPolicy {
            session_name: session_name.clone(),
        },
        db,
    )
    .await?;
    if !policy.allows_directories() {
        return Ok(None);
    }
    let candidate = Path::new(token.as_str());
    let path = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else if let Some(home_relative) = home_relative(token.as_str()) {
        let Some(home) = file_system.home_dir() else {
            return Ok(None);
        };
        home.join(home_relative)
    } else {
        let directory = tokio::task::spawn_blocking(move || {
            terminal.cell_working_directory(&session_name, cell)
        })
        .await
        .map_err(ResolveTerminalPathError::Worker)?
        .map_err(ResolveTerminalPathError::Terminal)?;
        let Some(directory) = directory else {
            return Ok(None);
        };
        let path = directory.as_path().join(candidate);
        if file_system.metadata(&path).is_ok() {
            path
        } else if let Some(path) = token.file_path_suffix().and_then(|suffix| {
            find_named_file(file_name_indexes, file_system, directory.as_path(), &suffix)
        }) {
            path
        } else {
            return Ok(None);
        }
    };
    let Some(path) = normalize_absolute_path(&path) else {
        return Ok(None);
    };
    let Ok(metadata) = file_system.metadata(&path) else {
        return Ok(None);
    };
    let kind = if metadata.is_dir {
        TerminalPathKind::Directory
    } else if metadata.is_file && policy.allows(&path) {
        TerminalPathKind::File
    } else {
        return Ok(None);
    };
    Ok(Some(ResolvedTerminalPath {
        path: AbsolutePath::try_new(path).map_err(anyhow::Error::from)?,
        kind,
        columns: token.columns(),
    }))
}

/// Finds the file `suffix` names beneath `root` in its kept index, listing `root` again first when
/// the index is too old for what it finds.
fn find_named_file(
    file_name_indexes: &impl FileNameIndexes,
    file_system: &impl FileSystemProbe,
    root: &Path,
    suffix: &FilePathSuffix,
) -> Option<PathBuf> {
    if let Some(snapshot) = file_name_indexes.cached(root) {
        let found = find_existing_file(&snapshot, file_system, root, suffix);
        if !is_index_too_old(&snapshot, found.is_some(), Instant::now()) {
            return found;
        }
    }
    let snapshot = file_name_indexes.relist(root, PANE_FILE_LISTING_BOUNDS);
    find_existing_file(&snapshot, file_system, root, suffix)
}

/// Ranks the indexed files `suffix` names that still exist, so a file deleted since the listing
/// neither opens nor ties with another.
fn find_existing_file(
    snapshot: &FileNameIndexSnapshot,
    file_system: &impl FileSystemProbe,
    root: &Path,
    suffix: &FilePathSuffix,
) -> Option<PathBuf> {
    let existing = snapshot.index.matches(suffix).filter(|file| {
        file_system
            .metadata(&root.join(&file.relative_path))
            .is_ok_and(|metadata| metadata.is_file)
    });
    match FileNameMatch::from_matches(existing) {
        FileNameMatch::Found(relative_path) => Some(root.join(relative_path)),
        FileNameMatch::Ambiguous | FileNameMatch::Missing => None,
    }
}

fn is_index_too_old(snapshot: &FileNameIndexSnapshot, is_found: bool, now: Instant) -> bool {
    let age = now.saturating_duration_since(snapshot.listed_at);
    let age_max = if is_found {
        PANE_FILE_INDEX_AGE_MAX_FOUND
    } else {
        PANE_FILE_INDEX_AGE_MAX_MISSING
    };
    age >= age_max.max(snapshot.listing_elapsed * PANE_FILE_INDEX_AGE_MIN_LISTINGS)
}

#[cfg(test)]
mod tests {
    use mimux_models::files::file_name_index::FileNameIndex;

    use super::*;

    #[test]
    fn indexes_relist_once_older_than_their_age_bound_and_ten_listings() {
        let listed_at = Instant::now();
        let snapshot = |listing_elapsed| FileNameIndexSnapshot {
            index: Arc::new(FileNameIndex::default()),
            listed_at,
            listing_elapsed,
        };
        let too_old = |snapshot: &FileNameIndexSnapshot, is_found, age_ms| {
            is_index_too_old(
                snapshot,
                is_found,
                listed_at + Duration::from_millis(age_ms),
            )
        };
        let quick = snapshot(Duration::from_millis(30));
        assert!(!too_old(&quick, false, 999));
        assert!(too_old(&quick, false, 1_000));
        assert!(!too_old(&quick, true, 29_999));
        assert!(too_old(&quick, true, 30_000));
        let slow = snapshot(Duration::from_millis(500));
        assert!(!too_old(&slow, false, 4_999));
        assert!(too_old(&slow, false, 5_000));
    }
}
