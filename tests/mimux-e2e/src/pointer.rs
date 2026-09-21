//! Browser pointer gestures for project lists and visible terminal cells.

use anyhow::{Context as _, Result, ensure};
use playwright_rs::{
    expect,
    protocol::{DragToOptions, Locator, Page, Position},
};

use crate::handles;

/// Swipes across a fraction of an element's width using a captured browser pointer.
///
/// # Errors
///
/// Returns an error when the target is not visible or browser input fails.
pub async fn swipe_horizontal(page: &Page, target: &Locator, fraction: f64) -> Result<()> {
    target.scroll_into_view_if_needed().await?;
    let bounds = target
        .bounding_box()
        .await?
        .context("swipe target has no layout box")?;
    let start_x = bounds.x + bounds.width * if fraction < 0.0 { 0.95 } else { 0.05 };
    let y = bounds.y + bounds.height / 2.0;
    let mouse = page.mouse();
    mouse.move_to(start_x, y, None).await?;
    mouse.down(None).await?;
    mouse
        .move_to(start_x + bounds.width * fraction, y, None)
        .await?;
    mouse.up(None).await?;
    Ok(())
}

/// Drags a project row by its grip.
///
/// # Errors
///
/// Returns an error when the grip does not activate or browser input fails.
pub async fn drag_vertical(page: &Page, target: &Locator, delta_y: f64) -> Result<()> {
    // Reordering schedules its transition over two frames; Playwright cannot await that animation.
    target
        .evaluate::<(), _>(
            r"async row => {
                await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
                await Promise.all(row.parentElement.getAnimations({ subtree: true }).map(animation => animation.finished.catch(() => {})));
            }",
            None::<()>,
        )
        .await?;
    let handle = target.locator(".profile-project-drag-handle");
    handle.hover(None).await?;
    let mouse = page.mouse();
    mouse.down(None).await?;
    let bounds = target
        .bounding_box()
        .await?
        .context("drag target has no layout box")?;
    let grip = handle
        .bounding_box()
        .await?
        .context("drag grip has no layout box")?;
    let y = grip.y + grip.height / 2.0;
    expect(target.clone())
        .to_have_attribute("data-dragging", "true")
        .await?;
    // Move outside the row horizontally too: capture must retain the held gesture.
    mouse
        .move_to(bounds.x + bounds.width + 8.0, y + delta_y, None)
        .await?;
    mouse.up(None).await?;
    Ok(())
}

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

/// A prepared input path; geometry discovery stays outside rendering measurements.
pub struct PointerPath {
    target: Locator,
    start: Position,
    end: Position,
}

impl PointerPath {
    /// Prepares a left swipe or a grip drag across two rows.
    ///
    /// # Errors
    /// Returns an error when the requested row has no layout.
    pub async fn project(row: &Locator, drag: bool, reverse: bool) -> Result<Self> {
        row.scroll_into_view_if_needed().await?;
        let bounds = row.bounding_box().await?.context("project has no layout")?;
        let target = row.locator(if drag {
            ".profile-project-drag-handle"
        } else {
            ".profile-project-row-surface"
        });
        let target_bounds = target
            .bounding_box()
            .await?
            .context("input target has no layout")?;
        let start = Position {
            x: if drag {
                target_bounds.x + target_bounds.width / 2.0
            } else {
                bounds.x + bounds.width * 0.95
            },
            y: bounds.y + bounds.height / 2.0,
        };
        let end = Position {
            x: if drag {
                start.x
            } else {
                start.x - bounds.width * 0.9
            },
            y: if drag {
                start.y + bounds.height * if reverse { -2.0 } else { 2.0 }
            } else {
                start.y
            },
        };
        Ok(Self { target, start, end })
    }

    /// Dispatches a touch pointer path through production event handlers at 60 Hz.
    ///
    /// # Errors
    /// Returns an error if browser input fails.
    pub async fn run(&self) -> Result<()> {
        dispatch_touch_pointer(&self.target, "pointerdown", self.start, 1).await?;
        let started = tokio::time::Instant::now();
        for step in 1..=12_u32 {
            tokio::time::sleep_until(
                started + std::time::Duration::from_millis(u64::from(step) * 16),
            )
            .await;
            let fraction = f64::from(step) / 12.0;
            dispatch_touch_pointer(
                &self.target,
                "pointermove",
                Position {
                    x: self.start.x + (self.end.x - self.start.x) * fraction,
                    y: self.start.y + (self.end.y - self.start.y) * fraction,
                },
                1,
            )
            .await?;
        }
        dispatch_touch_pointer(&self.target, "pointerup", self.end, 0).await
    }
}
