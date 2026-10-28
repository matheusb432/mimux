//! The quake window's session list, over the bottom right corner of the terminal, just above the
//! tab row's new-tab button that opens it.
//!
//! The widget draws a [`QuakeListView`] and forwards the pointer and keys as
//! [`QuakeListCommand`]s; the quake list model owns every decision. Outside the list, the pointer
//! reaches the terminal.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::{
    quake::list::{Machine, QuakeListCommand, QuakeListView, QuakeRow, QuakeRowIcon, QuakeSection},
    window_shell::host_monogram::HostMonograms,
};

use crate::{
    motion::Motion,
    project_icon::project_icon,
    quake_keys,
    widget_parts::{HostMarker, MarkedMachine, keycap, set_class},
};

/// Receives what the user does in the list.
pub(crate) type QuakeHandler = Rc<dyn Fn(QuakeListCommand)>;

const CORNER_MARGIN_PX: i32 = 10;
const LIST_WIDTH_PX: i32 = 400;
const ROWS_HEIGHT_MAX: i32 = 520;
const ICON_PX: i32 = 14;

pub(crate) struct QuakeOverlay {
    card: gtk4::Box,
    motion: Motion,
    notice: gtk4::Label,
    viewport: gtk4::Viewport,
    rows: gtk4::Box,
    footer: gtk4::Box,
    handler: QuakeHandler,
    local_host: String,
    shown: RefCell<Option<QuakeListView>>,
    /// The monograms the shown host markers draw.
    monograms: RefCell<HostMonograms>,
    row_widgets: RefCell<Vec<gtk4::Box>>,
}

