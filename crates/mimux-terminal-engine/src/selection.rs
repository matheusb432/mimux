use libghostty_vt::{
    alloc::Bytes,
    fmt::Format,
    screen::GridRef,
    selection::{FormatOptions, SelectLineOptions, SelectWordOptions, Selection},
    terminal::{Point, PointCoordinate},
};

use crate::{
    engine::TerminalEngine,
    error::{EngineError, UpstreamResultExt as _},
    geometry::{ScreenPosition, ViewportPosition},
};

/// How a selection between two cells covers the rows between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionShape {
    /// Reading order: from the start cell to the end of its row, whole rows, then to the end cell.
    Linear,
    /// The rectangle with the two cells at opposite corners.
    Rectangle,
}

impl TerminalEngine {
    /// Selects the word under `at`; returns whether there was a word to select.
    pub fn select_word(&mut self, at: ViewportPosition) -> Result<bool, EngineError> {
        let grid_ref = self.viewport_grid_ref(at)?;
        let selection = self
            .terminal
            .select_word(SelectWordOptions::new(grid_ref))
            .during("select a word")?;
        self.install_selection(selection.as_ref())
    }

    /// Selects the soft-wrapped line under `at`; returns whether there was a line to select.
    pub fn select_line(&mut self, at: ViewportPosition) -> Result<bool, EngineError> {
        let grid_ref = self.viewport_grid_ref(at)?;
        let selection = self
            .terminal
            .select_line(SelectLineOptions::new(grid_ref))
            .during("select a line")?;
        self.install_selection(selection.as_ref())
    }

    /// Selects every cell with content, including scrollback.
    pub fn select_all(&mut self) -> Result<bool, EngineError> {
        let selection = self.terminal.select_all().during("select everything")?;
        self.install_selection(selection.as_ref())
    }

    /// Selects from `start` to `end`, both inclusive, in either order.
    pub fn select_viewport_range(
        &mut self,
        start: ViewportPosition,
        end: ViewportPosition,
        shape: SelectionShape,
    ) -> Result<(), EngineError> {
        let start = self.viewport_grid_ref(start)?;
        let end = self.viewport_grid_ref(end)?;
        let selection = Selection::new(start, end, shape == SelectionShape::Rectangle);
        self.install_selection(Some(&selection)).map(drop)
    }

    /// Selects a linear range of the screen, such as a [`SearchMatch`](crate::SearchMatch).
    pub fn select_screen_range(
        &mut self,
        start: ScreenPosition,
        end: ScreenPosition,
    ) -> Result<(), EngineError> {
        let start = self.screen_grid_ref(start)?;
        let end = self.screen_grid_ref(end)?;
        let selection = Selection::new(start, end, false);
        self.install_selection(Some(&selection)).map(drop)
    }

    pub fn has_selection(&self) -> Result<bool, EngineError> {
        Ok(self
            .terminal
            .selection()
            .during("read the selection")?
            .is_some())
    }

    pub fn clear_selection(&mut self) -> Result<(), EngineError> {
        self.terminal
            .set_selection(None)
            .during("clear the selection")?;
        Ok(())
    }

    /// The selected text with soft wraps joined and trailing blanks trimmed, if anything is
    /// selected.
    pub fn selection_text(&self) -> Result<Option<String>, EngineError> {
        let bytes = self.selection_bytes()?;
        Ok(bytes.map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }

    /// The formatted bytes [`Self::selection_text`] decodes.
    pub(crate) fn selection_bytes(&self) -> Result<Option<Bytes<'static>>, EngineError> {
        let options = FormatOptions::new()
            .with_emit_format(Format::Plain)
            .with_unwrap(true)
            .with_trim(true);
        self.terminal
            .format_selection_alloc(None, options)
            .during("copy the selection")
    }

    fn install_selection(&self, selection: Option<&Selection<'_>>) -> Result<bool, EngineError> {
        self.terminal
            .set_selection(selection)
            .during("install the selection")?;
        Ok(selection.is_some())
    }

    pub(crate) fn viewport_grid_ref(
        &self,
        position: ViewportPosition,
    ) -> Result<GridRef<'_>, EngineError> {
        let grid = self.layout().grid;
        if !grid.contains(position) {
            return Err(EngineError::OutsideViewport { position, grid });
        }
        self.terminal
            .grid_ref(Point::Viewport(PointCoordinate {
                x: position.column,
                y: u32::from(position.row),
            }))
            .during("locate a viewport cell")
    }

    pub(crate) fn screen_grid_ref(
        &self,
        position: ScreenPosition,
    ) -> Result<GridRef<'_>, EngineError> {
        self.terminal
            .grid_ref(Point::Screen(PointCoordinate {
                x: position.column,
                y: position.row,
            }))
            .during("locate a screen cell")
    }
}
