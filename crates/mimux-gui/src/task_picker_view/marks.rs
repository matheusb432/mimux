//! The tasks marked for one session, after the MUX-0543 pick: a strip between the search and the
//! list with how many of a session's tasks they take and a chip for each, its ID and the start of
//! its title, whose close button unmarks it even while the search hides its row; with nothing
//! marked, a faint line says which keys mark. Each task row starts with a ring, checked while the
//! task is marked, which a click toggles.

use std::rc::Rc;

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::task_picker::{
    TaskPickerCommand, TaskPickerMarkedTask, TaskPickerMarks, TaskPickerTaskRow,
};

use super::TaskPickerOverlay;
use crate::widget_parts::set_class;

/// How much of a title a chip shows, which keeps a session's chips within two lines of the card.
const CHIP_TITLE_CHARS_MAX: i32 = 16;

pub(super) struct MarksStrip {
    widget: gtk4::Box,
    count: gtk4::Label,
    chips: gtk4::FlowBox,
    hint: gtk4::Label,
}

impl MarksStrip {
    pub(super) fn new() -> Self {
        let count = gtk4::Label::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["task-picker-marks-count"])
            .build();
        // Starting at its natural width, the box keeps each chip as wide as its text until the
        // chips need a second line.
        let chips = gtk4::FlowBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .homogeneous(false)
            .hexpand(true)
            .halign(gtk4::Align::Start)
            .valign(gtk4::Align::Center)
            .column_spacing(6)
            .row_spacing(6)
            .build();
        let hint = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["task-picker-marks-hint"])
            .build();
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["task-picker-marks"])
            .build();
        widget.append(&count);
        widget.append(&chips);
        widget.append(&hint);
        Self {
            widget,
            count,
            chips,
            hint,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.widget
    }

    pub(super) fn show(&self, picker: &Rc<TaskPickerOverlay>, marks: &TaskPickerMarks) {
        self.chips.remove_all();
        let marked = marks.tasks.len();
        let any = marked > 0;
        self.count
            .set_label(&format!("{marked} of {}", marks.tasks_max));
        self.count.set_tooltip_text(Some(&format!(
            "Enter starts the marked tasks in one session, which takes at most {}",
            marks.tasks_max
        )));
        set_class(&self.count, "full", marked >= marks.tasks_max);
        self.hint.set_label(&format!(
            "Tab marks tasks to start them together in one session, up to {}; Alt+G marks a \
             task's pwf group, and Alt+B its blocker chain",
            marks.tasks_max
        ));
        for task in &marks.tasks {
            self.chips.append(&chip(picker, task));
        }
        self.count.set_visible(any);
        self.chips.set_visible(any);
        self.hint.set_visible(!any);
        set_class(&self.widget, "empty", !any);
    }
}

/// A marked task's chip: its ID, the start of its title, and a button that unmarks it.
fn chip(picker: &Rc<TaskPickerOverlay>, task: &TaskPickerMarkedTask) -> gtk4::Box {
    let widget = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .tooltip_text(&task.title)
        .css_classes(["task-picker-mark-chip"])
        .build();
    widget.append(
        &gtk4::Label::builder()
            .label(task.task.as_ref())
            .css_classes(["task-picker-mark-chip-id"])
            .build(),
    );
    widget.append(
        &gtk4::Label::builder()
            .label(&task.title)
            .max_width_chars(CHIP_TITLE_CHARS_MAX)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["task-picker-mark-chip-title"])
            .build(),
    );
    let unmark = gtk4::Button::builder()
        .icon_name("window-close-symbolic")
        .focusable(false)
        .focus_on_click(false)
        .valign(gtk4::Align::Center)
        .tooltip_text(format!("Unmark {}", task.task))
        .css_classes(["flat", "circular", "task-picker-unmark"])
        .build();
    let id = task.task.clone();
    unmark.connect_clicked(glib::clone!(
        #[weak]
        picker,
        move |_| picker.send_later(vec![TaskPickerCommand::ToggleMarkOf(id.clone())])
    ));
    widget.append(&unmark);
    widget
}

/// A task row's ring, checked while the task is marked; a click highlights the row and toggles
/// its mark.
pub(super) fn ring(
    picker: &Rc<TaskPickerOverlay>,
    index: usize,
    row: &TaskPickerTaskRow,
) -> gtk4::Label {
    let ring = gtk4::Label::builder()
        .label(if row.marked { "✓" } else { "" })
        .valign(gtk4::Align::Center)
        .tooltip_text(if row.marked {
            "Marked; Tab or a click unmarks it"
        } else {
            "Tab or a click marks it for a session of several tasks"
        })
        .css_classes(["task-picker-mark", "ring"])
        .build();
    let click = gtk4::GestureClick::new();
    let id = row.task.clone();
    click.connect_released(glib::clone!(
        #[weak]
        picker,
        move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            picker.send_later(vec![
                TaskPickerCommand::Highlight(index),
                TaskPickerCommand::ToggleMarkOf(id.clone()),
            ]);
        }
    ));
    ring.add_controller(click);
    ring
}
