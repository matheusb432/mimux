//! A row's project icon inside a ring filled to the share of its context window the agent used,
//! clockwise from the top in the usage meter's colors over a faint track, with the share in its
//! tooltip; without a known share the icon stands alone. GTK strokes the ring's path at the
//! display's own scale, so it stays sharp at any scale. The ring reaches past the icon's slot into
//! the row's padding, so rows keep their height and the icon its place beside the first line.
//! Around the ring, small marks of the agent's maker circle the icon, one for each running subagent
//! up to five and the count at the icon's corner past them; they turn while the icon shows, at a
//! [gentle rate](super::subagent_mark::ORBIT_FRAME_INTERVAL) on [one clock](super::orbit_clock),
//! and hold still where GNOME turns animations off.

use std::f32::consts::{FRAC_PI_2, TAU};

use gtk4::{glib, prelude::*, subclass::prelude::*};
use mimux_models::{ProjectColor, ProjectIcon};

use super::{
    PROJECT_ICON_PX,
    subagent_mark::OrbitMarks,
    usage::{USAGE_CLASSES, usage_class},
};
use crate::appearance_icon::AppearanceIconImage;

/// The gap between the icon's edge and the ring's inner edge.
const RING_GAP_PX: f32 = 1.0;
const RING_STROKE_PX: f32 = 2.0;
const RING_TRACK_ALPHA: f32 = 0.14;
/// The gap between the ring's outer edge and the circling marks.
const ORBIT_GAP_PX: f32 = 1.0;
const ORBIT_MARK_PX: f32 = 6.0;
const ORBIT_COUNT_FONT_PX: f64 = 8.0;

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
pub(crate) struct ContextRing {
    ring: RingedIcon,
    icon: AppearanceIconImage,
}

impl ContextRing {
    pub(crate) fn new() -> Self {
        let icon = AppearanceIconImage::new(PROJECT_ICON_PX);
        let ring: RingedIcon = glib::Object::new();
        ring.add_css_class("context-ring");
        icon.widget().set_parent(&ring);
        Self { ring, icon }
    }

    pub(crate) fn widget(&self) -> &gtk4::Widget {
        self.ring.upcast_ref()
    }

    pub(crate) fn show(&self, icon: &ProjectIcon, color: ProjectColor, percent: Option<u8>) {
        self.show_with_orbit(icon, color, percent, None);
    }

    /// Shows the icon in its ring with `orbit`'s marks circling it, and their summary below the
    /// share in its tooltip.
    pub(super) fn show_with_orbit(
        &self,
        icon: &ProjectIcon,
        color: ProjectColor,
        percent: Option<u8>,
        orbit: Option<(OrbitMarks, &str)>,
    ) {
        self.icon.show_project(icon, color);
        let imp = self.ring.imp();
        let share = RingShare::from_percent(percent);
        let share_changed = imp.share.replace(share) != share;
        let marks = orbit.map(|(marks, _)| marks);
        let orbit_changed = imp.orbit.replace(marks) != marks;
        if share_changed {
            for class in USAGE_CLASSES {
                self.ring.remove_css_class(class);
            }
            if let Some(share) = share {
                self.ring.add_css_class(share.class);
            }
        }
        let tooltip: Vec<String> = share
            .map(RingShare::tooltip)
            .into_iter()
            .chain(orbit.map(|(_, summary)| summary.to_owned()))
            .collect();
        let tooltip = tooltip.join("\n");
        self.ring
            .set_tooltip_text(Some(tooltip.as_str()).filter(|tooltip| !tooltip.is_empty()));
        if share_changed || orbit_changed {
            self.ring.queue_draw();
        }
        if orbit_changed {
            imp.follow_motion();
        }
    }
}

