use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalDimensions {
    columns: u16,
    rows: u16,
}

impl Default for TerminalDimensions {
    /// Uses the conventional terminal size until a visible renderer can be measured.
    fn default() -> Self {
        Self {
            columns: 80,
            rows: 24,
        }
    }
}

impl TerminalDimensions {
    /// Constructs non-zero dimensions representable by the PTY adapter.
    pub fn try_new(columns: u32, rows: u32) -> Result<Self, TerminalDimensionsError> {
        Ok(Self {
            columns: u16::try_from(columns)
                .ok()
                .filter(|columns| *columns > 0)
                .ok_or(TerminalDimensionsError)?,
            rows: u16::try_from(rows)
                .ok()
                .filter(|rows| *rows > 0)
                .ok_or(TerminalDimensionsError)?,
        })
    }

    #[must_use]
    pub const fn columns(self) -> u16 {
        self.columns
    }

    #[must_use]
    pub const fn rows(self) -> u16 {
        self.rows
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("terminal dimensions must be non-zero 16-bit values")]
pub struct TerminalDimensionsError;
