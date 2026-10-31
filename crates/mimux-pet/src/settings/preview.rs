//! Still pictures for the settings window's previews: Clawd at his laptop, and the usage widget as
//! it draws now, each rendered as the pet renders it and shown pixel for pixel.

use iced::widget::image::Handle;

use crate::{
    canvas::Canvas,
    desk::{self, TrackedUsage, WidgetPreview},
    director::CacheAlert,
    paint::{Layout, Look},
    report::{Activity, CrowdReport, WorkKind},
    stage::Stage,
};

/// Clawd's frame at the 100% size.
const FRAME_WIDTH_PX: f32 = 480.0;
const FRAME_HEIGHT_PX: f32 = 120.0;
/// Long enough for him to sit down at his laptop and start typing.
const SETTLE_TIME_S: f32 = 4.0;
const STEP_S: f32 = 0.05;
const SEED: u64 = 7;

/// A rendered picture and its size in window pixels.
#[derive(Clone, Debug)]
pub struct Picture {
    pub handle: Handle,
    pub width_px: u32,
    pub height_px: u32,
}

impl Picture {
    /// The part of `canvas` anything was drawn on.
    fn cropped(canvas: &Canvas) -> Option<Self> {
        let (width_px, height_px) = (canvas.width_px(), canvas.height_px());
        let is_drawn = |x_px: usize, y_px: usize| canvas.pixel(x_px, y_px).alpha > 0;
        let columns: Vec<usize> = (0..width_px)
            .filter(|&x_px| (0..height_px).any(|y_px| is_drawn(x_px, y_px)))
            .collect();
        let rows: Vec<usize> = (0..height_px)
            .filter(|&y_px| (0..width_px).any(|x_px| is_drawn(x_px, y_px)))
            .collect();
        let (left_px, right_px) = (*columns.first()?, *columns.last()?);
        let (top_px, bottom_px) = (*rows.first()?, *rows.last()?);
        let crop_width_px = right_px - left_px + 1;
        let crop_height_px = bottom_px - top_px + 1;
        let row_bytes = 4 * width_px;
        let bytes: Vec<u8> = (top_px..=bottom_px)
            .flat_map(|y_px| {
                let start = y_px * row_bytes + 4 * left_px;
                canvas.bytes()[start..start + 4 * crop_width_px]
                    .iter()
                    .copied()
            })
            .collect();
        Some(Self::from_rgba(crop_width_px, crop_height_px, bytes))
    }

    fn whole(canvas: &Canvas) -> Self {
        Self::from_rgba(
            canvas.width_px(),
            canvas.height_px(),
            canvas.bytes().to_vec(),
        )
    }

    fn from_rgba(width_px: usize, height_px: usize, bytes: Vec<u8>) -> Self {
        let width_px = u32::try_from(width_px).unwrap_or(u32::MAX);
        let height_px = u32::try_from(height_px).unwrap_or(u32::MAX);
        Self {
            handle: Handle::from_rgba(width_px, height_px, bytes),
            width_px,
            height_px,
        }
    }
}

/// Clawd typing at his laptop, at `scale_factor` times his 100% size.
pub fn clawd(scale_factor: f32) -> Option<Picture> {
    let frame = |length_px: f32| desk_px(length_px * scale_factor);
    let mut stage = Stage::new(
        Layout::new(frame(FRAME_WIDTH_PX), frame(FRAME_HEIGHT_PX)),
        Look::default(),
        SEED,
    );
    let typing = CrowdReport {
        activity: Activity::Working {
            work: WorkKind::Typing,
        },
        ..CrowdReport::IDLE
    };
    let mut elapsed_s = 0.0;
    while elapsed_s < SETTLE_TIME_S {
        stage.advance(&typing, CacheAlert::Quiet, STEP_S);
        elapsed_s += STEP_S;
    }
    Picture::cropped(&stage.paint())
}

/// The usage widget as it draws `usage` now with `preview`'s settings.
pub fn usage_widget(
    usage: &TrackedUsage,
    preview: &WidgetPreview<'_>,
) -> anyhow::Result<Option<Picture>> {
    Ok(desk::usage_widget_canvas(usage, preview)?
        .as_ref()
        .map(Picture::whole))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a frame is a few hundred pixels"
)]
fn desk_px(length_px: f32) -> usize {
    length_px.round().max(1.0) as usize
}
