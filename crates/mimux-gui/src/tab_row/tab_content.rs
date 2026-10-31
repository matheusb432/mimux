//! A tab's content: the session mark, the project icon, the name, and the program title from the
//! start, the host monogram and the close button at the end. [`TabParts::fit`] decides what shows;
//! a cut name fades out over its last pixels instead of ending in an ellipsis.

use gtk4::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use super::tab_fit::{PART_SPACING_PX, TabParts};

/// How far a cut name fades out, as the pick's mask does; a moving tab narrower than its content
/// ends in the same fade.
const NAME_FADE_PX: f32 = 22.0;

/// The widgets a tab lays out; hidden ones take no room.
pub(super) struct TabChildren {
    pub(super) mark: gtk4::Widget,
    pub(super) icon: gtk4::Widget,
    pub(super) name: gtk4::Label,
    pub(super) program: gtk4::Label,
    pub(super) host: gtk4::Widget,
    pub(super) close: gtk4::Widget,
}

impl TabChildren {
    fn all(&self) -> [&gtk4::Widget; 6] {
        [
            &self.mark,
            &self.icon,
            self.name.upcast_ref(),
            self.program.upcast_ref(),
            &self.host,
            &self.close,
        ]
    }

    /// The natural widths of the children the tab shows when it has room.
    fn parts(&self) -> TabParts {
        let width = |child: &gtk4::Widget| {
            child
                .is_visible()
                .then(|| child.measure(gtk4::Orientation::Horizontal, -1).1)
        };
        TabParts {
            mark: width(&self.mark),
            icon: width(&self.icon),
            name: width(self.name.upcast_ref()).unwrap_or_default(),
            program: width(self.program.upcast_ref()),
            host: width(&self.host),
            close: width(&self.close),
        }
    }
}

/// Where the last allocation placed the name, and how much of it shows.
#[derive(Clone, Copy, Default)]
struct NameCut {
    x: i32,
    shown: i32,
    natural: i32,
}

