//! A footer's hints, side by side from the start of their line and wrapping onto the next one as
//! words do once a line has no room left, so a narrow card neither cuts nor widens them. It stands
//! in for libadwaita's `WrapBox`, which arrived after the libadwaita this crate builds against;
//! GTK's `FlowBox` lines its children up in columns, and given only the room it asks for, it
//! stacks them one per line.

use gtk4::{glib, prelude::*, subclass::prelude::*};

glib::wrapper! {
    pub(crate) struct HintWrap(ObjectSubclass<imp::HintWrap>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl HintWrap {
    /// `spacing_px` between hints on a line and `line_spacing_px` between lines.
    pub(crate) fn new(spacing_px: i32, line_spacing_px: i32) -> Self {
        let wrap: Self = glib::Object::new();
        wrap.imp().spacing_px.set(spacing_px);
        wrap.imp().line_spacing_px.set(line_spacing_px);
        wrap
    }

    pub(crate) fn append(&self, hint: &impl IsA<gtk4::Widget>) {
        hint.set_parent(self);
    }

    pub(crate) fn remove_all(&self) {
        while let Some(hint) = self.first_child() {
            hint.unparent();
        }
    }

    /// The shown hints, each with its least width and its natural size.
    fn measured_hints(&self) -> Vec<MeasuredHint> {
        std::iter::successors(self.first_child(), gtk4::Widget::next_sibling)
            .filter(gtk4::Widget::should_layout)
            .map(|widget| {
                let (width_min, width, _, _) = widget.measure(gtk4::Orientation::Horizontal, -1);
                let (_, height, _, _) = widget.measure(gtk4::Orientation::Vertical, width);
                MeasuredHint {
                    widget,
                    width_min,
                    natural: Size { width, height },
                }
            })
            .collect()
    }

    fn spacing(&self) -> Spacing {
        Spacing {
            between_px: self.imp().spacing_px.get(),
            lines_px: self.imp().line_spacing_px.get(),
        }
    }

    fn measure_hints(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
        let hints = self.measured_hints();
        let sizes: Vec<Size> = hints.iter().map(|hint| hint.natural).collect();
        let spacing = self.spacing();
        let one_line = one_line_width(&sizes, spacing);
        if orientation == gtk4::Orientation::Horizontal {
            let width_min = hints.iter().map(|hint| hint.width_min).max();
            return (width_min.unwrap_or(0), one_line, -1, -1);
        }
        let width = if for_size < 0 { one_line } else { for_size };
        let (_, height) = place(&sizes, width, spacing);
        (height, height, -1, -1)
    }

    fn allocate_hints(&self, width: i32) {
        let hints = self.measured_hints();
        let sizes: Vec<Size> = hints.iter().map(|hint| hint.natural).collect();
        let (places, _) = place(&sizes, width, self.spacing());
        for (hint, place) in hints.iter().zip(places) {
            hint.widget.size_allocate(
                &gtk4::Allocation::new(place.x, place.y, place.width, place.height),
                -1,
            );
        }
    }
}

struct MeasuredHint {
    widget: gtk4::Widget,
    width_min: i32,
    natural: Size,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Size {
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Place {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Clone, Copy, Debug)]
struct Spacing {
    between_px: i32,
    lines_px: i32,
}

/// The width of `sizes` side by side on one line.
fn one_line_width(sizes: &[Size], spacing: Spacing) -> i32 {
    let gaps = i32::try_from(sizes.len().saturating_sub(1)).unwrap_or(i32::MAX);
    sizes
        .iter()
        .map(|size| size.width)
        .sum::<i32>()
        .saturating_add(gaps.saturating_mul(spacing.between_px))
}

/// Where each of `sizes` goes within `width`, and the height they take: side by side from the start
/// of a line, and onto the next line once the line has no room left. A hint wider than `width`
/// takes a line of its own, cut to it, and each line is as tall as its tallest hint.
fn place(sizes: &[Size], width: i32, spacing: Spacing) -> (Vec<Place>, i32) {
    let mut places: Vec<Place> = Vec::with_capacity(sizes.len());
    let mut line_start = 0;
    let mut line_top = 0;
    let mut line_height = 0;
    let mut x = 0;
    for (index, size) in sizes.iter().enumerate() {
        let hint_width = size.width.min(width);
        if index > line_start && x + spacing.between_px + hint_width > width {
            finish_line(&mut places[line_start..], line_height);
            line_top += line_height + spacing.lines_px;
            line_start = index;
            line_height = 0;
            x = 0;
        } else if index > line_start {
            x += spacing.between_px;
        }
        places.push(Place {
            x,
            y: line_top,
            width: hint_width,
            height: size.height,
        });
        x += hint_width;
        line_height = line_height.max(size.height);
    }
    finish_line(&mut places[line_start..], line_height);
    let height = if places.is_empty() {
        0
    } else {
        line_top + line_height
    };
    (places, height)
}

/// Gives the line's hints its height, so each centers its keys and words on the line.
fn finish_line(line: &mut [Place], height: i32) {
    for place in line {
        place.height = height;
    }
}

mod imp {
    use std::cell::Cell;

    use gtk4::{glib, subclass::prelude::*};

    #[derive(Default)]
    pub(crate) struct HintWrap {
        pub(super) spacing_px: Cell<i32>,
        pub(super) line_spacing_px: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HintWrap {
        const NAME: &'static str = "MimuxHintWrap";
        type Type = super::HintWrap;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for HintWrap {
        fn dispose(&self) {
            self.obj().remove_all();
        }
    }

    impl WidgetImpl for HintWrap {
        fn request_mode(&self) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.obj().measure_hints(orientation, for_size)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            self.obj().allocate_hints(width);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACING: Spacing = Spacing {
        between_px: 10,
        lines_px: 4,
    };

    fn size(width: i32) -> Size {
        Size { width, height: 20 }
    }

    fn place_at(x: i32, y: i32, width: i32) -> Place {
        Place {
            x,
            y,
            width,
            height: 20,
        }
    }

    #[test]
    fn hints_that_fit_share_one_line_from_its_start() {
        let (places, height) = place(&[size(30), size(40)], 200, SPACING);
        assert_eq!(places, [place_at(0, 0, 30), place_at(40, 0, 40)]);
        assert_eq!(height, 20);
        assert_eq!(one_line_width(&[size(30), size(40)], SPACING), 80);
    }

    #[test]
    fn a_hint_past_the_line_starts_the_next() {
        let (places, height) = place(&[size(30), size(40), size(50)], 85, SPACING);
        assert_eq!(
            places,
            [place_at(0, 0, 30), place_at(40, 0, 40), place_at(0, 24, 50)]
        );
        assert_eq!(height, 44);
    }

    #[test]
    fn a_line_is_as_tall_as_its_tallest_hint() {
        let sizes = [
            size(30),
            Size {
                width: 30,
                height: 26,
            },
        ];
        let (places, height) = place(&sizes, 100, SPACING);
        assert!(places.iter().all(|place| place.height == 26), "{places:?}");
        assert_eq!(height, 26);
    }

    #[test]
    fn a_hint_wider_than_the_line_takes_a_line_cut_to_it() {
        let (places, height) = place(&[size(30), size(120)], 100, SPACING);
        assert_eq!(places, [place_at(0, 0, 30), place_at(0, 24, 100)]);
        assert_eq!(height, 44);
    }

    #[test]
    fn no_hints_take_no_room() {
        assert_eq!(place(&[], 100, SPACING), (Vec::new(), 0));
    }
}
