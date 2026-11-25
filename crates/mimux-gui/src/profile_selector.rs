//! The header's profile selector, after the MUX-0303 detailed list pick, on the window's overlay
//! layer: each profile with its icon, its projects' colors and its project and open tab counts, a
//! check and In use on the profile in use, Use profile with Enter on the keyboard's row, Edit
//! projects…, and the keys it takes.
//!
//! The rows are the panel's items, so Up and Down move the keyboard's row, which starts on the
//! profile in use, Enter or a click runs it, and Esc closes the selector.

use std::{cell::RefCell, rc::Rc};

use gtk4::prelude::*;
use mimux_gui::window_shell::profile_selector::ProfileSelectorRow;
use mimux_models::rgb_color::RgbColor;

use crate::{
    appearance_icon::profile_icon,
    overlay_layer::{OverlayLayer, OverlayPanel, PanelAnchor, PanelSide},
    tab_actions::TabAction,
    widget_parts::{color_dot, keycap},
};

const CARD_WIDTH: i32 = 420;
const ICON_PX: i32 = 16;
const PROFILE_ICON_PX: i32 = 20;
const FOOTER_KEYS: [(&str, &str); 3] = [
    ("↑ ↓", "choose"),
    ("Enter", "use profile"),
    ("Esc", "close"),
];

pub(crate) struct ProfileSelector {
    panel: OverlayPanel,
    rows_box: gtk4::Box,
    /// The detailed name of the stateful action that selects a profile by id.
    select_profile: String,
    rows: RefCell<Vec<ProfileSelectorRow>>,
    /// A button per profile, then Edit projects….
    buttons: RefCell<Vec<gtk4::Button>>,
    opened: Box<dyn Fn()>,
}

impl ProfileSelector {
    /// A closed selector on `layer`. `opened` runs as it opens; `closed` once it closed, after the
    /// keyboard returned to where it was.
    pub(crate) fn new(
        layer: &OverlayLayer,
        select_profile: String,
        opened: impl Fn() + 'static,
        closed: impl Fn() + 'static,
    ) -> Rc<Self> {
        let panel = OverlayPanel::new(layer, &["profile-selector"]);
        panel.widget().set_width_request(CARD_WIDTH);
        panel.append_header(
            &gtk4::Label::builder()
                .label("Profiles")
                .xalign(0.0)
                .css_classes(["profile-selector-group"])
                .build(),
        );
        let rows_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["profile-selector-rows"])
            .build();
        panel.append(&rows_box);
        let footer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(18)
            .css_classes(["profile-selector-footer"])
            .build();
        for (keys, label) in FOOTER_KEYS {
            let hint = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .build();
            hint.append(&keycap(keys));
            hint.append(&gtk4::Label::new(Some(label)));
            footer.append(&hint);
        }
        panel.append_footer(&footer);
        panel.connect_closed(closed);
        Rc::new(Self {
            panel,
            rows_box,
            select_profile,
            rows: RefCell::default(),
            buttons: RefCell::default(),
            opened: Box::new(opened),
        })
    }

    /// Opens the selector below `button`, which toggles it, on the profile in use.
    pub(crate) fn open_below(&self, button: &impl IsA<gtk4::Widget>) {
        if let Some(in_use) = self.in_use_button() {
            self.panel.focus_item(&in_use);
        }
        self.panel
            .open(PanelAnchor::beside(button, PanelSide::Below).toggled_by(button));
        (self.opened)();
    }

    /// Shows `rows`, keeping the keyboard's row when only their contents changed.
    pub(crate) fn show(self: &Rc<Self>, rows: &[ProfileSelectorRow]) {
        if *self.rows.borrow() == rows {
            return;
        }
        let refill = self.rows.borrow().len() == rows.len();
        self.rows.replace(rows.to_vec());
        if refill {
            self.refill(rows);
        } else {
            self.rebuild(rows);
        }
    }

    fn rebuild(self: &Rc<Self>, rows: &[ProfileSelectorRow]) {
        while let Some(child) = self.rows_box.first_child() {
            self.rows_box.remove(&child);
        }
        self.panel.clear_items();
        let mut buttons = Vec::with_capacity(rows.len() + 1);
        for (index, row) in rows.iter().enumerate() {
            let button = self.row_button(&profile_row(row), Some(index));
            self.rows_box.append(&button);
            buttons.push(button);
        }
        self.rows_box.append(&separator());
        let edit = self.row_button(&edit_row(), None);
        self.rows_box.append(&edit);
        buttons.push(edit);
        for button in &buttons {
            self.panel.add_item(button);
        }
        self.buttons.replace(buttons);
        if self.panel.is_open()
            && let Some(in_use) = self.in_use_button()
        {
            self.panel.focus_item(&in_use);
        }
    }

    /// Replaces each row's contents in place, so the keyboard's row stays.
    fn refill(&self, rows: &[ProfileSelectorRow]) {
        for (row, button) in rows.iter().zip(self.buttons.borrow().iter()) {
            button.set_child(Some(&profile_row(row)));
        }
    }

    fn row_button(self: &Rc<Self>, content: &gtk4::Box, profile: Option<usize>) -> gtk4::Button {
        let button = gtk4::Button::builder()
            .child(content)
            .css_classes(["flat", "profile-selector-row"])
            .build();
        if profile.is_none() {
            button.add_css_class("edit");
        }
        let selector = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(selector) = selector.upgrade() {
                selector.activate(profile);
            }
        });
        button
    }

    fn in_use_button(&self) -> Option<gtk4::Button> {
        let in_use = self.rows.borrow().iter().position(|row| row.in_use);
        let buttons = self.buttons.borrow();
        in_use
            .and_then(|index| buttons.get(index))
            .or_else(|| buttons.first())
            .cloned()
    }

    /// Closes the selector, then runs the row: the profile at `profile`, or Edit projects….
    fn activate(&self, profile: Option<usize>) {
        let profile = profile.and_then(|index| self.rows.borrow().get(index).cloned());
        self.panel.close();
        let widget = self.panel.widget();
        match profile {
            Some(profile) if profile.in_use => {}
            Some(profile) => {
                let target = profile.profile_id.to_string().to_variant();
                if let Err(error) = widget.activate_action(&self.select_profile, Some(&target)) {
                    eprintln!("selecting the profile {}: {error}", profile.name);
                }
            }
            None => {
                if let Err(error) = widget.activate_action(TabAction::EditProjects.detailed(), None)
                {
                    eprintln!("opening the project editor: {error}");
                }
            }
        }
    }
}