glib::wrapper! {
    /// Lays its icon out as its only child and draws the ring around it.
    struct RingedIcon(ObjectSubclass<imp::RingedIcon>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk4::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};

    use super::{
        FRAC_PI_2, ORBIT_COUNT_FONT_PX, ORBIT_GAP_PX, ORBIT_MARK_PX, OrbitMarks, RING_GAP_PX,
        RING_STROKE_PX, RING_TRACK_ALPHA, RingShare, TAU,
    };
    use crate::{
        agents_panel::{orbit_clock, subagent_mark::orbit_phase},
        harness_icon::{mark_color, snapshot_mark},
    };

    #[derive(Default)]
    pub(super) struct RingedIcon {
        pub(super) share: Cell<Option<RingShare>>,
        pub(super) orbit: Cell<Option<OrbitMarks>>,
        /// Whether the shared orbit clock redraws the circling marks.
        turning: Cell<bool>,
        /// The ring's paths for the size and share they were built for. GTK keeps a path's stroke
        /// rasterized while the same path draws it, and the orbit clock redraws the ring often.
        ring_paths: RefCell<Option<RingPaths>>,
    }

    struct RingPaths {
        /// The widget's width and height and the share's percent the paths were built for.
        key: (i32, i32, u8),
        track: gsk::Path,
        arc: Option<gsk::Path>,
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
            self.stop_turning();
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
            if let Some(orbit) = self.orbit.get() {
                self.snapshot_orbit(snapshot, orbit);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.follow_motion();
        }

        fn unmap(&self) {
            self.stop_turning();
            self.parent_unmap();
        }
    }

    impl RingedIcon {
        /// Turns the circling marks while there are any, the icon shows, and GNOME animates;
        /// otherwise they hold still.
        pub(super) fn follow_motion(&self) {
            let ring = self.obj();
            let turns = self.orbit.get().is_some()
                && ring.is_mapped()
                && ring.settings().is_gtk_enable_animations();
            if !turns {
                self.stop_turning();
                return;
            }
            if !self.turning.replace(true) {
                orbit_clock::start_turning(ring.upcast_ref());
            }
        }

        fn stop_turning(&self) {
            if self.turning.replace(false) {
                orbit_clock::stop_turning(self.obj().upcast_ref());
            }
        }

        /// The marks circling the ring, each spinning about its center, and their count at the
        /// icon's corner past the marks.
        fn snapshot_orbit(&self, snapshot: &gtk4::Snapshot, orbit: OrbitMarks) {
            let ring = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let (width, height) = (ring.width() as f32, ring.height() as f32);
            let radius = width.min(height) / 2.0
                + RING_GAP_PX
                + RING_STROKE_PX
                + ORBIT_GAP_PX
                + ORBIT_MARK_PX / 2.0;
            let phase = if self.turning.get() {
                orbit_phase(glib::monotonic_time())
            } else {
                0.0
            };
            let text = ring.color();
            let half = ORBIT_MARK_PX / 2.0;
            let bounds = graphene::Rect::new(-half, -half, ORBIT_MARK_PX, ORBIT_MARK_PX);
            for index in 0..orbit.shown {
                let angle = orbit.angle(index, phase);
                snapshot.save();
                snapshot.translate(&graphene::Point::new(
                    radius.mul_add(angle.cos(), width / 2.0),
                    radius.mul_add(angle.sin(), height / 2.0),
                ));
                snapshot.rotate(OrbitMarks::spin_degrees(index, phase));
                snapshot_mark(snapshot, orbit.harness, &bounds, &text);
                snapshot.restore();
            }
            if let Some(count) = orbit.overflow {
                let layout = ring.create_pango_layout(Some(&count.to_string()));
                let mut font = layout
                    .font_description()
                    .unwrap_or_else(|| ring.pango_context().font_description().unwrap_or_default());
                font.set_absolute_size(ORBIT_COUNT_FONT_PX * f64::from(pango::SCALE));
                font.set_weight(pango::Weight::Bold);
                layout.set_font_description(Some(&font));
                let (_, logical) = layout.pixel_extents();
                // Text extents are a few pixels, well within f32.
                #[allow(clippy::cast_precision_loss)]
                let (text_width, text_height) = (logical.width() as f32, logical.height() as f32);
                let backing = graphene::Rect::new(
                    width - text_width / 2.0 - 1.0,
                    height - text_height / 2.0,
                    text_width + 2.0,
                    text_height,
                );
                snapshot
                    .push_rounded_clip(&gsk::RoundedRect::from_rect(backing, text_height / 2.0));
                snapshot.append_color(&gdk::RGBA::new(0.07, 0.07, 0.09, 0.85), &backing);
                snapshot.pop();
                snapshot.save();
                snapshot.translate(&graphene::Point::new(backing.x() + 1.0, backing.y()));
                snapshot.append_layout(&layout, &mark_color(orbit.harness).unwrap_or(text));
                snapshot.restore();
            }
        }

        /// The track around the icon, and the arc over it in the widget's color.
        fn snapshot_ring(&self, snapshot: &gtk4::Snapshot, share: RingShare) {
            let ring = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let (width, height) = (ring.width() as f32, ring.height() as f32);
            let key = (ring.width(), ring.height(), share.percent);
            let mut paths = self.ring_paths.borrow_mut();
            if paths.as_ref().is_none_or(|paths| paths.key != key) {
                let center = graphene::Point::new(width / 2.0, height / 2.0);
                let radius = width.min(height) / 2.0 + RING_GAP_PX + RING_STROKE_PX / 2.0;
                let track = gsk::PathBuilder::new();
                track.add_circle(&center, radius);
                *paths = Some(RingPaths {
                    key,
                    track: track.to_path(),
                    arc: (share.fraction > 0.0).then(|| arc_path(center, radius, share.fraction)),
                });
            }
            let Some(paths) = paths.as_ref() else {
                return;
            };
            let stroke = gsk::Stroke::new(RING_STROKE_PX);
            snapshot.append_stroke(
                &paths.track,
                &stroke,
                &gdk::RGBA::new(1.0, 1.0, 1.0, RING_TRACK_ALPHA),
            );
            if let Some(arc) = &paths.arc {
                stroke.set_line_cap(gsk::LineCap::Round);
                snapshot.append_stroke(arc, &stroke, &ring.color());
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
