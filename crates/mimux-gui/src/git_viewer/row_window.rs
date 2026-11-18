//! Reads one window of a file's rows from the git module's row stream, checking that the stream
//! answers the window it was asked for.

use gtl_client::{ViewerClient, ViewerClientError};
use gtl_wire::viewer::{StreamViewerRows, ViewerRowEvent, ViewerRowStreamItem};

use super::document::{WindowDemand, WindowRows};

/// Why a window's rows did not arrive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowFailure {
    pub message: String,
    /// Whether asking again may succeed, as after a dropped connection or a busy server.
    pub retryable: bool,
}

/// The rows of a window, with the width its line numbers take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedWindow {
    pub rows: WindowRows,
    pub line_number_digits: u32,
}

/// Streams the rows `demand` names.
///
/// # Errors
///
/// Returns why the rows did not arrive or did not match the demand.
pub async fn load_window(
    client: &mut ViewerClient,
    demand: &WindowDemand,
) -> Result<LoadedWindow, WindowFailure> {
    let mut stream = client
        .stream_rows(StreamViewerRows {
            identity: demand.identity,
            file: Some(demand.file.clone()),
            row_range: Some(demand.range),
        })
        .await
        .map_err(|error| transport_failure(&error))?;
    let mut reader = WindowReader::new(demand);
    loop {
        match stream.message().await {
            Ok(Some(item)) => {
                if let Some(window) = reader.accept(item)? {
                    return Ok(window);
                }
            }
            Ok(None) => return Err(transport_failure(&ViewerClientError::StreamClosed)),
            Err(error) => return Err(transport_failure(&error)),
        }
    }
}

fn transport_failure(error: &ViewerClientError) -> WindowFailure {
    WindowFailure {
        message: super::labels::error_text(error),
        retryable: matches!(
            error,
            ViewerClientError::Disconnected | ViewerClientError::StreamClosed
        ) || matches!(
            error.failure(),
            Some(gtl_models::failure::Failure::Busy | gtl_models::failure::Failure::Unavailable)
        ),
    }
}

/// Collects a window from stream items in order, refusing items that do not continue it.
pub struct WindowReader<'demand> {
    demand: &'demand WindowDemand,
    sequence: u64,
    started: bool,
    rows: Option<WindowRows>,
}

impl<'demand> WindowReader<'demand> {
    #[must_use]
    pub const fn new(demand: &'demand WindowDemand) -> Self {
        Self {
            demand,
            sequence: 0,
            started: false,
            rows: None,
        }
    }

    fn received(&self) -> u32 {
        let received = match &self.rows {
            Some(WindowRows::Unified(rows)) => rows.len(),
            Some(WindowRows::Split(rows)) => rows.len(),
            None => 0,
        };
        u32::try_from(received).unwrap_or(u32::MAX)
    }

    /// Takes the next item, returning the window once it finished.
    ///
    /// # Errors
    ///
    /// Returns the file's failure, or why the item does not continue this window.
    pub fn accept(
        &mut self,
        item: ViewerRowStreamItem,
    ) -> Result<Option<LoadedWindow>, WindowFailure> {
        let invalid = |what: &str| WindowFailure {
            message: format!("The git module sent rows out of order: {what}."),
            retryable: false,
        };
        if item.identity != self.demand.identity {
            return Err(invalid("another view's rows"));
        }
        if item.sequence != self.sequence {
            return Err(invalid("a skipped batch"));
        }
        self.sequence += 1;
        let range = self.demand.range;
        match item.event {
            ViewerRowEvent::FileStarted {
                file, start_row, ..
            } => {
                if self.started || file != self.demand.file || start_row != range.start() {
                    return Err(invalid("an unexpected start"));
                }
                self.started = true;
                Ok(None)
            }
            ViewerRowEvent::UnifiedRows {
                file,
                start_row,
                rows,
            } => {
                self.check_batch(&file, start_row, rows.len())
                    .map_err(|()| invalid("a batch outside the window"))?;
                match self
                    .rows
                    .get_or_insert_with(|| WindowRows::Unified(Vec::new()))
                {
                    WindowRows::Unified(held) => held.extend(rows),
                    WindowRows::Split(_) => return Err(invalid("mixed layouts")),
                }
                Ok(None)
            }
            ViewerRowEvent::SplitRows {
                file,
                start_row,
                rows,
            } => {
                self.check_batch(&file, start_row, rows.len())
                    .map_err(|()| invalid("a batch outside the window"))?;
                match self
                    .rows
                    .get_or_insert_with(|| WindowRows::Split(Vec::new()))
                {
                    WindowRows::Split(held) => held.extend(rows),
                    WindowRows::Unified(_) => return Err(invalid("mixed layouts")),
                }
                Ok(None)
            }
            ViewerRowEvent::FileFinished {
                file,
                line_number_digits,
                end_row,
            } => {
                if file != self.demand.file
                    || end_row != range.end()
                    || self.received() != range.count()
                {
                    return Err(invalid("an early end"));
                }
                Ok(Some(LoadedWindow {
                    rows: self.rows.take().unwrap_or(WindowRows::Unified(Vec::new())),
                    line_number_digits: line_number_digits.clamp(1, 10),
                }))
            }
            ViewerRowEvent::FileFailed {
                failure, retryable, ..
            } => Err(WindowFailure {
                message: failure.to_string(),
                retryable,
            }),
        }
    }

    fn check_batch(
        &self,
        file: &gtl_wire::viewer::ViewerDiffFileId,
        start_row: u32,
        count: usize,
    ) -> Result<(), ()> {
        let received = self.received();
        let contiguous = start_row == self.demand.range.start() + received;
        let within = received as usize + count <= self.demand.range.count() as usize;
        if self.started && *file == self.demand.file && contiguous && within {
            Ok(())
        } else {
            Err(())
        }
    }
}
