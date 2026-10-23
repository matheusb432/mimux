//! The quake window's only chrome, after the MUX-0269 floating chip pick: a chip in the top
//! right corner of the terminal with the shown session's breadcrumb and position, and the session
//! list it opens into in the same corner.
//!
//! The widget draws a [`QuakeView`] and forwards the pointer and keys as [`QuakeListCommand`]s;
//! the quake list model owns every decision. Outside the chip and the list, the pointer reaches
//! the terminal.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::quake::list::{
    ListOpening, Machine, QuakeChip, QuakeListCommand, QuakeListView, QuakeRow, QuakeRowIcon,
    QuakeSection, QuakeView,
};
use mimux_models::rgb_color::RgbColor;

use crate::{
    quake_keys,
    widget_parts::{BadgeMachine, MachineBadge, color_dot, keycap, set_class},
};

/// Receives what the user does in the chip and the list.
pub(crate) type QuakeHandler = Rc<dyn Fn(QuakeListCommand)>;

const CORNER_MARGIN_PX: i32 = 10;
const LIST_WIDTH_PX: i32 = 400;
const ROWS_HEIGHT_MAX: i32 = 520;
const ICON_PX: i32 = 14;

pub(crate) struct QuakeOverlay {
    corner: gtk4::Box,
    chip: Chip,
    card: gtk4::Box,
    notice: gtk4::Label,
    viewport: gtk4::Viewport,
    rows: gtk4::Box,
    footer: gtk4::Box,
    handler: QuakeHandler,
    local_host: String,
    shown: RefCell<Option<QuakeView>>,
    row_widgets: RefCell<Vec<gtk4::Box>>,
}

