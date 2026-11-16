//! What a link click reads at a viewport cell: the hyperlink a program attached to it (OSC 8) and
//! the text its row shows.

use libghostty_vt::{
    fmt::Format,
    selection::{FormatOptions, Selection},
};

use crate::{
    engine::TerminalEngine,
    error::{EngineError, UpstreamResultExt as _},
    geometry::ViewportPosition,
};

/// Room for the hyperlinks most programs write, read in one pass.
const HYPERLINK_BYTES_FIRST: usize = 256;
/// Bounds the room a longer hyperlink takes; a cell holding a longer one reads as having none.
const HYPERLINK_BYTES_MAX: usize = 64 * 1024;

impl TerminalEngine {
    /// The destination of the hyperlink a program attached to the cell at `at` (OSC 8); `None`
    /// without one, or for one longer than the engine reads.
    pub fn hyperlink_at(&self, at: ViewportPosition) -> Result<Option<String>, EngineError> {
        let grid_ref = self.viewport_grid_ref(at)?;
        let mut buffer = vec![0; HYPERLINK_BYTES_FIRST];
        let length = match grid_ref.hyperlink_uri(&mut buffer) {
            Err(libghostty_vt::Error::OutOfSpace { required }) => {
                if required > HYPERLINK_BYTES_MAX {
                    return Ok(None);
                }
                buffer.resize(required, 0);
                grid_ref
                    .hyperlink_uri(&mut buffer)
                    .during("read a cell's hyperlink")?
            }
            read => read.during("read a cell's hyperlink")?,
        };
        if length == 0 {
            return Ok(None);
        }
        buffer.truncate(length);
        Ok(Some(String::from_utf8_lossy(&buffer).into_owned()))
    }

    /// The text viewport row `row` shows, one row without joining soft wraps, with blank cells
    /// before content as spaces and trailing blanks trimmed.
    pub fn viewport_row_text(&self, row: u16) -> Result<String, EngineError> {
        let last_column = self.layout().grid.columns().saturating_sub(1);
        let start = self.viewport_grid_ref(ViewportPosition { column: 0, row })?;
        let end = self.viewport_grid_ref(ViewportPosition {
            column: last_column,
            row,
        })?;
        let selection = Selection::new(start, end, false);
        let options = FormatOptions::new()
            .with_emit_format(Format::Plain)
            .with_unwrap(false)
            .with_trim(true)
            .with_selection(&selection);
        let bytes = self
            .terminal
            .format_selection_alloc(None, options)
            .during("read a row's text")?;
        Ok(bytes.map_or_else(String::new, |bytes| {
            String::from_utf8_lossy(&bytes).into_owned()
        }))
    }
}
