//! A column of rows that lays them out as a vertical box does, but always measures its height
//! for its width, whatever rows it holds.
//!
//! GTK caches whether a widget measures its height for its width, and clears that cache only
//! when a change reaches a widget it measured since the last change. A widget that is hidden, or
//! inside the sidebar's column before it first opens, is not measured, so a box that cached
//! "constant size" while it was empty kept it once a card arrived: GTK then measured the card at
//! its natural width, its text on one line, and gave it a slot shorter than the card, which drew
//! over the rows below. A column whose answer never changes leaves no such cache to go stale.

use gtk4::{glib, prelude::*};

glib::wrapper! {
    pub(crate) struct RowColumn(ObjectSubclass<imp::RowColumn>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl RowColumn {
    pub(super) fn new(class: &str) -> Self {
        let column: Self = glib::Object::new();
        column.add_css_class(class);
        column
    }

    /// Puts `row` after `previous`, or first without one, moving it here from wherever it was.
    pub(super) fn place(&self, row: &impl IsA<gtk4::Widget>, previous: Option<&gtk4::Widget>) {
        let row: &gtk4::Widget = row.as_ref();
        if row
            .parent()
            .is_some_and(|parent| parent != *self.upcast_ref::<gtk4::Widget>())
        {
            row.unparent();
        }
        row.insert_after(self, previous);
    }

    /// Puts `row` last.
    pub(super) fn append(&self, row: &impl IsA<gtk4::Widget>) {
        row.insert_before(self, None::<&gtk4::Widget>);
    }

    /// Takes every row out.
    pub(super) fn clear(&self) {
        while let Some(row) = self.first_child() {
            row.unparent();
        }
    }
}

mod imp {
    use gtk4::{glib, prelude::*, subclass::prelude::*};

    pub(crate) struct RowColumn {
        layout: gtk4::BoxLayout,
    }

    impl Default for RowColumn {
        fn default() -> Self {
            Self {
                layout: gtk4::BoxLayout::new(gtk4::Orientation::Vertical),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowColumn {
        const NAME: &'static str = "MimuxRowColumn";
        type Type = super::RowColumn;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for RowColumn {
        fn dispose(&self) {
            self.obj().clear();
        }
    }

    impl WidgetImpl for RowColumn {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.layout.measure(&*self.obj(), orientation, for_size)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.layout.allocate(&*self.obj(), width, height, baseline);
        }
    }
}
