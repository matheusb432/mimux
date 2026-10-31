use std::{ops::Range, path::Path, sync::Arc};

use mimux_models::{
    SessionName,
    files::AbsolutePath,
    terminal::{TerminalCell, TerminalPathKind, TerminalRowCells},
};
use thiserror::Error;

use super::quick_read::{
    get_terminal_quick_read_policy::{self, GetTerminalQuickReadPolicy},
    home_relative, normalize_absolute_path,
};
use crate::ports::{FileSystemProbe, TerminalClient, TerminalClientError, app_db::AppDb};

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
/// pane under the cell. Files must pass the session's project quick-read policy; folders resolve
/// unless that project disables quick-read. Anything else, including a missing path, resolves to
/// nothing.
#[cqrsy::query]
pub async fn execute(
    query: ResolveTerminalPath,
    db: &impl AppDb,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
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
        directory.as_path().join(candidate)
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
