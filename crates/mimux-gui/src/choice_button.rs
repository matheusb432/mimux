//! A button that opens its choices as a list on the window's overlay layer, in place of GTK's
//! dropdown, whose list is a popup surface of its own. The button names the chosen choice beside
//! a down arrow; the list opens below it, marks the chosen choice and starts the keyboard there,
//! and closes once a choice is made, telling the owner, or on Esc or a press outside it, as every
//! panel does.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::prelude::*;

use crate::{
    context_menu::{ContextMenu, menu_item},
    overlay_layer::{OverlayLayer, PanelAnchor, PanelSide},
    widget_parts::set_class,
};

/// Hears the position of each choice the user makes.
type ChoiceHandler = Box<dyn Fn(usize)>;

/// What the button names while none of its choices is chosen.
const UNCHOSEN_LABEL: &str = "—";

pub(crate) struct ChoiceButton {
    button: gtk4::Button,
    label: gtk4::Label,
    menu: ContextMenu,
    labels: Vec<String>,
    selected: Cell<Option<usize>>,
    chosen: RefCell<Option<ChoiceHandler>>,
}

impl ChoiceButton {
    /// A button offering `labels` in order, whose list opens on `layer`, with none chosen.
    pub(crate) fn new(layer: &OverlayLayer, labels: Vec<String>) -> Rc<Self> {
        let label = gtk4::Label::builder()
            .label(UNCHOSEN_LABEL)
            .xalign(0.0)
            .hexpand(true)
            .build();
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        content.append(&label);
        content.append(&gtk4::Image::from_icon_name("pan-down-symbolic"));
        let button = gtk4::Button::builder()
            .child(&content)
            .css_classes(["choice-button"])
            .build();
        let choices = Rc::new(Self {
            button,
            label,
            menu: ContextMenu::new(layer, &["choice-list"]),
            labels,
            selected: Cell::new(None),
            chosen: RefCell::default(),
        });
        let opener = Rc::downgrade(&choices);
        choices.button.connect_clicked(move |_| {
            if let Some(choices) = opener.upgrade() {
                choices.open();
            }
        });
        choices
    }

    pub(crate) const fn widget(&self) -> &gtk4::Button {
        &self.button
    }

    /// Runs `chosen` with the position of each choice the user makes.
    pub(crate) fn connect_chosen(&self, chosen: impl Fn(usize) + 'static) {
        self.chosen.replace(Some(Box::new(chosen)));
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.selected.get()
    }

    /// Shows the choice at `position` as chosen, or none, without telling the owner.
    pub(crate) fn set_selected(&self, position: Option<usize>) {
        let position = position.filter(|position| *position < self.labels.len());
        self.selected.set(position);
        self.label.set_label(
            position
                .and_then(|position| self.labels.get(position))
                .map_or(UNCHOSEN_LABEL, String::as_str),
        );
    }

    /// Opens the list below the button, the keyboard on the chosen choice.
    fn open(self: &Rc<Self>) {
        self.menu.clear();
        for (position, label) in self.labels.iter().enumerate() {
            let item = self.item(position, label);
            self.menu.append_item(&item);
            if self.selected.get() == Some(position) {
                self.menu.panel().focus_item(&item);
            }
        }
        self.menu.open(
            PanelAnchor::beside(&self.button, PanelSide::Below)
                .starting_at(0.0)
                .toggled_by(&self.button),
        );
    }

    /// The list's item for the choice `label` at `position`.
    fn item(self: &Rc<Self>, position: usize, label: &str) -> gtk4::Button {
        let item = menu_item("object-select-symbolic", label, None);
        item.add_css_class("choice-item");
        set_class(&item, "chosen", self.selected.get() == Some(position));
        let choices = Rc::downgrade(self);
        item.connect_clicked(move |_| {
            if let Some(choices) = choices.upgrade() {
                choices.choose(position);
            }
        });
        item
    }

    fn choose(&self, position: usize) {
        self.menu.close();
        self.set_selected(Some(position));
        if let Some(chosen) = self.chosen.borrow().as_ref() {
            chosen(position);
        }
    }
}
