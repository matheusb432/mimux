use std::{fmt, str::FromStr};

use mimux_wire::terminal::TerminalDimensions;

use super::terminal_settings::terminal_settings_model::TerminalFontSize;
use crate::shared::browser_storage::BrowserStorageKey;

/// Sessions restored before any terminal is shown attach at the grid of the previous launch.
pub(in crate::views::terminal) const TERMINAL_GRID_STORAGE_KEY: BrowserStorageKey<TerminalGrid> =
    BrowserStorageKey::new("terminal.grid");

/// Dimensions the visible terminal fitted at one font size.
///
/// Every session shares the viewport, so hidden sessions attach at the size they will display.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::views::terminal) struct TerminalGrid {
    pub font_size: TerminalFontSize,
    pub dimensions: TerminalDimensions,
}

impl fmt::Display for TerminalGrid {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}x{}",
            self.font_size.as_px(),
            self.dimensions.columns(),
            self.dimensions.rows()
        )
    }
}

impl FromStr for TerminalGrid {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (font_size, dimensions) = value.split_once(':').ok_or(())?;
        let (columns, rows) = dimensions.split_once('x').ok_or(())?;
        let font_size =
            TerminalFontSize::new(font_size.parse().map_err(|_| ())?).map_err(|_| ())?;
        let dimensions = TerminalDimensions::try_new(
            columns.parse().map_err(|_| ())?,
            rows.parse().map_err(|_| ())?,
        )
        .map_err(|_| ())?;
        Ok(Self {
            font_size,
            dimensions,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_grid_round_trips_and_rejects_invalid_text() {
        let grid = TerminalGrid {
            font_size: TerminalFontSize::new(13).unwrap(),
            dimensions: TerminalDimensions::try_new(52, 31).unwrap(),
        };
        assert_eq!(grid.to_string().parse::<TerminalGrid>(), Ok(grid));
        for invalid in [
            "",
            "13",
            "13:52",
            "13:52x0",
            "99:52x31",
            "13:x31",
            "13:52x31x2",
        ] {
            assert_eq!(invalid.parse::<TerminalGrid>(), Err(()), "{invalid}");
        }
    }
}