fn separator() -> gtk4::Separator {
    gtk4::Separator::builder()
        .css_classes(["profile-selector-separator"])
        .build()
}

fn profile_row(row: &ProfileSelectorRow) -> gtk4::Box {
    let widget = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["profile-selector-profile"])
        .build();
    let check = gtk4::Image::builder()
        .pixel_size(ICON_PX)
        .css_classes(["profile-selector-check"])
        .build();
    if row.in_use {
        check.set_icon_name(Some("object-select-symbolic"));
    }
    widget.append(&check);
    widget.append(&profile_icon(row.appearance, PROFILE_ICON_PX));
    let name = gtk4::Label::builder()
        .label(&row.name)
        .xalign(0.0)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .css_classes(["profile-selector-name"])
        .build();
    let first = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .build();
    first.append(&name);
    if !row.project_colors.is_empty() {
        let dots = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .css_classes(["profile-selector-colors"])
            .build();
        for color in &row.project_colors {
            dots.append(&color_dot(RgbColor::from(*color)));
        }
        first.append(&dots);
    }
    let text = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .valign(gtk4::Align::Center)
        .build();
    text.append(&first);
    text.append(
        &gtk4::Label::builder()
            .label(&row.detail)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["profile-selector-detail"])
            .build(),
    );
    widget.append(&text);
    let verb = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .halign(gtk4::Align::End)
        .css_classes(["profile-selector-verb"])
        .build();
    verb.append(&gtk4::Label::new(Some(if row.in_use {
        "In use"
    } else {
        "Use profile"
    })));
    let enter = keycap("Enter");
    enter.add_css_class("profile-selector-enter");
    verb.append(&enter);
    widget.append(&verb);
    widget
}

fn edit_row() -> gtk4::Box {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["profile-selector-edit"])
        .build();
    // Its icon stands below the profiles' icons, after their checks' column.
    content.append(&gtk4::Image::builder().pixel_size(ICON_PX).build());
    content.append(
        &gtk4::Image::builder()
            .icon_name("document-edit-symbolic")
            .pixel_size(ICON_PX)
            .width_request(PROFILE_ICON_PX)
            .css_classes(["profile-selector-edit-icon"])
            .build(),
    );
    content.append(
        &gtk4::Label::builder()
            .label("Edit projects…")
            .xalign(0.0)
            .build(),
    );
    content
}
