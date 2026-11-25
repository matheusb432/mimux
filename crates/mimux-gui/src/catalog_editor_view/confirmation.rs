//! What the card asks before it deletes, discards, or leaves something behind: a panel over the
//! whole card, whose content the keyboard and pointer then pass by.

use std::{cell::RefCell, rc::Rc};

use gtk4::{pango, prelude::*};
use mimux_gui::window_shell::catalog_editor::{CatalogEditorCommand, CatalogEditorConfirmation};

use super::{CatalogEditorHandler, fields};
use crate::{motion::Motion, widget_parts::set_class};

const PANEL_WIDTH_PX: i32 = 420;

pub(super) struct ConfirmationPanel {
    root: gtk4::Box,
    title: gtk4::Label,
    messages: gtk4::Label,
    cancel: gtk4::Button,
    confirm: gtk4::Button,
    motion: Motion,
    shown: RefCell<Option<CatalogEditorConfirmation>>,
}

impl ConfirmationPanel {
    pub(super) fn new(handler: &CatalogEditorHandler) -> Self {
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["catalog-confirmation-title"])
            .build();
        let messages = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["catalog-confirmation-message"])
            .build();
        let cancel = fields::action_button("Cancel", "quiet");
        let confirm = fields::action_button("", "primary");
        for (button, command) in [
            (&cancel, CatalogEditorCommand::CancelConfirmation),
            (&confirm, CatalogEditorCommand::Confirm),
        ] {
            let handler = Rc::clone(handler);
            button.connect_clicked(move |_| handler(command.clone()));
        }
        let buttons = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .halign(gtk4::Align::End)
            .build();
        buttons.append(&cancel);
        buttons.append(&confirm);
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .build();
        text.append(&title);
        text.append(&messages);
        // A card shortened by its window scrolls the text and keeps the buttons.
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .can_focus(false)
            .child(&text)
            .build();
        let panel = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(16)
            .css_classes(["catalog-confirmation"])
            .build();
        panel.append(&scroller);
        panel.append(&buttons);
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(PANEL_WIDTH_PX)
            .tightening_threshold(PANEL_WIDTH_PX)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .vexpand(true)
            .child(&panel)
            .build();
        let root = gtk4::Box::builder()
            .accessible_role(gtk4::AccessibleRole::AlertDialog)
            .css_classes(["catalog-confirmation-scrim"])
            .build();
        root.append(&clamp);
        let motion = Motion::rising(&root);
        Self {
            root,
            title,
            messages,
            cancel,
            confirm,
            motion,
            shown: RefCell::default(),
        }
    }

    pub(super) fn widget(&self) -> &impl IsA<gtk4::Widget> {
        self.motion.widget()
    }

    /// What holds the keyboard while the panel shows.
    pub(super) const fn scope(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) fn is_open(&self) -> bool {
        self.shown.borrow().is_some()
    }

    /// Focuses the button that loses nothing.
    pub(super) fn focus(&self) {
        let safe = self
            .shown
            .borrow()
            .as_ref()
            .is_none_or(|confirmation| confirmation.destructive);
        if safe {
            self.cancel.grab_focus();
        } else {
            self.confirm.grab_focus();
        }
    }

    /// Shows `confirmation`, or fades out for none; returns whether it opened or closed.
    pub(super) fn show(&self, confirmation: Option<&CatalogEditorConfirmation>) -> bool {
        let previous = self.shown.replace(confirmation.cloned());
        match confirmation {
            Some(confirmation) => {
                self.title.set_label(&confirmation.title);
                self.messages.set_label(&confirmation.messages.join("\n\n"));
                self.confirm.set_label(&confirmation.verb);
                set_class(&self.confirm, "destructive", confirmation.destructive);
                set_class(&self.confirm, "primary", !confirmation.destructive);
                self.motion.open();
            }
            None => self.motion.close(),
        }
        previous.is_some() != confirmation.is_some()
    }
}
