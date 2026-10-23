use thiserror::Error;

use crate::geometry::{GridSize, ViewportPosition};

/// A failed engine operation.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum EngineError {
    #[error("the terminal engine ran out of memory while trying to {operation}")]
    OutOfMemory { operation: &'static str },
    #[error("libghostty-vt rejected the request to {operation}")]
    Rejected { operation: &'static str },
    #[error(
        "cell {column},{row} is outside the {columns}x{rows} viewport",
        column = position.column,
        row = position.row,
        columns = grid.columns(),
        rows = grid.rows()
    )]
    OutsideViewport {
        position: ViewportPosition,
        grid: GridSize,
    },
}

pub(crate) trait UpstreamResultExt<T> {
    fn during(self, operation: &'static str) -> Result<T, EngineError>;
}

impl<T> UpstreamResultExt<T> for libghostty_vt::error::Result<T> {
    fn during(self, operation: &'static str) -> Result<T, EngineError> {
        self.map_err(|error| match error {
            libghostty_vt::Error::OutOfMemory => EngineError::OutOfMemory { operation },
            _ => EngineError::Rejected { operation },
        })
    }
}
