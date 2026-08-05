//! Playwright drags over visible xterm cells.

use anyhow::{Context as _, Result, ensure};
use playwright_rs::protocol::{DragToOptions, Page, Position};

use crate::handles;

const CHARACTER_MEASURE: &str = ".xterm-char-measure-element";

/// Drags between the centers of two one-based visible terminal cells.
///
/// # Errors
///
/// Returns an error when xterm geometry is missing or zero, requested cells
/// fall outside the visible grid, or Playwright rejects the drag.
pub async fn drag_terminal_cells(page: &Page, start: (u32, u32), end: (u32, u32)) -> Result<()> {
    ensure!(
        start.0 > 0 && start.1 > 0 && end.0 > 0 && end.1 > 0,
        "terminal cells are one-based"
    );

    let screen = page.locator(handles::TERMINAL_SCREEN);
    let screen_box = screen
        .bounding_box()
        .await?
        .context("terminal screen has no layout box")?;
    let measure = page.locator(CHARACTER_MEASURE).first();
    let measure_box = measure
        .bounding_box()
        .await?
        .context("terminal character measure has no layout box")?;
    ensure!(
        screen_box.width > 0.0
            && screen_box.height > 0.0
            && measure_box.width > 0.0
            && measure_box.height > 0.0,
        "terminal pointer geometry is zero"
    );

    let measured_characters = u32::try_from(
        measure
            .text_content()
            .await?
            .context("terminal character measure has no text")?
            .chars()
            .count(),
    )?;
    let visible_rows = u32::try_from(
        page.locator(format!("{} > div", handles::XTERM_ROWS))
            .count()
            .await?,
    )?;
    ensure!(
        measured_characters > 0 && visible_rows > 0,
        "terminal cell geometry is empty"
    );

    let cell_width = measure_box.width / f64::from(measured_characters);
    let cell_height = screen_box.height / f64::from(visible_rows);
    let position = |(column, row): (u32, u32)| Position {
        x: (f64::from(column) - 0.5) * cell_width,
        y: (f64::from(row) - 0.5) * cell_height,
    };
    let start_position = position(start);
    let end_position = position(end);
    for (label, point) in [("start", start_position), ("end", end_position)] {
        ensure!(
            point.x <= screen_box.width && point.y <= screen_box.height,
            "terminal {label} cell lies outside the visible grid"
        );
    }

    screen
        .drag_to(
            &screen,
            DragToOptions::builder()
                .source_position(start_position)
                .target_position(end_position)
                .build(),
        )
        .await?;
    Ok(())
}