impl QuakeOverlay {
    pub(crate) fn new(handler: QuakeHandler) -> Rc<Self> {
        let notice = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["quake-notice"])
            .visible(false)
            .build();
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["quake-rows"])
            .build();
        let viewport = gtk4::Viewport::builder().child(&rows).build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(ROWS_HEIGHT_MAX)
            .child(&viewport)
            .build();
        let footer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(14)
            .css_classes(["quake-footer"])
            .build();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(LIST_WIDTH_PX)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::End)
            .margin_bottom(CORNER_MARGIN_PX)
            .margin_end(CORNER_MARGIN_PX)
            .focusable(true)
            .css_classes(["quake-list"])
            .build();
        card.append(&notice);
        card.append(&scroller);
        card.append(&footer);
        let motion = Motion::rising(&card);
        let overlay = Rc::new(Self {
            card,
            motion,
            notice,
            viewport,
            rows,
            footer,
            handler,
            local_host: glib::host_name().to_string(),
            shown: RefCell::new(None),
            monograms: RefCell::default(),
            row_widgets: RefCell::new(Vec::new()),
        });
        overlay.connect();
        overlay
    }

    /// The list's card, for an overlay above the terminal.
    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.card
    }

    /// Whether the list shows, which then holds the keyboard.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.motion.is_open()
    }

    /// Shows `list`, or nothing while it is closed or `visible` is false, such as under the
    /// session picker. Returns whether the list just stopped taking the keyboard, so the caller
    /// can give it back to the terminal.
    pub(crate) fn show(
        self: &Rc<Self>,
        list: Option<&QuakeListView>,
        visible: bool,
        monograms: &HostMonograms,
    ) -> bool {
        let shown_before = self.shown.borrow().is_some();
        if *self.monograms.borrow() != *monograms {
            self.monograms.replace(monograms.clone());
            // The rows rebuild once nothing they show counts as shown.
            self.shown.replace(None);
        }
        match list {
            Some(list) if self.shown.borrow().as_ref() != Some(list) => {
                self.show_list(list);
                self.shown.replace(Some(list.clone()));
            }
            Some(_) => {}
            None => {
                self.shown.replace(None);
            }
        }
        let keyboard = visible && list.is_some();
        if keyboard {
            self.motion.open();
            if !self.card.has_focus() {
                self.card.grab_focus();
            }
        } else {
            self.motion.close();
        }
        shown_before && !keyboard
    }

    fn connect(self: &Rc<Self>) {
        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = overlay)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| match quake_keys::list_command(key, modifiers) {
                Some(command) => {
                    overlay.send_later(command);
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        ));
        self.card.add_controller(keys);
    }

    /// Runs `command` once the current signal returns, since it may rebuild the widget that
    /// emitted it.
    fn send_later(self: &Rc<Self>, command: QuakeListCommand) {
        let overlay = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(overlay) = overlay.upgrade() {
                (overlay.handler)(command);
            }
        });
    }

    fn show_list(self: &Rc<Self>, list: &QuakeListView) {
        let rebuild = self
            .shown
            .borrow()
            .as_ref()
            .is_none_or(|shown| shown.rows != list.rows);
        if rebuild {
            self.rebuild_rows(list);
        }
        let widgets = self.row_widgets.borrow();
        for (index, widget) in widgets.iter().enumerate() {
            set_class(widget, "selected", Some(index) == list.selected);
        }
        if let Some(widget) = list.selected.and_then(|index| widgets.get(index)) {
            self.viewport.scroll_to(widget, None);
        }
        self.notice
            .set_label(list.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(list.notice.is_some());
        while let Some(child) = self.footer.first_child() {
            self.footer.remove(&child);
        }
        for hint in &list.footer {
            let item = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(5)
                .build();
            item.append(&keycap(hint.keys));
            item.append(&gtk4::Label::new(Some(&hint.label)));
            self.footer.append(&item);
        }
    }

    fn rebuild_rows(self: &Rc<Self>, list: &QuakeListView) {
        while let Some(child) = self.rows.first_child() {
            self.rows.remove(&child);
        }
        let mut widgets = Vec::with_capacity(list.rows.len());
        let mut section: Option<&QuakeSection> = None;
        for (index, row) in list.rows.iter().enumerate() {
            if section != Some(&row.section) {
                section = Some(&row.section);
                self.rows.append(
                    &gtk4::Label::builder()
                        .label(self.section_title(&row.section))
                        .xalign(0.0)
                        .css_classes(["quake-group"])
                        .build(),
                );
            }
            let widget = self.row(index, row);
            self.rows.append(&widget);
            widgets.push(widget);
        }
        self.row_widgets.replace(widgets);
    }

    fn section_title(&self, section: &QuakeSection) -> String {
        match section {
            QuakeSection::Sessions(Machine::Local) => self.local_host.clone(),
            QuakeSection::Sessions(Machine::Remote { host, offline }) => {
                if *offline {
                    format!("{host}, offline")
                } else {
                    host.to_string()
                }
            }
            QuakeSection::Running => "Not in the quake".to_owned(),
            QuakeSection::New => "New".to_owned(),
        }
    }

    fn row(self: &Rc<Self>, index: usize, row: &QuakeRow) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["quake-row"])
            .build();
        set_class(&widget, "current", row.current);
        set_class(&widget, "dimmed", row.dimmed);
        // Every row's icon fills one column, so every row's text starts at the same place.
        let marker = row_marker(row);
        marker.set_hexpand(true);
        marker.set_halign(gtk4::Align::Center);
        let marker_column = gtk4::Box::builder()
            .width_request(ICON_PX)
            .hexpand(false)
            .build();
        marker_column.append(&marker);
        widget.append(&marker_column);
        let title = gtk4::Label::builder()
            .label(&row.title)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["quake-row-title"])
            .build();
        let detail = gtk4::Label::builder()
            .label(&row.detail)
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["quake-row-detail"])
            .build();
        let title_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        if row.attention {
            title_line.append(
                &gtk4::Box::builder()
                    .valign(gtk4::Align::Center)
                    .css_classes(["attention-dot"])
                    .build(),
            );
        }
        title_line.append(&title);
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        text.append(&title_line);
        text.append(&detail);
        widget.append(&text);
        if let Some(machine) = &row.machine {
            let marker = HostMarker::named();
            marker.show(
                marked_machine(machine, &self.local_host),
                &self.monograms.borrow(),
            );
            widget.append(marker.widget());
        }
        let verb = gtk4::Label::builder()
            .label(row.verb)
            .css_classes(["quake-row-verb"])
            .build();
        widget.append(&verb);
        if let Some(shortcut) = row.shortcut {
            widget.append(&keycap(&shortcut.to_string()));
        }
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(
            #[weak(rename_to = overlay)]
            self,
            move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                overlay.send_later(QuakeListCommand::Select(index));
                overlay.send_later(QuakeListCommand::Activate);
            }
        ));
        widget.add_controller(click);
        widget
    }
}

fn marked_machine<'a>(machine: &'a Machine, local_host: &'a str) -> MarkedMachine<'a> {
    match machine {
        Machine::Local => MarkedMachine::Local(local_host),
        Machine::Remote { host, offline } => MarkedMachine::Remote {
            host: host.as_ref(),
            offline: *offline,
        },
    }
}

/// A session's project icon, or the row's kind.
fn row_marker(row: &QuakeRow) -> gtk4::Widget {
    let name = match &row.icon {
        QuakeRowIcon::Project { icon, color } => {
            return project_icon(icon, *color, ICON_PX).upcast();
        }
        QuakeRowIcon::Session => "utilities-terminal-symbolic",
        QuakeRowIcon::Running => "insert-link-symbolic",
        QuakeRowIcon::New => "list-add-symbolic",
        QuakeRowIcon::Picker => "system-search-symbolic",
    };
    gtk4::Image::builder()
        .icon_name(name)
        .pixel_size(ICON_PX)
        .valign(gtk4::Align::Center)
        .css_classes(["quake-row-icon"])
        .build()
        .upcast()
}
