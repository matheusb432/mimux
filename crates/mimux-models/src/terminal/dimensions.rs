use std::num::NonZeroU16;

use thiserror::Error;

/// A grid received from a peer can require the renderer to allocate a full screen of cells.
const RENDERER_CELLS_MAX: u32 = 1_048_576;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalDimensions {
    columns: NonZeroU16,
    rows: NonZeroU16,
}

impl Default for TerminalDimensions {
    /// Uses the conventional terminal size until a visible renderer can be measured.
    fn default() -> Self {
        Self {
            columns: const { NonZeroU16::new(80).unwrap() },
            rows: const { NonZeroU16::new(24).unwrap() },
        }
    }
}

impl TerminalDimensions {
    /// Constructs non-zero dimensions representable by the PTY adapter.
    pub fn try_new(columns: u32, rows: u32) -> Result<Self, TerminalDimensionsError> {
        Ok(Self {
            columns: u16::try_from(columns)
                .ok()
                .and_then(NonZeroU16::new)
                .ok_or(TerminalDimensionsError)?,
            rows: u16::try_from(rows)
                .ok()
                .and_then(NonZeroU16::new)
                .ok_or(TerminalDimensionsError)?,
        })
    }

    #[must_use]
    pub const fn columns(self) -> u16 {
        self.columns.get()
    }

    #[must_use]
    pub const fn rows(self) -> u16 {
        self.rows.get()
    }

    #[must_use]
    pub const fn columns_nonzero(self) -> NonZeroU16 {
        self.columns
    }

    #[must_use]
    pub const fn rows_nonzero(self) -> NonZeroU16 {
        self.rows
    }

    #[must_use]
    pub const fn fits_renderer(self) -> bool {
        self.columns() as u32 * self.rows() as u32 <= RENDERER_CELLS_MAX
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("terminal dimensions must be non-zero 16-bit values")]
pub struct TerminalDimensionsError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_grid_limits_the_total_number_of_cells() {
        assert!(
            TerminalDimensions::try_new(2048, 512)
                .unwrap()
                .fits_renderer()
        );
        assert!(
            !TerminalDimensions::try_new(2048, 513)
                .unwrap()
                .fits_renderer()
        );
        assert!(
            !TerminalDimensions::try_new(65535, 65535)
                .unwrap()
                .fits_renderer()
        );
    }
}
