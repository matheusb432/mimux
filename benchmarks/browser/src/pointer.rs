//! Pointer paths for profile project rendering measurements.

use anyhow::{Context as _, Result};
use playwright_rs::protocol::{Locator, Position};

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
    /// Prepares a straight touch gesture in viewport coordinates.
    #[must_use]
    pub fn new(target: Locator, start: Position, end: Position) -> Self {
        Self { target, start, end }
    }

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
        Ok(Self::new(target, start, end))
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
