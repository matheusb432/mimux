//! A menu on the window's overlay layer: a panel of flat items, under an optional header, whose
//! owner fills it again each time it opens, as the Agents panel's rows and the tab row do.

use gtk4::prelude::*;

use crate::overlay_layer::{OverlayLayer, OverlayPanel, PanelAnchor};

/// Bounds an item's detail, such as why it cannot act, so the menu stays narrow.
const DETAIL_WIDTH_CHARS_MAX: i32 = 28;
const ICON_PX: i32 = 14;

pub(crate) struct ContextMenu {
    panel: OverlayPanel,
}

impl ContextMenu {
    /// A closed menu on `layer`, its panel carrying `classes` after the menu's own.
    pub(crate) fn new(layer: &OverlayLayer, classes: &[&str]) -> Self {
        let mut all = vec!["menu-panel"];
        all.extend_from_slice(classes);
        Self {
            panel: OverlayPanel::new(layer, &all),
        }
    }

    pub(crate) const fn panel(&self) -> &OverlayPanel {
        &self.panel
    }

    /// Removes every item, so the owner can fill the menu again.
    pub(crate) fn clear(&self) {
        self.panel.clear();
    }

    /// Adds `widget`, such as the title the menu is about, above the items.
    pub(crate) fn append_header(&self, widget: &impl IsA<gtk4::Widget>) {
        self.panel.append_header(widget);
    }

    /// Adds `widget`, such as a group of items or a separator, after the items so far.
    pub(crate) fn append(&self, widget: &impl IsA<gtk4::Widget>) {
        self.panel.append(widget);
    }

    /// Adds `button` after the items so far.
    pub(crate) fn append_item(&self, button: &gtk4::Button) {
        self.panel.append_item(button);
    }

    /// Lets the keyboard reach `button`, an item inside a group the menu holds.
    pub(crate) fn add_item(&self, button: &gtk4::Button) {
        self.panel.add_item(button);
    }

    pub(crate) fn open(&self, anchor: PanelAnchor) {
        self.panel.open(anchor);
    }

    pub(crate) fn close(&self) {
        self.panel.close();
    }
}

/// A flat item with `icon` before `label`, and `detail` dimmed after it.
pub(crate) fn menu_item(icon: &str, label: &str, detail: Option<&str>) -> gtk4::Button {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(9)
        .build();
    content.append(
        &gtk4::Image::builder()
            .icon_name(icon)
            .pixel_size(ICON_PX)
            .css_classes(["menu-icon"])
            .build(),
    );
    content.append(
        &gtk4::Label::builder()
            .label(label)
            .xalign(0.0)
            .hexpand(true)
            .css_classes(["menu-label"])
            .build(),
    );
    if let Some(detail) = detail {
        content.append(
            &gtk4::Label::builder()
                .label(detail)
                .xalign(1.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .max_width_chars(DETAIL_WIDTH_CHARS_MAX)
                .css_classes(["menu-detail"])
                .build(),
        );
    }
    gtk4::Button::builder()
        .child(&content)
        .css_classes(["flat", "menu-item"])
        .build()
}

/// A group of items the menu sets apart, such as one agent's, under `heading`.
pub(crate) fn menu_section(heading: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let section = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .css_classes(["menu-section"])
        .build();
    section.append(heading);
    section
}
