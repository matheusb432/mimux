//! The header's profile selector, after the MUX-0303 detailed list pick: a card in the session
//! palette's look listing each profile with its projects' colors and its project and open tab
//! counts, a check and In use on the profile in use, Use profile with Enter on the keyboard's
//! row, Edit projects…, and the keys it takes.
//!
//! The rows are a list box, so Up and Down move the keyboard's row, Enter or a click runs it, and
//! Esc closes the popover.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::profile_selector::ProfileSelectorRow;
use mimux_models::rgb_color::RgbColor;

use crate::{
    motion,
    tab_actions::TabAction,
    widget_parts::{color_dot, keycap},
};

const CARD_WIDTH: i32 = 420;
/// The mockup's gap between the profile button and the card.
const CARD_GAP_PX: i32 = 5;
const ICON_PX: i32 = 16;
const FOOTER_KEYS: [(&str, &str); 3] = [
    ("↑ ↓", "choose"),
    ("Enter", "use profile"),
    ("Esc", "close"),
];

pub(crate) struct ProfileSelector {
    popover: gtk4::Popover,
    list: gtk4::ListBox,
    /// The detailed name of the stateful action that selects a profile by id.
    select_profile: String,
    rows: RefCell<Vec<ProfileSelectorRow>>,
}

impl ProfileSelector {
    /// `opened` runs as the popover opens; `closed` once it closed, which leaves the keyboard on
    /// its button.
    pub(crate) fn new(
        select_profile: String,
        opened: impl Fn() + 'static,
        closed: impl Fn() + 'static,
    ) -> Rc<Self> {
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::Single)
            .css_classes(["profile-selector-rows"])
            .build();
        list.set_header_func(|row, _| {
            let edit = row.has_css_class("edit");
            if edit != row.header().is_some() {
                row.set_header(edit.then(separator).as_ref());
            }
        });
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
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(CARD_WIDTH)
            .build();
        card.append(
            &gtk4::Label::builder()
                .label("Profiles")
                .xalign(0.0)
                .css_classes(["profile-selector-group"])
                .build(),
        );
        card.append(&list);
        card.append(&footer);
        let popover = gtk4::Popover::builder()
            .child(&card)
            .has_arrow(false)
            .halign(gtk4::Align::Start)
            .css_classes(["profile-selector"])
            .build();
        popover.set_offset(0, CARD_GAP_PX);
        motion::animate_popover(&popover);
        let selector = Rc::new(Self {
            popover,
            list,
            select_profile,
            rows: RefCell::default(),
        });
        selector.connect(opened, closed);
        selector
    }

    pub(crate) const fn popover(&self) -> &gtk4::Popover {
        &self.popover
    }

    /// Shows `rows`, keeping the keyboard's row when only their contents changed.
    pub(crate) fn show(&self, rows: &[ProfileSelectorRow]) {
        if *self.rows.borrow() == rows {
            return;
        }
        if self.rows.borrow().len() == rows.len() {
            self.refill(rows);
        } else {
            self.rebuild(rows);
        }
        self.rows.replace(rows.to_vec());
    }

    fn rebuild(&self, rows: &[ProfileSelectorRow]) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        for row in rows {
            self.list.append(
                &gtk4::ListBoxRow::builder()
                    .child(&profile_row(row))
                    .css_classes(["profile-selector-row"])
                    .build(),
            );
        }
        self.list.append(&edit_row());
    }

    /// Replaces each row's contents in place, so the keyboard's row stays.
    fn refill(&self, rows: &[ProfileSelectorRow]) {
        for (index, row) in rows.iter().enumerate() {
            if let Some(widget) = self.row_at(index) {
                widget.set_child(Some(&profile_row(row)));
            }
        }
    }

    fn connect(self: &Rc<Self>, opened: impl Fn() + 'static, closed: impl Fn() + 'static) {
        self.list.connect_row_activated(glib::clone!(
            #[weak(rename_to = selector)]
            self,
            move |_, row| selector.activate(row.index())
        ));
        self.popover.connect_show(move |_| opened());
        // The rows map with the popover, so the keyboard reaches the profile in use once they do.
        self.popover.connect_map(glib::clone!(
            #[weak(rename_to = selector)]
            self,
            move |_| {
                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    selector,
                    move || selector.focus_in_use()
                ));
            }
        ));
        self.popover.connect_closed(move |_| closed());
    }

    fn row_at(&self, index: usize) -> Option<gtk4::ListBoxRow> {
        self.list.row_at_index(i32::try_from(index).ok()?)
    }

    fn focus_in_use(&self) {
        let in_use = self.rows.borrow().iter().position(|row| row.in_use);
        let row = in_use
            .and_then(|index| self.row_at(index))
            .or_else(|| self.row_at(0));
        if let Some(row) = row {
            self.list.select_row(Some(&row));
            row.grab_focus();
        }
    }

    /// Closes the popover, then runs the row: the profile it names, or Edit projects….
    fn activate(&self, index: i32) {
        let profile = usize::try_from(index)
            .ok()
            .and_then(|index| self.rows.borrow().get(index).cloned());
        self.popover.popdown();
        match profile {
            Some(profile) if profile.in_use => {}
            Some(profile) => {
                let target = profile.profile_id.to_string().to_variant();
                if let Err(error) = self
                    .popover
                    .activate_action(&self.select_profile, Some(&target))
                {
                    eprintln!("selecting the profile {}: {error}", profile.name);
                }
            }
            None => {
                if let Err(error) = self
                    .popover
                    .activate_action(TabAction::EditProjects.detailed(), None)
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

fn edit_row() -> gtk4::ListBoxRow {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["profile-selector-edit"])
        .build();
    content.append(
        &gtk4::Image::builder()
            .icon_name("document-edit-symbolic")
            .pixel_size(ICON_PX)
            .css_classes(["profile-selector-edit-icon"])
            .build(),
    );
    content.append(
        &gtk4::Label::builder()
            .label("Edit projects…")
            .xalign(0.0)
            .build(),
    );
    gtk4::ListBoxRow::builder()
        .child(&content)
        .css_classes(["profile-selector-row", "edit"])
        .build()
}