glib::wrapper! {
    pub(crate) struct TabContent(ObjectSubclass<imp::TabContent>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TabContent {
    pub(super) fn new(children: TabChildren) -> Self {
        let content: Self = glib::Object::new();
        content.set_overflow(gtk4::Overflow::Hidden);
        for child in children.all() {
            child.set_parent(&content);
        }
        content.imp().children.get_or_init(|| children);
        content
    }

    fn measure_parts(&self, orientation: gtk4::Orientation) -> (i32, i32, i32, i32) {
        let Some(children) = self.imp().children.get() else {
            return (0, 0, -1, -1);
        };
        if orientation == gtk4::Orientation::Horizontal {
            let parts = children.parts();
            return (parts.width_min(), parts.width_natural(), -1, -1);
        }
        let (minimum, natural) = children
            .all()
            .into_iter()
            .filter(|child| child.is_visible())
            .map(|child| child.measure(orientation, -1))
            .fold(
                (0, 0),
                |(minimum, natural), (child_minimum, child_natural, _, _)| {
                    (minimum.max(child_minimum), natural.max(child_natural))
                },
            );
        (minimum, natural, -1, -1)
    }

    /// Lays the session mark, project icon, name, and program title out from the start and the
    /// close button and host monogram from the end, hiding what [`TabParts::fit`] leaves out.
    fn allocate_parts(&self, width: i32, height: i32) {
        let Some(children) = self.imp().children.get() else {
            return;
        };
        let parts = children.parts();
        let fit = parts.fit(width);
        children
            .program
            .set_child_visible(fit.program_width.is_some());
        children.host.set_child_visible(fit.host_shown);
        let mut start = 0;
        if let Some(mark) = parts.mark {
            place(&children.mark, start, mark, height);
            start += mark + PART_SPACING_PX;
        }
        if let Some(icon) = parts.icon {
            place(&children.icon, start, icon, height);
            start += icon + PART_SPACING_PX;
        }
        place(children.name.upcast_ref(), start, parts.name, height);
        self.imp().name_cut.set(NameCut {
            x: start,
            shown: fit.name_width,
            natural: parts.name,
        });
        if let Some(program) = fit.program_width {
            let program_start = start + fit.name_width + PART_SPACING_PX;
            place(
                children.program.upcast_ref(),
                program_start,
                program,
                height,
            );
        }
        let mut end = width;
        if let Some(close) = parts.close {
            end -= close;
            place(&children.close, end, close, height);
            end -= PART_SPACING_PX;
        }
        if let Some(host) = parts.host.filter(|_| fit.host_shown) {
            place(&children.host, end - host, host, height);
        }
    }

    fn snapshot_parts(&self, snapshot: &gtk4::Snapshot) {
        let Some(children) = self.imp().children.get() else {
            return;
        };
        for child in children.all() {
            if child == children.name.upcast_ref::<gtk4::Widget>() {
                self.snapshot_name(child, snapshot);
            } else {
                self.snapshot_child(child, snapshot);
            }
        }
    }

    /// Draws the name whole, or clipped to its share with its end faded out.
    fn snapshot_name(&self, name: &gtk4::Widget, snapshot: &gtk4::Snapshot) {
        let cut = self.imp().name_cut.get();
        if cut.shown >= cut.natural {
            self.snapshot_child(name, snapshot);
            return;
        }
        if cut.shown <= 0 {
            return;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "widget sizes are far below f32's exact integer range"
        )]
        let (x, shown, height) = (cut.x as f32, cut.shown as f32, self.height() as f32);
        snapshot_with_faded_end(
            snapshot,
            &graphene::Rect::new(x, 0.0, shown, height),
            || {
                self.snapshot_child(name, snapshot);
            },
        );
    }
}

/// Draws what `draw` draws, clipped to `bounds` with its end fading out over the last
/// [`NAME_FADE_PX`], as a cut name ends.
pub(super) fn snapshot_with_faded_end(
    snapshot: &gtk4::Snapshot,
    bounds: &graphene::Rect,
    draw: impl FnOnce(),
) {
    let (x, shown) = (bounds.x(), bounds.width());
    snapshot.push_clip(bounds);
    snapshot.push_mask(gsk::MaskMode::Alpha);
    snapshot.append_linear_gradient(
        bounds,
        &graphene::Point::new(x + (shown - NAME_FADE_PX).max(0.0), 0.0),
        &graphene::Point::new(x + shown, 0.0),
        &[
            gsk::ColorStop::new(0.0, gdk::RGBA::BLACK),
            gsk::ColorStop::new(1.0, gdk::RGBA::TRANSPARENT),
        ],
    );
    snapshot.pop();
    draw();
    snapshot.pop();
    snapshot.pop();
}

/// Allocates `child` at `x` and `width`, centered vertically at its natural height.
fn place(child: &gtk4::Widget, x: i32, width: i32, height: i32) {
    let (_, natural, _, _) = child.measure(gtk4::Orientation::Vertical, width);
    let child_height = natural.min(height);
    child.size_allocate(
        &gtk4::Allocation::new(x, (height - child_height) / 2, width, child_height),
        -1,
    );
}

mod imp {
    use std::cell::{Cell, OnceCell};

    use gtk4::{glib, prelude::*, subclass::prelude::*};

    use super::{NameCut, TabChildren};

    #[derive(Default)]
    pub(crate) struct TabContent {
        pub(super) children: OnceCell<TabChildren>,
        pub(super) name_cut: Cell<NameCut>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TabContent {
        const NAME: &'static str = "MimuxTabContent";
        type Type = super::TabContent;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TabContent {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TabContent {
        fn measure(&self, orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            self.obj().measure_parts(orientation)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.obj().allocate_parts(width, height);
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            self.obj().snapshot_parts(snapshot);
        }
    }
}
