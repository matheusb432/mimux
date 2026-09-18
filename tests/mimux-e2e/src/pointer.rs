//! Playwright drags over visible xterm cells.

use anyhow::{Context as _, Result, ensure};
use playwright_rs::{
    expect,
    protocol::{DragToOptions, Locator, Page, Position},
};

use crate::handles;

/// Drags between the centers of two one-based visible terminal cells.
///
/// # Errors
///
/// Returns an error when xterm geometry is missing or zero, requested cells
/// fall outside the visible grid, or Playwright rejects the drag.
pub async fn drag_terminal_cells(page: &Page, start: (u32, u32), end: (u32, u32)) -> Result<()> {
    let drag = terminal_cell_drag(page, start, end).await?;
    drag.screen
        .drag_to(
            &drag.screen,
            DragToOptions::builder()
                .source_position(drag.start_relative)
                .target_position(drag.end_relative)
                .build(),
        )
        .await?;
    Ok(())
}

/// Holds one visible terminal cell until selection begins, then drags to another cell.
///
/// # Errors
///
/// Returns an error when terminal geometry is invalid, selection does not start, or the browser
/// rejects the pointer sequence.
pub async fn hold_and_drag_terminal_cells(
    page: &Page,
    start: (u32, u32),
    end: (u32, u32),
) -> Result<()> {
    let drag = terminal_cell_drag(page, start, end).await?;
    dispatch_touch_pointer(&drag.screen, "pointerdown", drag.start_client, 1).await?;
    expect(page.locator(handles::TERMINAL_COPY_SELECTION.selector()))
        .to_be_visible()
        .await?;
    dispatch_touch_pointer(&drag.screen, "pointermove", drag.end_client, 1).await?;
    dispatch_touch_pointer(&drag.screen, "pointerup", drag.end_client, 0).await?;
    Ok(())
}

struct TerminalCellDrag {
    screen: Locator,
    start_relative: Position,
    end_relative: Position,
    start_client: Position,
    end_client: Position,
}

async fn terminal_cell_drag(
    page: &Page,
    start: (u32, u32),
    end: (u32, u32),
) -> Result<TerminalCellDrag> {
    ensure!(
        start.0 > 0 && start.1 > 0 && end.0 > 0 && end.1 > 0,
        "terminal cells are one-based"
    );

    let screen = page.locator(handles::TERMINAL_SCREEN);
    let screen_box = screen
        .bounding_box()
        .await?
        .context("terminal screen has no layout box")?;
    let row = screen
        .locator(".xterm-rows > div")
        .first()
        .bounding_box()
        .await?
        .context("terminal row has no layout box")?;
    let cursor = screen
        .locator(".xterm-cursor")
        .bounding_box()
        .await?
        .context("terminal cursor has no layout box")?;
    let cell_width = cursor.width;
    let cell_height = row.height;
    ensure!(
        cell_width > 0.0 && cell_height > 0.0,
        "terminal cells have no layout"
    );
    let position = |(column, row): (u32, u32)| Position {
        x: (f64::from(column) - 0.5) * cell_width,
        y: (f64::from(row) - 0.5) * cell_height,
    };
    let start_relative = position(start);
    let end_relative = position(end);
    for (label, point) in [("start", start_relative), ("end", end_relative)] {
        ensure!(
            point.x <= screen_box.width && point.y <= screen_box.height,
            "terminal {label} cell lies outside the visible grid"
        );
    }

    Ok(TerminalCellDrag {
        screen,
        start_relative,
        end_relative,
        start_client: Position {
            x: screen_box.x + start_relative.x,
            y: screen_box.y + start_relative.y,
        },
        end_client: Position {
            x: screen_box.x + end_relative.x,
            y: screen_box.y + end_relative.y,
        },
    })
}

async fn dispatch_touch_pointer(
    target: &Locator,
    event_type: &str,
    position: Position,
    buttons: i32,
) -> Result<()> {
    target
        .dispatch_event(
            event_type,
            Some(serde_json::json!({
                "bubbles": true,
                "cancelable": true,
                "pointerId": 1,
                "isPrimary": true,
                "button": 0,
                "buttons": buttons,
                "pointerType": "touch",
                "clientX": position.x,
                "clientY": position.y,
            })),
        )
        .await?;
    Ok(())
}
