//! The extensions quick read includes or leaves out: one chip each, which removes it, and a field
//! that adds more.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::catalog_editor::{CatalogEditorCommand, ExtensionsView, ProjectEdit};

use super::{CatalogEditorHandler, fields};
use crate::stage_card::{GuardedText, hint_wrap::HintWrap};

const CHIP_SPACING_PX: i32 = 6;
const EXTENSION_CHARS_MAX: i32 = 32;

pub(super) struct ExtensionsRow {
    root: gtk4::Box,
    chips: HintWrap,
    entry: GuardedText,
    clear: gtk4::Button,
    shown: RefCell<Vec<String>>,
    handler: CatalogEditorHandler,
}

impl ExtensionsRow {
    pub(super) fn new(handler: &CatalogEditorHandler) -> Self {
        let chips = HintWrap::new(CHIP_SPACING_PX, CHIP_SPACING_PX);
        chips.set_visible(false);
        let entry = gtk4::Text::builder()
            .placeholder_text("md, then Enter")
            .max_length(EXTENSION_CHARS_MAX)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .build();
        entry.update_property(&[gtk4::accessible::Property::Label("Add an extension")]);
        let frame = gtk4::Box::builder()
            .hexpand(true)
            .css_classes(["catalog-field"])
            .build();
        frame.append(&entry);
        let clear = fields::action_button("Clear", "quiet");
        let line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        line.append(&frame);
        line.append(&clear);
        let control = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(CHIP_SPACING_PX)
            .build();
        control.append(&chips);
        control.append(&line);
        let row = Self {
            root: fields::row("Extensions", &control, &[]),
            chips,
            entry: GuardedText::new(entry, {
                let handler = Rc::clone(handler);
                move |text| {
                    handler(CatalogEditorCommand::EditProject(
                        ProjectEdit::ExtensionText(text),
                    ));
                }
            }),
            clear,
            shown: RefCell::default(),
            handler: Rc::clone(handler),
        };
        row.connect();
        row
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn show(&self, ExtensionsView { names, text }: &ExtensionsView) {
        self.entry.write(text);
        if *self.shown.borrow() == *names {
            return;
        }
        self.shown.replace(names.clone());
        self.chips.remove_all();
        for name in names {
            self.chips.append(&self.chip(name));
        }
        self.chips.set_visible(!names.is_empty());
        if names.is_empty() && self.clear.has_focus() {
            self.entry.widget().grab_focus();
        }
        self.clear.set_sensitive(!names.is_empty());
    }

    fn connect(&self) {
        self.clear.set_sensitive(false);
        let handler = Rc::clone(&self.handler);
        self.entry.widget().connect_activate(move |_| {
            handler(CatalogEditorCommand::EditProject(ProjectEdit::AddExtension));
        });
        let handler = Rc::clone(&self.handler);
        self.clear.connect_clicked(move |_| {
            handler(CatalogEditorCommand::EditProject(
                ProjectEdit::ClearExtensions,
            ));
        });
    }

    fn chip(&self, extension: &str) -> gtk4::Button {
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .build();
        content.append(&gtk4::Label::new(Some(&format!(".{extension}"))));
        content.append(&gtk4::Image::from_icon_name("window-close-symbolic"));
        let name = format!("Remove .{extension}");
        let chip = gtk4::Button::builder()
            .child(&content)
            .tooltip_text(&name)
            .css_classes(["look-chip", "catalog-chip"])
            .build();
        chip.update_property(&[gtk4::accessible::Property::Label(&name)]);
        let handler = Rc::clone(&self.handler);
        let entry = self.entry.widget().clone();
        let extension = extension.to_owned();
        chip.connect_clicked(move |_| {
            entry.grab_focus();
            let handler = Rc::clone(&handler);
            let removed = extension.clone();
            // Removing the extension drops the chip, which is still telling of its click.
            glib::idle_add_local_once(move || {
                handler(CatalogEditorCommand::EditProject(
                    ProjectEdit::RemoveExtension(removed),
                ));
            });
        });
        chip
    }
}
