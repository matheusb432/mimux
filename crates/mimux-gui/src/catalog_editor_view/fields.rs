//! The details pages' rows: a label beside its control, with what the field is for and why its
//! value is refused below it, in titled groups.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, pango, prelude::*};
use mimux_gui::window_shell::catalog_editor::{FIELD_CHARS_MAX, TextFieldView};

use crate::{
    choice_button::ChoiceButton, overlay_layer::OverlayLayer, stage_card::GuardedText,
    widget_parts::set_class,
};

const LABEL_WIDTH_PX: i32 = 148;
const ROW_SPACING_PX: i32 = 12;
const CHOICE_WIDTH_PX: i32 = 260;

/// A group's rows under its title.
pub(super) fn group(title: &str, rows: &[&gtk4::Box]) -> gtk4::Box {
    let group = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["catalog-group"])
        .build();
    group.append(
        &gtk4::Label::builder()
            .label(title)
            .xalign(0.0)
            .css_classes(["catalog-group-title"])
            .build(),
    );
    for row in rows {
        group.append(*row);
    }
    group
}

pub(super) fn hint(text: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .label(text)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .css_classes(["catalog-hint"])
        .build()
}

/// `control` beside `label`, over `below`.
pub(super) fn row(
    label: &str,
    control: &impl IsA<gtk4::Widget>,
    below: &[&gtk4::Label],
) -> gtk4::Box {
    let name = gtk4::Label::builder()
        .label(label)
        .xalign(0.0)
        .valign(gtk4::Align::Start)
        .width_request(LABEL_WIDTH_PX)
        .wrap(true)
        .css_classes(["catalog-label"])
        .build();
    let column = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .hexpand(true)
        .build();
    column.append(control);
    for text in below {
        column.append(*text);
    }
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(ROW_SPACING_PX)
        .css_classes(["catalog-row"])
        .build();
    row.append(&name);
    row.append(&column);
    row
}

pub(super) struct TextRow {
    root: gtk4::Box,
    line: gtk4::Box,
    frame: gtk4::Box,
    text: GuardedText,
    hint: Option<gtk4::Label>,
    error: gtk4::Label,
}

impl TextRow {
    /// A field whose edits reach `edited`.
    pub(super) fn new(
        label: &str,
        (placeholder, hint_text): (&str, Option<&str>),
        edited: impl Fn(String) + 'static,
    ) -> Self {
        let text = gtk4::Text::builder()
            .max_length(i32::try_from(FIELD_CHARS_MAX).unwrap_or(i32::MAX))
            .placeholder_text(placeholder)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        text.update_property(&[gtk4::accessible::Property::Label(label)]);
        let frame = gtk4::Box::builder()
            .hexpand(true)
            .css_classes(["catalog-field"])
            .build();
        frame.append(&text);
        let line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        line.append(&frame);
        let error = hint("");
        error.add_css_class("failure");
        error.set_visible(false);
        let hint = hint_text.map(hint);
        let below: Vec<_> = hint.iter().chain([&error]).collect();
        Self {
            root: row(label, &line, &below),
            line,
            frame,
            text: GuardedText::new(text, edited),
            hint,
            error,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) const fn text(&self) -> &gtk4::Text {
        self.text.widget()
    }

    /// Adds `widget` after the field, on its line.
    pub(super) fn append(&self, widget: &impl IsA<gtk4::Widget>) {
        self.line.append(widget);
    }

    pub(super) fn focus(&self) {
        self.text().grab_focus_without_selecting();
    }

    pub(super) fn show(&self, view: &TextFieldView) {
        self.text.write(&view.text);
        set_class(&self.frame, "invalid", view.error.is_some());
        self.error
            .set_label(view.error.as_deref().unwrap_or_default());
        self.error.set_visible(view.error.is_some());
        if let Some(hint) = &self.hint {
            hint.set_visible(view.error.is_none());
        }
    }
}

pub(super) struct SwitchRow {
    root: gtk4::Box,
    switch: gtk4::Switch,
    changed: glib::SignalHandlerId,
}

impl SwitchRow {
    pub(super) fn new(label: &str, hint_text: &str, changed: impl Fn(bool) + 'static) -> Self {
        let switch = gtk4::Switch::builder()
            .halign(gtk4::Align::Start)
            .css_classes(["catalog-switch"])
            .build();
        switch.update_property(&[gtk4::accessible::Property::Label(label)]);
        let changed = switch.connect_active_notify(move |switch| changed(switch.is_active()));
        Self {
            root: row(label, &switch, &[&hint(hint_text)]),
            switch,
            changed,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, active: bool) {
        if self.switch.is_active() != active {
            self.switch.block_signal(&self.changed);
            self.switch.set_active(active);
            self.switch.unblock_signal(&self.changed);
        }
    }
}

/// A choice from a list that may change, whose button opens it on the window's overlay layer.
pub(super) struct ChoiceRow {
    root: gtk4::Box,
    place: gtk4::Box,
    layer: OverlayLayer,
    name: String,
    labels: RefCell<Vec<String>>,
    button: RefCell<Option<Rc<ChoiceButton>>>,
    chosen: Rc<dyn Fn(usize)>,
}

impl ChoiceRow {
    /// A row that tells `chosen` the position of each choice the user makes.
    pub(super) fn new(
        layer: &OverlayLayer,
        label: &str,
        below: &[&gtk4::Label],
        chosen: impl Fn(usize) + 'static,
    ) -> Self {
        let place = gtk4::Box::builder().halign(gtk4::Align::Start).build();
        Self {
            root: row(label, &place, below),
            place,
            layer: layer.clone(),
            name: label.to_owned(),
            labels: RefCell::default(),
            button: RefCell::default(),
            chosen: Rc::new(chosen),
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, labels: Vec<String>, selected: Option<usize>) {
        if self.button.borrow().is_none() || *self.labels.borrow() != labels {
            self.rebuild(labels);
        }
        if let Some(button) = &*self.button.borrow() {
            button.set_selected(selected);
        }
    }

    fn rebuild(&self, labels: Vec<String>) {
        while let Some(child) = self.place.first_child() {
            self.place.remove(&child);
        }
        let button = ChoiceButton::new(&self.layer, labels.clone());
        button.widget().set_width_request(CHOICE_WIDTH_PX);
        button
            .widget()
            .update_property(&[gtk4::accessible::Property::Label(&self.name)]);
        let chosen = Rc::clone(&self.chosen);
        button.connect_chosen(move |position| chosen(position));
        self.place.append(button.widget());
        self.labels.replace(labels);
        self.button.replace(Some(button));
    }
}

/// A button that does `label`, styled for what it means by `class`.
pub(super) fn action_button(label: &str, class: &str) -> gtk4::Button {
    gtk4::Button::builder()
        .label(label)
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::Start)
        .css_classes(["catalog-button", class])
        .build()
}
