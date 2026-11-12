//! A searching card's body, the palette's or the task picker's, between its search field and what
//! follows: the notice at the top, then the rows, or the message that none match, in the rest. Its
//! natural height stays the same whatever it holds, so the card keeps its size while a search
//! narrows the rows; only a shorter window shrinks it, and the rows then scroll.

use gtk4::{glib, prelude::*, subclass::prelude::*};

/// The widgets a body lays out; hidden ones take no room.
pub(crate) struct BodyChildren {
    pub(crate) notice: gtk4::Widget,
    pub(crate) rows: gtk4::Widget,
    pub(crate) empty: gtk4::Widget,
}

impl BodyChildren {
    fn all(&self) -> [&gtk4::Widget; 3] {
        [&self.notice, &self.rows, &self.empty]
    }

    /// The least height the rows and the empty message, which share the space under the notice,
    /// need at `width`.
    fn content_height_min(&self, width: i32) -> i32 {
        height_min(&self.rows, width).max(height_min(&self.empty, width))
    }
}

glib::wrapper! {
    pub(crate) struct CardBody(ObjectSubclass<imp::CardBody>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl CardBody {
    pub(crate) fn new(children: BodyChildren, height_px: i32) -> Self {
        let body: Self = glib::Object::new();
        for child in children.all() {
            child.set_parent(&body);
        }
        body.imp().children.get_or_init(|| children);
        body.imp().height_px.set(height_px);
        body
    }

    fn measure_children(
        &self,
        orientation: gtk4::Orientation,
        for_size: i32,
    ) -> (i32, i32, i32, i32) {
        let Some(children) = self.imp().children.get() else {
            return (0, 0, -1, -1);
        };
        if orientation == gtk4::Orientation::Horizontal {
            let (minimum, natural) = children
                .all()
                .into_iter()
                .filter(|child| child.should_layout())
                .map(|child| child.measure(orientation, -1))
                .fold(
                    (0, 0),
                    |(minimum, natural), (child_min, child_nat, _, _)| {
                        (minimum.max(child_min), natural.max(child_nat))
                    },
                );
            return (minimum, natural, -1, -1);
        }
        let minimum =
            height_min(&children.notice, for_size) + children.content_height_min(for_size);
        (minimum, minimum.max(self.imp().height_px.get()), -1, -1)
    }

    fn allocate_children(&self, width: i32, height: i32) {
        let Some(children) = self.imp().children.get() else {
            return;
        };
        let notice_height = if children.notice.should_layout() {
            let (minimum, natural, _, _) =
                children.notice.measure(gtk4::Orientation::Vertical, width);
            natural
                .min(height - children.content_height_min(width))
                .max(minimum)
        } else {
            0
        };
        if children.notice.should_layout() {
            children
                .notice
                .size_allocate(&gtk4::Allocation::new(0, 0, width, notice_height), -1);
        }
        let content = gtk4::Allocation::new(0, notice_height, width, height - notice_height);
        for child in [&children.rows, &children.empty] {
            if child.should_layout() {
                child.size_allocate(&content, -1);
            }
        }
    }
}

fn height_min(child: &gtk4::Widget, width: i32) -> i32 {
    if child.should_layout() {
        child.measure(gtk4::Orientation::Vertical, width).0
    } else {
        0
    }
}

mod imp {
    use std::cell::{Cell, OnceCell};

    use gtk4::{glib, prelude::*, subclass::prelude::*};

    use super::BodyChildren;

    #[derive(Default)]
    pub(crate) struct CardBody {
        pub(super) children: OnceCell<BodyChildren>,
        /// The natural height, which holds whatever the body shows.
        pub(super) height_px: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CardBody {
        const NAME: &'static str = "MimuxCardBody";
        type Type = super::CardBody;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CardBody {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for CardBody {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.obj().measure_children(orientation, for_size)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.obj().allocate_children(width, height);
        }
    }
}
