//! A session's mark on its tab and quake row, after the MUX-0325 Tinted tabs pick: a glowing
//! amber spark while an agent needs the owner, a red one when its turn failed, a green check once
//! it finished unseen, and the plain attention dot for everything without an agent. Each draws in
//! the color its stylesheet class gives, in one square, so a changing mark moves nothing.

use std::{cell::Cell, rc::Rc};

use gtk4::{gdk, graphene, gsk, prelude::*};
use mimux_models::agents::SessionMark;

use crate::snapshot_area::{SnapshotArea, append_disc, faded};

const MARK_PX: i32 = 15;
/// The spark's tips and its waist on a 24px grid.
const SPARK_GRID_PX: f32 = 24.0;
const SPARK_TIP: f32 = 10.5;
const SPARK_WAIST: f32 = 1.6;
const DOT_RADIUS_PX: f32 = 4.0;
const DOT_HALO_PX: f32 = 3.0;
const HALO_ALPHA: f32 = 0.18;
const GLOW_ALPHA: f32 = 0.35;
/// The glow is a fainter spark this much larger behind the mark.
const GLOW_SCALE: f32 = 1.15;
const CHECK_STROKE_PX: f32 = 2.2;

#[derive(Clone)]
pub(crate) struct SessionMarkView {
    area: SnapshotArea,
    shown: Rc<Cell<Option<SessionMark>>>,
}

impl SessionMarkView {
    pub(crate) fn new() -> Self {
        let shown = Rc::new(Cell::new(None));
        let shapes = MarkShapes::new();
        let drawn = Rc::clone(&shown);
        let area = SnapshotArea::new(MARK_PX, MARK_PX, move |snapshot, size, color| {
            if let Some(mark) = drawn.get() {
                shapes.draw(snapshot, size, color, mark);
            }
        });
        area.set_valign(gtk4::Align::Center);
        area.add_css_class("session-mark");
        area.set_visible(false);
        Self { area, shown }
    }

    pub(crate) fn widget(&self) -> &SnapshotArea {
        &self.area
    }

    pub(crate) fn show(&self, mark: Option<SessionMark>) {
        if self.shown.replace(mark) == mark {
            return;
        }
        for candidate in [
            SessionMark::NeedsOwner,
            SessionMark::Failed,
            SessionMark::Finished,
            SessionMark::Attention,
        ] {
            let class = mark_class(candidate);
            if Some(candidate) == mark {
                self.area.add_css_class(class);
            } else {
                self.area.remove_css_class(class);
            }
        }
        self.area.set_visible(mark.is_some());
        self.area.queue_draw();
    }
}

/// The marks' paths around the origin, built once so GTK keeps them rasterized.
struct MarkShapes {
    spark: gsk::Path,
    glow: gsk::Path,
    check: gsk::Path,
    check_stroke: gsk::Stroke,
}

impl MarkShapes {
    fn new() -> Self {
        // The mark's size is a few pixels, well within f32.
        #[allow(clippy::cast_precision_loss)]
        let mark = MARK_PX as f32;
        let check_stroke = gsk::Stroke::new(CHECK_STROKE_PX);
        check_stroke.set_line_cap(gsk::LineCap::Round);
        check_stroke.set_line_join(gsk::LineJoin::Round);
        Self {
            spark: spark(mark),
            glow: spark(mark * GLOW_SCALE),
            check: check(),
            check_stroke,
        }
    }

    /// Draws `mark` centered in a `size` area, in `color`.
    fn draw(
        &self,
        snapshot: &gtk4::Snapshot,
        size: graphene::Size,
        color: &gdk::RGBA,
        mark: SessionMark,
    ) {
        let center = graphene::Point::new(size.width() / 2.0, size.height() / 2.0);
        if mark == SessionMark::Attention {
            append_disc(
                snapshot,
                center,
                DOT_RADIUS_PX + DOT_HALO_PX,
                &faded(color, HALO_ALPHA),
            );
            append_disc(snapshot, center, DOT_RADIUS_PX, color);
            return;
        }
        snapshot.save();
        snapshot.translate(&center);
        match mark {
            SessionMark::NeedsOwner => {
                snapshot.append_fill(
                    &self.glow,
                    gsk::FillRule::Winding,
                    &faded(color, GLOW_ALPHA),
                );
                snapshot.append_fill(&self.spark, gsk::FillRule::Winding, color);
            }
            SessionMark::Failed => snapshot.append_fill(&self.spark, gsk::FillRule::Winding, color),
            SessionMark::Finished => snapshot.append_stroke(&self.check, &self.check_stroke, color),
            SessionMark::Attention => {}
        }
        snapshot.restore();
    }
}

/// The stylesheet class of a mark, which tabs share to tint themselves.
pub(crate) const fn mark_class(mark: SessionMark) -> &'static str {
    match mark {
        SessionMark::NeedsOwner => "needs-owner",
        SessionMark::Failed => "failed",
        SessionMark::Finished => "finished",
        SessionMark::Attention => "attention",
    }
}

/// What a tooltip says of the mark, if anything beyond the dot.
pub(crate) const fn mark_description(mark: SessionMark) -> Option<&'static str> {
    match mark {
        SessionMark::NeedsOwner => Some("Claude needs you"),
        SessionMark::Failed => Some("Claude's turn failed"),
        SessionMark::Finished => Some("Claude finished"),
        SessionMark::Attention => None,
    }
}

/// A four-pointed spark `size` wide around the origin, its edges curving in to a narrow waist.
fn spark(size: f32) -> gsk::Path {
    let scale = size / SPARK_GRID_PX;
    let tips = [
        (0.0, -SPARK_TIP),
        (SPARK_TIP, 0.0),
        (0.0, SPARK_TIP),
        (-SPARK_TIP, 0.0),
    ];
    let path = gsk::PathBuilder::new();
    path.move_to(tips[0].0 * scale, tips[0].1 * scale);
    for index in 0..tips.len() {
        let from: (f32, f32) = tips[index];
        let to: (f32, f32) = tips[(index + 1) % tips.len()];
        // Both handles sit near the center, between the two tips, so each edge bows inward.
        let waist = (
            (from.0 + to.0).signum() * SPARK_WAIST,
            (from.1 + to.1).signum() * SPARK_WAIST,
        );
        path.cubic_to(
            (waist.0 + from.0 * 0.1) * scale,
            (waist.1 + from.1 * 0.1) * scale,
            (waist.0 + to.0 * 0.1) * scale,
            (waist.1 + to.1 * 0.1) * scale,
            to.0 * scale,
            to.1 * scale,
        );
    }
    path.close();
    path.to_path()
}

/// A check mark around the origin.
fn check() -> gsk::Path {
    let path = gsk::PathBuilder::new();
    path.move_to(-4.5, 0.5);
    path.line_to(-1.5, 3.5);
    path.line_to(4.5, -3.5);
    path.to_path()
}
