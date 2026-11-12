//! Finds widgets that spill out of their column: in every visible vertical box or row column under
//! a widget, each visible child must lie within the column's height and below its previous visible
//! sibling. A widget that a column above it measured too short gets more room from its own column
//! than that column was given, and draws over what follows it. Horizontal boxes go unchecked,
//! since a row's close button reaches past its line by a negative margin on purpose.

use gtk4::prelude::*;

use crate::agents_panel::row_column::RowColumn;

/// How far a child may reach past its box, for fractional scale rounding.
const TOLERANCE_PX: f32 = 0.5;
/// How much of a label's text names it.
const LABEL_CHARS_SHOWN: usize = 24;

/// Every child under `root` that spills out of its box or over its previous sibling, described.
pub(super) fn spills(root: &gtk4::Widget) -> Vec<String> {
    let mut found = Vec::new();
    visit(root, &mut found);
    found
}

fn visit(widget: &gtk4::Widget, found: &mut Vec<String>) {
    let stacks_children = widget.is::<RowColumn>()
        || widget
            .downcast_ref::<gtk4::Box>()
            .is_some_and(|column| column.orientation() == gtk4::Orientation::Vertical);
    if stacks_children {
        check_column(widget, found);
    }
    for child in laid_out_children(widget) {
        visit(&child, found);
    }
}

/// The children GTK lays out in `widget`: visible ones, without popovers and other surfaces.
fn laid_out_children(widget: &gtk4::Widget) -> impl Iterator<Item = gtk4::Widget> {
    std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling).filter(|child| {
        child.is_visible() && child.is_child_visible() && !child.is::<gtk4::Native>()
    })
}

fn check_column(column: &gtk4::Widget, found: &mut Vec<String>) {
    #[allow(clippy::cast_precision_loss)]
    let height = column.height() as f32;
    let mut previous: Option<(f32, gtk4::Widget)> = None;
    for child in laid_out_children(column) {
        let Some(bounds) = child.compute_bounds(column) else {
            continue;
        };
        let (top, bottom) = (bounds.y(), bounds.y() + bounds.height());
        if top < -TOLERANCE_PX || bottom > height + TOLERANCE_PX {
            found.push(format!(
                "{} spans {top:.1}..{bottom:.1} in {}, which is {height:.1} tall",
                describe(&child),
                describe(column),
            ));
        }
        if let Some((previous_bottom, previous)) = &previous
            && top < previous_bottom - TOLERANCE_PX
        {
            found.push(format!(
                "{} starts at {top:.1} in {}, above where {} ends at {previous_bottom:.1}",
                describe(&child),
                describe(column),
                describe(previous),
            ));
        }
        previous = Some((bottom, child));
    }
}

/// Such as `GtkBox.agent-row.zone-needs`, or a label's classes and first words.
fn describe(widget: &gtk4::Widget) -> String {
    let mut name = widget.type_().name().to_owned();
    for class in widget.css_classes() {
        name.push('.');
        name.push_str(&class);
    }
    if let Some(label) = widget.downcast_ref::<gtk4::Label>() {
        let text: String = label.label().chars().take(LABEL_CHARS_SHOWN).collect();
        name.push_str(" \"");
        name.push_str(&text);
        name.push('"');
    }
    name
}
