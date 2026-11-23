//! The bin a [`Motion`](super::Motion) moves its content in: it lays its one child out over its
//! whole allocation, offset by a translation that only it and its child see, so moving the
//! content lays out neither the bin's parent nor the child's own children.

use gtk4::{glib, prelude::*, subclass::prelude::*};

glib::wrapper! {
    pub(crate) struct MotionBin(ObjectSubclass<imp::MotionBin>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl MotionBin {
    /// A bin holding `child`, which must have no parent yet. It takes the child's alignment, so
    /// its parent gives it no more room than the child would have, and the child's clicks, so it
    /// passes on those the child would.
    pub(super) fn new(child: &impl IsA<gtk4::Widget>) -> Self {
        let bin: Self = glib::Object::builder()
            .property("halign", child.halign())
            .property("valign", child.valign())
            .property("can-target", child.can_target())
            .build();
        child.set_parent(&bin);
        bin
    }

    /// How far the content stands from its place, in logical pixels.
    #[cfg(test)]
    pub(super) fn offset(&self) -> (f32, f32) {
        self.imp().offset.get()
    }

    /// Moves the content `x` and `y` logical pixels from its place.
    pub(super) fn set_offset(&self, x: f32, y: f32) {
        if self.imp().offset.replace((x, y)) != (x, y) {
            self.queue_allocate();
        }
    }
}

mod imp {
    use std::cell::Cell;

    use gtk4::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

    #[derive(Default)]
    pub(crate) struct MotionBin {
        /// How far the content stands from its place, in logical pixels.
        pub(super) offset: Cell<(f32, f32)>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MotionBin {
        const NAME: &'static str = "MimuxMotionBin";
        type Type = super::MotionBin;
        type ParentType = gtk4::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("motion");
        }
    }

    impl ObjectImpl for MotionBin {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for MotionBin {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            self.obj()
                .first_child()
                .map_or(gtk4::SizeRequestMode::ConstantSize, |child| {
                    child.request_mode()
                })
        }

        fn compute_expand(&self, hexpand: &mut bool, vexpand: &mut bool) {
            if let Some(child) = self.obj().first_child() {
                *hexpand = child.compute_expand(gtk4::Orientation::Horizontal);
                *vexpand = child.compute_expand(gtk4::Orientation::Vertical);
            }
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.obj()
                .first_child()
                .map_or((0, 0, -1, -1), |child| child.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.obj().first_child() else {
                return;
            };
            let (x, y) = self.offset.get();
            let transform = (x != 0.0 || y != 0.0)
                .then(|| gsk::Transform::new().translate(&graphene::Point::new(x, y)));
            child.allocate(width, height, baseline, transform);
        }
    }
}
