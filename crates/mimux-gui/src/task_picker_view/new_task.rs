//! The New task row, after the MUX-0379 pick: a faint plus in the ID column, a muted "New task",
//! the title, and the project the task joins at the row's end, dimmed while the shown tab has no
//! project. Its preview echoes the search text in monospace above the task pwf drafts from it,
//! and the command box holds the session line with the task to come in its ID's place.

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::task_picker::{TaskPickerNewTaskPreview, TaskPickerNewTaskRow};

use super::PreviewPane;
use crate::widget_parts::set_class;

/// As wide as a task ID such as `ATL-0042`, so the title lines up with the tasks' titles.
const ID_COLUMN_CHARS: i32 = 8;
/// How faint the command box draws the place of the ID pwf has yet to give.
const PLACEHOLDER_ALPHA: &str = "55%";

pub(super) fn row(row: &TaskPickerNewTaskRow) -> gtk4::Box {
    let widget = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["palette-row", "task-picker-row", "task-picker-new"])
        .build();
    set_class(&widget, "blocked", row.project.is_none());
    // The ring's column stays empty, so the plus lines up with the tasks' IDs.
    widget.append(&label("", &["task-picker-mark"]));
    let plus = label("+", &["task-picker-id", "task-picker-new-plus"]);
    plus.set_width_chars(ID_COLUMN_CHARS);
    plus.set_xalign(0.0);
    widget.append(&plus);
    widget.append(&label("New task", &["task-picker-new-label"]));
    widget.append(
        &gtk4::Label::builder()
            .label(&row.title)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .tooltip_text(&row.title)
            .css_classes(["task-picker-title"])
            .build(),
    );
    let (project, tooltip) = match &row.project {
        Some(project) => (
            format!("in {}", project.name),
            format!("Enter adds it to {}, then starts it", project.name),
        ),
        None => (
            "no project".to_owned(),
            "The shown tab is in no project, so the task has none to join".to_owned(),
        ),
    };
    let project = label(&project, &["task-picker-tiers"]);
    project.set_tooltip_text(Some(&tooltip));
    widget.append(&project);
    widget
}

impl PreviewPane {
    /// The search text as typed, then the task pwf drafts from it: faded while pwf reads a newer
    /// text, and the search text itself while pwf reads its first draft.
    pub(super) fn show_new_task(&self, preview: &TaskPickerNewTaskPreview) {
        self.content.set_visible(true);
        self.echo.set_label(&preview.shorthand);
        self.echo.set_visible(true);
        self.id.set_visible(preview.project.is_some());
        if let Some(project) = &preview.project {
            self.id.set_label(&format!("{}-new", project.id));
            self.meta
                .set_label(&format!("new task in {}", project.name));
        } else {
            self.meta.set_label("new task · no project");
        }
        set_class(&self.content, "reading", preview.reading);
        let failure = preview
            .draft
            .as_ref()
            .and_then(|draft| draft.as_ref().err());
        self.status.set_label(failure.map_or("", String::as_str));
        set_class(&self.status, "failure", failure.is_some());
        self.status.set_visible(failure.is_some());
        let drafted = preview.draft.as_ref().and_then(|draft| draft.as_ref().ok());
        if let Some(draft) = drafted {
            self.title.set_label(&draft.title);
            self.show_body(&draft.body, draft.body_cut);
        } else {
            self.title.set_label(preview.shorthand.trim());
            self.show_body("", false);
        }
        // Without a draft, a title would repeat the echo, unless pwf is about to draft it.
        self.title.set_visible(drafted.is_some() || preview.reading);
    }
}

/// The session line as Pango markup, the place of the task's ID faint.
pub(super) fn command_markup(before: &str, placeholder: &str, after: &str) -> String {
    format!(
        "{}<span alpha=\"{PLACEHOLDER_ALPHA}\">{}</span>{}",
        glib::markup_escape_text(before),
        glib::markup_escape_text(placeholder),
        glib::markup_escape_text(after),
    )
}

fn label(text: &str, classes: &[&str]) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .css_classes(classes.to_vec())
        .build()
}
