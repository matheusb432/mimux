//! A widget of a fixed content size that draws through `GtkSnapshot`, as `GtkDrawingArea` draws
//! through cairo. GTK's GPU renderer rasterizes a cairo node again on every frame that shows it,
//! such as each frame of a panel's motion, where it draws color nodes under rounded clips without
//! rasterizing and keeps a path's fill or stroke for as long as the same path object draws it; so
//! the drawing builds its paths once and draws those.

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use mimux_models::rgb_color::RgbColor;

/// Draws an area of the given size in the area's own color.
type Draw = dyn Fn(&gtk4::Snapshot, graphene::Size, &gdk::RGBA);

glib::wrapper! {
    pub(crate) struct SnapshotArea(ObjectSubclass<imp::SnapshotArea>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl SnapshotArea {
    /// An area at least `width_px` by `height_px` that `draw` fills on each snapshot.
    pub(crate) fn new(
        width_px: i32,
        height_px: i32,
        draw: impl Fn(&gtk4::Snapshot, graphene::Size, &gdk::RGBA) + 'static,
    ) -> Self {
        let area: Self = glib::Object::builder()
            .property("width-request", width_px)
            .property("height-request", height_px)
            .build();
        area.imp().draw.replace(Some(Box::new(draw)));
        area
    }
}

/// Fills `bounds` with `color` inside corners of `radius`.
pub(crate) fn append_rounded_color(
    snapshot: &gtk4::Snapshot,
    bounds: graphene::Rect,
    radius: f32,
    color: &gdk::RGBA,
) {
    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(bounds, radius));
    snapshot.append_color(color, &bounds);
    snapshot.pop();
}

/// A disc of `radius` around `center`.
pub(crate) fn append_disc(
    snapshot: &gtk4::Snapshot,
    center: graphene::Point,
    radius: f32,
    color: &gdk::RGBA,
) {
    let bounds = graphene::Rect::new(
        center.x() - radius,
        center.y() - radius,
        radius * 2.0,
        radius * 2.0,
    );
    append_rounded_color(snapshot, bounds, radius, color);
}

pub(crate) fn opaque_rgba(color: RgbColor) -> gdk::RGBA {
    let [red, green, blue] = color.components();
    gdk::RGBA::new(
        f32::from(red) / 255.0,
        f32::from(green) / 255.0,
        f32::from(blue) / 255.0,
        1.0,
    )
}

/// `color` with its alpha multiplied by `alpha`.
pub(crate) fn faded(color: &gdk::RGBA, alpha: f32) -> gdk::RGBA {
    color.with_alpha(color.alpha() * alpha)
}

mod imp {
    use std::cell::RefCell;

    use gtk4::{glib, graphene, prelude::*, subclass::prelude::*};

    use super::Draw;

    #[derive(Default)]
    pub(crate) struct SnapshotArea {
        pub(super) draw: RefCell<Option<Box<Draw>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SnapshotArea {
        const NAME: &'static str = "MimuxSnapshotArea";
        type Type = super::SnapshotArea;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for SnapshotArea {}

    impl WidgetImpl for SnapshotArea {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let area = self.obj();
            // Widget sizes are whole pixels, well within f32.
            #[allow(clippy::cast_precision_loss)]
            let size = graphene::Size::new(area.width() as f32, area.height() as f32);
            if let Some(draw) = self.draw.borrow().as_ref() {
                draw(snapshot, size, &area.color());
            }
        }
    }
}
