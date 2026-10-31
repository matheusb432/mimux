//! An agent's context ring, filled to its share of the context window in the color its share
//! earns (the stylesheet's `ctx-low`, `ctx-mid`, and `ctx-high`), around the maker's mark. A new
//! share sweeps the ring to it, and its color fades along.

use std::{cell::Cell, f32::consts::PI, time::Duration};

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use libadwaita::prelude::*;
use mimux_models::agents::AgentHarness;

use crate::harness_icon::snapshot_mark;

/// The share from which the ring turns from dark green to yellow, and then to orange.
const CONTEXT_PERCENT_MID: u8 = 40;
const CONTEXT_PERCENT_HIGH: u8 = 70;
const SWEEP_DURATION: Duration = Duration::from_millis(450);
const TRACK_ALPHA: f32 = 0.1;
/// The mark's share of the ring's inner width.
const MARK_SCALE: f32 = 0.62;
/// The color of the panel's text, which draws a mark without its own color.
const TEXT_COLOR: gdk::RGBA = gdk::RGBA::new(0.925, 0.925, 0.925, 1.0);

/// Which stylesheet class colors a ring filled to `percent`.
#[must_use]
pub(crate) const fn context_class(percent: u8) -> &'static str {
    if percent >= CONTEXT_PERCENT_HIGH {
        "ctx-high"
    } else if percent >= CONTEXT_PERCENT_MID {
        "ctx-mid"
    } else {
        "ctx-low"
    }
}

glib::wrapper! {
    pub(crate) struct AgentGauge(ObjectSubclass<imp::AgentGauge>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl AgentGauge {
    /// A ring `size_px` wide drawn `stroke_px` thick.
    pub(crate) fn new(size_px: i32, stroke_px: f32) -> Self {
        let gauge: Self = glib::Object::builder()
            .property("valign", gtk4::Align::Center)
            .property("halign", gtk4::Align::Center)
            .build();
        gauge.add_css_class("agent-gauge");
        let imp = gauge.imp();
        imp.size_px.set(size_px);
        imp.stroke_px.set(stroke_px);
        gauge
    }

    /// Draws `harness`'s mark in a ring filled to `percent`; no share leaves the ring empty.
    /// A changed share sweeps there unless the gauge has never drawn one.
    pub(crate) fn show(&self, harness: AgentHarness, percent: Option<u8>) {
        let imp = self.imp();
        if imp.harness.replace(Some(harness)) != Some(harness) {
            self.queue_draw();
        }
        for class in ["ctx-low", "ctx-mid", "ctx-high"] {
            self.remove_css_class(class);
        }
        if let Some(percent) = percent {
            self.add_css_class(context_class(percent));
        }
        let target = f64::from(percent.unwrap_or_default().min(100)) / 100.0;
        if imp.target.replace(Some(target)) == Some(target) {
            return;
        }
        if !imp.drawn.get() || !self.settings().is_gtk_enable_animations() {
            imp.share.set(target);
            self.queue_draw();
            return;
        }
        let gauge = self.downgrade();
        let animation = libadwaita::TimedAnimation::builder()
            .widget(self)
            .value_from(imp.share.get())
            .value_to(target)
            .duration(u32::try_from(SWEEP_DURATION.as_millis()).unwrap_or(u32::MAX))
            .easing(libadwaita::Easing::EaseInOutCubic)
            .target(&libadwaita::CallbackAnimationTarget::new(move |share| {
                if let Some(gauge) = gauge.upgrade() {
                    gauge.imp().share.set(share);
                    gauge.queue_draw();
                }
            }))
            .build();
        if let Some(previous) = imp.sweep.replace(Some(animation.clone())) {
            previous.skip();
        }
        animation.play();
    }
}

/// The ring's filled part: `share` of the circle clockwise from its top.
fn arc(center: graphene::Point, radius: f32, share: f32) -> gsk::Path {
    let path = gsk::PathBuilder::new();
    if share >= 0.999 {
        path.add_circle(&center, radius);
        return path.to_path();
    }
    let end = 2.0f32.mul_add(PI * share, -PI / 2.0);
    path.move_to(center.x(), center.y() - radius);
    path.svg_arc_to(
        radius,
        radius,
        0.0,
        share > 0.5,
        true,
        radius.mul_add(end.cos(), center.x()),
        radius.mul_add(end.sin(), center.y()),
    );
    path.to_path()
}

mod imp {
    use std::cell::RefCell;

    use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

    use super::{AgentHarness, Cell, MARK_SCALE, TEXT_COLOR, TRACK_ALPHA, arc, snapshot_mark};

    #[derive(Default)]
    pub(crate) struct AgentGauge {
        pub(super) size_px: Cell<i32>,
        pub(super) stroke_px: Cell<f32>,
        pub(super) harness: Cell<Option<AgentHarness>>,
        /// The share the ring shows now, which a sweep moves toward the target.
        pub(super) share: Cell<f64>,
        pub(super) target: Cell<Option<f64>>,
        pub(super) drawn: Cell<bool>,
        pub(super) sweep: RefCell<Option<libadwaita::TimedAnimation>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AgentGauge {
        const NAME: &'static str = "MimuxAgentGauge";
        type Type = super::AgentGauge;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for AgentGauge {}

    impl WidgetImpl for AgentGauge {
        fn measure(&self, _orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = self.size_px.get();
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.drawn.set(true);
            let widget = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let size = widget.width().min(widget.height()) as f32;
            let stroke_width = self.stroke_px.get();
            let center = graphene::Point::new(size / 2.0, size / 2.0);
            let radius = (size - stroke_width) / 2.0;
            let stroke = gsk::Stroke::new(stroke_width);
            stroke.set_line_cap(gsk::LineCap::Round);
            let track = gsk::PathBuilder::new();
            track.add_circle(&center, radius);
            snapshot.append_stroke(
                &track.to_path(),
                &stroke,
                &gdk::RGBA::new(1.0, 1.0, 1.0, TRACK_ALPHA),
            );
            // The share is clamped to 0..=1, so it fits f32.
            #[allow(clippy::cast_possible_truncation)]
            let share = self.share.get().clamp(0.0, 1.0) as f32;
            if share > 0.0 {
                snapshot.append_stroke(&arc(center, radius, share), &stroke, &widget.color());
            }
            if let Some(harness) = self.harness.get() {
                let inner = 2.0f32.mul_add(-stroke_width, size) * MARK_SCALE;
                let offset = (size - inner) / 2.0;
                let bounds = graphene::Rect::new(offset, offset, inner, inner);
                snapshot_mark(snapshot, harness, &bounds, &TEXT_COLOR);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_turns_yellow_at_40_and_orange_at_70() {
        assert_eq!(context_class(0), "ctx-low");
        assert_eq!(context_class(39), "ctx-low");
        assert_eq!(context_class(40), "ctx-mid");
        assert_eq!(context_class(69), "ctx-mid");
        assert_eq!(context_class(70), "ctx-high");
        assert_eq!(context_class(100), "ctx-high");
    }
}
