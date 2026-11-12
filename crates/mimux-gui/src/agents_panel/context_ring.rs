//! A row's project icon inside a ring filled to the share of its context window the agent used,
//! clockwise from the top in the usage meter's colors over a faint track, with the share in its
//! tooltip; without a known share the icon stands alone. GTK strokes the ring's path at the
//! display's own scale, so it stays sharp at any scale. The ring reaches past the icon's slot into
//! the row's padding, so rows keep their height and the icon its place beside the first line.

use std::f32::consts::{FRAC_PI_2, TAU};

use gtk4::{glib, prelude::*, subclass::prelude::*};
use mimux_models::{ProjectColor, ProjectIcon};

use super::{
    PROJECT_ICON_PX,
    usage::{USAGE_CLASSES, usage_class},
};
use crate::project_icon::ProjectIconImage;

/// The gap between the icon's edge and the ring's inner edge.
const RING_GAP_PX: f32 = 1.0;
const RING_STROKE_PX: f32 = 2.0;
const RING_TRACK_ALPHA: f32 = 0.14;

/// How a ring shows a share of the context window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RingShare {
    /// How much of the ring the arc fills, from 0 to 1.
    pub(super) fraction: f32,
    /// The usage meter's color class for the share.
    pub(super) class: &'static str,
    pub(super) percent: u8,
}

impl RingShare {
    /// The ring for a context share of `percent`, or `None` without a known share.
    pub(super) fn from_percent(percent: Option<u8>) -> Option<Self> {
        let percent = percent?;
        Some(Self {
            fraction: f32::from(percent.min(100)) / 100.0,
            class: usage_class(percent),
            percent,
        })
    }

    /// Such as `42% of context`.
    pub(super) fn tooltip(self) -> String {
        format!("{}% of context", self.percent)
    }
}

/// The icon and its ring, which redraws only when its share or icon changes.
pub(super) struct ContextRing {
    ring: RingedIcon,
    icon: ProjectIconImage,
}

impl ContextRing {
    pub(super) fn new() -> Self {
        let icon = ProjectIconImage::new(PROJECT_ICON_PX);
        let ring: RingedIcon = glib::Object::new();
        ring.add_css_class("context-ring");
        icon.widget().set_parent(&ring);
        Self { ring, icon }
    }

    pub(super) fn widget(&self) -> &gtk4::Widget {
        self.ring.upcast_ref()
    }

    pub(super) fn show(&self, icon: &ProjectIcon, color: ProjectColor, percent: Option<u8>) {
        self.icon.show(icon, color);
        let share = RingShare::from_percent(percent);
        if self.ring.imp().share.replace(share) == share {
            return;
        }
        for class in USAGE_CLASSES {
            self.ring.remove_css_class(class);
        }
        if let Some(share) = share {
            self.ring.add_css_class(share.class);
        }
        self.ring
            .set_tooltip_text(share.map(RingShare::tooltip).as_deref());
        self.ring.queue_draw();
    }
}

glib::wrapper! {
    /// Lays its icon out as its only child and draws the ring around it.
    struct RingedIcon(ObjectSubclass<imp::RingedIcon>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

mod imp {
    use std::cell::Cell;

    use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

    use super::{FRAC_PI_2, RING_GAP_PX, RING_STROKE_PX, RING_TRACK_ALPHA, RingShare, TAU};

    #[derive(Default)]
    pub(super) struct RingedIcon {
        pub(super) share: Cell<Option<RingShare>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RingedIcon {
        const NAME: &'static str = "MimuxContextRing";
        type Type = super::RingedIcon;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_layout_manager_type::<gtk4::BinLayout>();
        }
    }

    impl ObjectImpl for RingedIcon {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for RingedIcon {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            if let Some(share) = self.share.get() {
                self.snapshot_ring(snapshot, share);
            }
            self.parent_snapshot(snapshot);
        }
    }

    impl RingedIcon {
        /// The track around the icon, and the arc over it in the widget's color.
        fn snapshot_ring(&self, snapshot: &gtk4::Snapshot, share: RingShare) {
            let ring = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let (width, height) = (ring.width() as f32, ring.height() as f32);
            let center = graphene::Point::new(width / 2.0, height / 2.0);
            let radius = width.min(height) / 2.0 + RING_GAP_PX + RING_STROKE_PX / 2.0;
            let stroke = gsk::Stroke::new(RING_STROKE_PX);
            let track = gsk::PathBuilder::new();
            track.add_circle(&center, radius);
            snapshot.append_stroke(
                &track.to_path(),
                &stroke,
                &gdk::RGBA::new(1.0, 1.0, 1.0, RING_TRACK_ALPHA),
            );
            if share.fraction > 0.0 {
                stroke.set_line_cap(gsk::LineCap::Round);
                snapshot.append_stroke(
                    &arc_path(center, radius, share.fraction),
                    &stroke,
                    &ring.color(),
                );
            }
        }
    }

    /// The arc clockwise from the top over `fraction` of the circle.
    fn arc_path(center: graphene::Point, radius: f32, fraction: f32) -> gsk::Path {
        let path = gsk::PathBuilder::new();
        if fraction >= 1.0 {
            path.add_circle(&center, radius);
            return path.to_path();
        }
        let point_at = |angle: f32| {
            (
                radius.mul_add(angle.cos(), center.x()),
                radius.mul_add(angle.sin(), center.y()),
            )
        };
        let start = -FRAC_PI_2;
        let (start_x, start_y) = point_at(start);
        let (end_x, end_y) = point_at(fraction.mul_add(TAU, start));
        path.move_to(start_x, start_y);
        path.svg_arc_to(radius, radius, 0.0, fraction > 0.5, true, end_x, end_y);
        path.to_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_fills_to_the_share_in_the_usage_meters_colors() {
        let ring = |percent| RingShare::from_percent(Some(percent)).unwrap();
        assert_eq!((ring(0).fraction, ring(0).class), (0.0, "usage-low"));
        assert_eq!((ring(42).fraction, ring(42).class), (0.42, "usage-low"));
        assert_eq!(ring(65).class, "usage-mid");
        assert_eq!(ring(85).class, "usage-high");
        assert_eq!(ring(100).fraction, 1.0);
        assert_eq!(ring(42).tooltip(), "42% of context");
        assert_eq!(RingShare::from_percent(None), None);
    }
}
