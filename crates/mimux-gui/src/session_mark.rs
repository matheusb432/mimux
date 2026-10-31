//! A session's mark on its tab and quake row, after the MUX-0325 Tinted tabs pick: a glowing
//! amber spark while an agent needs the owner, a red one when its turn failed, a green check once
//! it finished unseen, and the plain attention dot for everything without an agent. Each draws in
//! the color its stylesheet class gives, in one square, so a changing mark moves nothing.

use std::{cell::Cell, f64::consts::TAU, rc::Rc};

use gtk4::{cairo, prelude::*};
use mimux_models::agents::SessionMark;

const MARK_PX: i32 = 15;
/// The spark's tips and its waist on a 24px grid.
const SPARK_GRID_PX: f64 = 24.0;
const SPARK_TIP: f64 = 10.5;
const SPARK_WAIST: f64 = 1.6;
const DOT_RADIUS_PX: f64 = 4.0;
const DOT_HALO_PX: f64 = 3.0;
const HALO_ALPHA: f64 = 0.18;
const GLOW_ALPHA: f64 = 0.35;
/// The glow is a fainter spark this much larger behind the mark.
const GLOW_SCALE: f64 = 1.15;

#[derive(Clone)]
pub(crate) struct SessionMarkView {
    area: gtk4::DrawingArea,
    shown: Rc<Cell<Option<SessionMark>>>,
}

impl SessionMarkView {
    pub(crate) fn new() -> Self {
        let area = gtk4::DrawingArea::builder()
            .content_width(MARK_PX)
            .content_height(MARK_PX)
            .valign(gtk4::Align::Center)
            .css_classes(["session-mark"])
            .visible(false)
            .build();
        let shown = Rc::new(Cell::new(None));
        area.set_draw_func({
            let shown = shown.clone();
            move |area, context, width, height| paint(area, context, (width, height), shown.get())
        });
        Self { area, shown }
    }

    pub(crate) fn widget(&self) -> &gtk4::DrawingArea {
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

fn paint(
    area: &gtk4::DrawingArea,
    context: &cairo::Context,
    size: (i32, i32),
    mark: Option<SessionMark>,
) {
    let Some(mark) = mark else {
        return;
    };
    if let Err(error) = draw(area, context, size, mark) {
        eprintln!("drawing a session mark: {error}");
    }
}

/// Draws `mark` centered in a `size` area, in the area's color.
fn draw(
    area: &gtk4::DrawingArea,
    context: &cairo::Context,
    size: (i32, i32),
    mark: SessionMark,
) -> Result<(), cairo::Error> {
    let color = area.color();
    let (red, green, blue, alpha) = (
        f64::from(color.red()),
        f64::from(color.green()),
        f64::from(color.blue()),
        f64::from(color.alpha()),
    );
    let center = (f64::from(size.0) / 2.0, f64::from(size.1) / 2.0);
    match mark {
        SessionMark::NeedsOwner => {
            context.set_source_rgba(red, green, blue, alpha * GLOW_ALPHA);
            spark(context, center, f64::from(MARK_PX) * GLOW_SCALE);
            context.fill()?;
            context.set_source_rgba(red, green, blue, alpha);
            spark(context, center, f64::from(MARK_PX));
            context.fill()
        }
        SessionMark::Failed => {
            context.set_source_rgba(red, green, blue, alpha);
            spark(context, center, f64::from(MARK_PX));
            context.fill()
        }
        SessionMark::Finished => {
            context.set_source_rgba(red, green, blue, alpha);
            check(context, center);
            context.stroke()
        }
        SessionMark::Attention => {
            context.set_source_rgba(red, green, blue, alpha * HALO_ALPHA);
            context.arc(center.0, center.1, DOT_RADIUS_PX + DOT_HALO_PX, 0.0, TAU);
            context.fill()?;
            context.set_source_rgba(red, green, blue, alpha);
            context.arc(center.0, center.1, DOT_RADIUS_PX, 0.0, TAU);
            context.fill()
        }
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

/// A four-pointed spark `size` wide around `center`, its edges curving in to a narrow waist.
fn spark(context: &cairo::Context, center: (f64, f64), size: f64) {
    let scale = size / SPARK_GRID_PX;
    let point = |x: f64, y: f64| (center.0 + x * scale, center.1 + y * scale);
    let tips = [
        (0.0, -SPARK_TIP),
        (SPARK_TIP, 0.0),
        (0.0, SPARK_TIP),
        (-SPARK_TIP, 0.0),
    ];
    let (x, y) = point(tips[0].0, tips[0].1);
    context.move_to(x, y);
    for index in 0..tips.len() {
        let from = tips[index];
        let to = tips[(index + 1) % tips.len()];
        // Both handles sit near the center, between the two tips, so each edge bows inward.
        let waist = (
            (from.0 + to.0).signum() * SPARK_WAIST,
            (from.1 + to.1).signum() * SPARK_WAIST,
        );
        let (first_x, first_y) = point(waist.0 + from.0 * 0.1, waist.1 + from.1 * 0.1);
        let (second_x, second_y) = point(waist.0 + to.0 * 0.1, waist.1 + to.1 * 0.1);
        let (end_x, end_y) = point(to.0, to.1);
        context.curve_to(first_x, first_y, second_x, second_y, end_x, end_y);
    }
    context.close_path();
}

fn check(context: &cairo::Context, center: (f64, f64)) {
    context.set_line_width(2.2);
    context.set_line_cap(cairo::LineCap::Round);
    context.set_line_join(cairo::LineJoin::Round);
    context.move_to(center.0 - 4.5, center.1 + 0.5);
    context.line_to(center.0 - 1.5, center.1 + 3.5);
    context.line_to(center.0 + 4.5, center.1 - 3.5);
}
