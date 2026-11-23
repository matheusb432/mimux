//! The dot that circles over the terminal's corner on every refresh, which keeps the window's frame
//! clock painting. It is one rounded color node, which GTK's renderer draws without rasterizing
//! anything: `GtkSpinner`'s animated SVG strokes its path with new dashes on each frame, which GTK
//! rasterizes again and keeps in a stroke cache that compares every entry of that path on each
//! lookup, so the spinner's own drawing made up a large share of the main thread's work.

use gtk4::{glib, prelude::*, subclass::prelude::*};

/// How long the dot takes to circle once.
const TURN_PERIOD_US: i64 = 1_000_000;
const DOT_PX: f32 = 8.0;

glib::wrapper! {
    pub(super) struct TurningDot(ObjectSubclass<imp::TurningDot>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TurningDot {
    /// A `size_px` square whose dot circles from the next frame on.
    pub(super) fn new(size_px: i32) -> Self {
        let dot: Self = glib::Object::builder()
            .property("width-request", size_px)
            .property("height-request", size_px)
            .property("can-target", false)
            .build();
        dot.add_tick_callback(|dot, clock| {
            // The remainder of a period in microseconds is well within f32's precision.
            #[allow(clippy::cast_precision_loss)]
            let phase =
                clock.frame_time().rem_euclid(TURN_PERIOD_US) as f32 / TURN_PERIOD_US as f32;
            dot.imp().phase.set(phase);
            dot.queue_draw();
            glib::ControlFlow::Continue
        });
        dot
    }
}

mod imp {
    use std::{cell::Cell, f32::consts::TAU};

    use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

    use super::DOT_PX;

    #[derive(Default)]
    pub(in super::super) struct TurningDot {
        /// How far around its circle the dot is, from 0 to 1.
        pub(super) phase: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TurningDot {
        const NAME: &'static str = "MimuxFrameBudgetTurningDot";
        type Type = super::TurningDot;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TurningDot {}

    impl WidgetImpl for TurningDot {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let widget = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            let radius = (width.min(height) - DOT_PX) / 2.0;
            let angle = self.phase.get() * TAU;
            let dot = graphene::Rect::new(
                radius.mul_add(angle.cos(), width / 2.0) - DOT_PX / 2.0,
                radius.mul_add(angle.sin(), height / 2.0) - DOT_PX / 2.0,
                DOT_PX,
                DOT_PX,
            );
            snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(dot, DOT_PX / 2.0));
            snapshot.append_color(&gdk::RGBA::new(0.9, 0.9, 0.92, 0.9), &dot);
            snapshot.pop();
        }
    }
}