impl QuakeOverlay {
    pub(crate) fn new(handler: QuakeHandler) -> Rc<Self> {
        let chip = Chip::new();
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
            .focusable(true)
            .css_classes(["quake-list"])
            .visible(false)
            .build();
        card.append(&notice);
        card.append(&scroller);
        card.append(&footer);
        let corner = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Start)
            .margin_top(CORNER_MARGIN_PX)
            .margin_end(CORNER_MARGIN_PX)
            .build();
        corner.append(&chip.widget);
        corner.append(&card);
        let overlay = Rc::new(Self {
            corner,
            chip,
            card,
            notice,
            viewport,
            rows,
            footer,
            handler,
            local_host: glib::host_name().to_string(),
            shown: RefCell::new(None),
            row_widgets: RefCell::new(Vec::new()),
        });
        overlay.connect();
        overlay
    }

    /// The corner widget, for an overlay above the terminal.
    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.corner
    }

    /// Shows `view`, hiding everything while `visible` is false, such as under the session
    /// picker. Returns whether the list just stopped taking the keyboard, so the caller can give
    /// it back to the terminal.
    pub(crate) fn show(self: &Rc<Self>, view: &QuakeView, visible: bool) -> bool {
        let keyboard_before = self
            .shown
            .borrow()
            .as_ref()
            .and_then(|view| view.list.as_ref())
            .is_some_and(|list| list.keyboard);
        self.corner.set_visible(visible);
        if self.shown.borrow().as_ref() != Some(view) {
            if let Some(list) = &view.list {
                self.chip.widget.set_visible(false);
                self.show_list(list);
            } else {
                self.card.set_visible(false);
                self.chip.show(view.chip.as_ref(), &self.local_host);
            }
            self.shown.replace(Some(view.clone()));
        }
        let keyboard = visible && view.list.as_ref().is_some_and(|list| list.keyboard);
        if keyboard && !self.card.has_focus() {
            self.card.grab_focus();
        }
        keyboard_before && !keyboard
    }

    fn connect(self: &Rc<Self>) {
        let hover = gtk4::EventControllerMotion::new();
        hover.connect_enter(glib::clone!(
            #[weak(rename_to = overlay)]
            self,
            move |_, _, _| overlay.send_later(QuakeListCommand::Open(ListOpening::Hover))
        ));
        self.chip.widget.add_controller(hover);
        // The corner holds the chip and then the list in its place, so the pointer leaves it once
        // it leaves the list, even when it never moved over the list after the chip opened it.
        let leave = gtk4::EventControllerMotion::new();
        leave.connect_leave(glib::clone!(
            #[weak(rename_to = overlay)]
            self,
            move |_| overlay.send_later(QuakeListCommand::PointerLeft)
        ));
        self.corner.add_controller(leave);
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
            .and_then(|view| view.list.as_ref())
            .is_none_or(|shown| shown.rows != list.rows);
        if rebuild {
            self.rebuild_rows(list);
        }
        let widgets = self.row_widgets.borrow();
        for (index, widget) in widgets.iter().enumerate() {
            set_class(
                widget,
                "selected",
                list.keyboard && Some(index) == list.selected,
            );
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
        self.card.set_visible(true);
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
        widget.append(&row_marker(row));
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
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        text.append(&title);
        text.append(&detail);
        widget.append(&text);
        if let Some(machine) = &row.machine {
            let badge = MachineBadge::new();
            badge.show(badge_machine(machine, &self.local_host));
            widget.append(badge.widget());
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

/// The corner chip: the shown session's project, session, and machine as a breadcrumb, its
/// position, and whether another session asks for attention.
struct Chip {
    widget: gtk4::Box,
    project: gtk4::Box,
    project_dot: gtk4::Box,
    project_name: gtk4::Label,
    session: gtk4::Label,
    machine: MachineBadge,
    position: gtk4::Label,
    attention: gtk4::Box,
    problem: gtk4::Label,
}

impl Chip {
    fn new() -> Self {
        let project_dot = gtk4::Box::builder().valign(gtk4::Align::Center).build();
        let project_name = gtk4::Label::builder()
            .css_classes(["quake-crumb-project"])
            .build();
        let project = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        project.append(&project_dot);
        project.append(&project_name);
        project.append(&separator());
        let session = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["quake-crumb-session"])
            .build();
        let machine = MachineBadge::new();
        let position = gtk4::Label::builder()
            .css_classes(["quake-position"])
            .build();
        let attention = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["attention-dot"])
            .tooltip_text("Another session asks for attention")
            .visible(false)
            .build();
        let problem = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .max_width_chars(28)
            .css_classes(["quake-problem"])
            .visible(false)
            .build();
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["quake-chip"])
            .build();
        for child in [
            project.upcast_ref::<gtk4::Widget>(),
            session.upcast_ref(),
            separator().upcast_ref(),
            machine.widget().upcast_ref(),
            position.upcast_ref(),
            attention.upcast_ref(),
            problem.upcast_ref(),
        ] {
            widget.append(child);
        }
        Self {
            widget,
            project,
            project_dot,
            project_name,
            session,
            machine,
            position,
            attention,
            problem,
        }
    }

    /// Shows `chip`, or hides the chip while the quake holds no session.
    fn show(&self, chip: Option<&QuakeChip>, local_host: &str) {
        let Some(chip) = chip else {
            self.widget.set_visible(false);
            return;
        };
        if let Some(project) = &chip.project {
            replace_children(&self.project_dot, &color_dot(RgbColor::from(project.color)));
            self.project_name.set_label(&project.name);
            self.project.set_visible(true);
        } else {
            self.project.set_visible(false);
        }
        self.session.set_label(&chip.session);
        self.machine.show(badge_machine(&chip.machine, local_host));
        self.position
            .set_label(&format!("{} of {}", chip.position, chip.count));
        self.attention.set_visible(chip.attention_elsewhere);
        self.problem
            .set_label(chip.problem.as_deref().unwrap_or_default());
        self.problem.set_tooltip_text(chip.problem.as_deref());
        self.problem.set_visible(chip.problem.is_some());
        self.widget.set_visible(true);
    }
}

fn badge_machine<'a>(machine: &'a Machine, local_host: &'a str) -> BadgeMachine<'a> {
    match machine {
        Machine::Local => BadgeMachine::Local(local_host),
        Machine::Remote { host, offline } => BadgeMachine::Remote {
            host: host.as_ref(),
            offline: *offline,
        },
    }
}

/// A session's project color or attention, or the row's kind.
fn row_marker(row: &QuakeRow) -> gtk4::Widget {
    if row.attention {
        return gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["attention-dot"])
            .build()
            .upcast();
    }
    if let Some(color) = row.color {
        return color_dot(RgbColor::from(color)).upcast();
    }
    gtk4::Image::builder()
        .icon_name(match row.icon {
            QuakeRowIcon::Session => "utilities-terminal-symbolic",
            QuakeRowIcon::Running => "insert-link-symbolic",
            QuakeRowIcon::New => "list-add-symbolic",
            QuakeRowIcon::Picker => "system-search-symbolic",
        })
        .pixel_size(ICON_PX)
        .valign(gtk4::Align::Center)
        .css_classes(["quake-row-icon"])
        .build()
        .upcast()
}

fn separator() -> gtk4::Label {
    gtk4::Label::builder()
        .label("›")
        .css_classes(["quake-crumb-separator"])
        .build()
}

fn replace_children(parent: &gtk4::Box, child: &impl IsA<gtk4::Widget>) {
    while let Some(previous) = parent.first_child() {
        parent.remove(&previous);
    }
    parent.append(child);
}
