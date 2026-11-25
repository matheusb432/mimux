//! The quake window's session list, over the bottom right corner of the terminal, just above the
//! tab row's new-tab button that opens it. It keeps one width whichever row is selected, and grows
//! up the terminal until a strip of the terminal is left above it, then scrolls.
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
    appearance_icon::project_icon,
    motion::Motion,
    quake_keys,
    session_mark::SessionMarkView,
    stage_card::{CardNotice, CardRows, HintFooter, OutsidePress, RowsReveal, on_press_outside},
    widget_parts::{HostMarker, MarkedMachine, keycap, set_class},
};

/// Receives what the user does in the list.
pub(crate) type QuakeHandler = Rc<dyn Fn(QuakeListCommand)>;

const CORNER_MARGIN_PX: i32 = 10;
/// Fits the widest key-hint footer, a session row's, in an 11 point interface font; a larger font
/// wraps it onto another line.
const LIST_WIDTH_PX: i32 = 540;
/// As wide as the list's padding, which is narrower than a stage card's.
const HINT_SPACING_PX: i32 = 14;
/// The terminal left showing above a list that fills the rest of the window's height.
const TERMINAL_STRIP_PX: i32 = 96;
const ICON_PX: i32 = 14;

pub(crate) struct QuakeOverlay {
    /// Holds the card at its width, at the terminal's bottom end corner.
    clamp: libadwaita::Clamp,
    card: gtk4::Box,
    motion: Motion,
    notice: CardNotice,
    rows: CardRows<gtk4::Box>,
    footer: HintFooter,
    handler: QuakeHandler,
    local_host: String,
    shown: RefCell<Option<QuakeListView>>,
    /// The monograms the shown host markers draw.
    monograms: RefCell<HostMonograms>,
}

impl QuakeOverlay {
    pub(crate) fn new(handler: QuakeHandler) -> Rc<Self> {
        let notice = CardNotice::new("quake-notice");
        let rows = CardRows::new("quake-rows", RowsReveal::AfterLayout);
        // The stage, which allocates the list no taller than itself, decides where it scrolls.
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .child(rows.viewport())
            .build();
        let footer = HintFooter::new("quake-footer", HINT_SPACING_PX);
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(LIST_WIDTH_PX)
            .focusable(true)
            .css_classes(["quake-list"])
            .build();
        card.append(notice.widget());
        card.append(&scroller);
        card.append(footer.widget());
        // The clamp keeps a footer or notice wider than the list from widening it.
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(LIST_WIDTH_PX)
            .tightening_threshold(LIST_WIDTH_PX)
            .unit(libadwaita::LengthUnit::Px)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::End)
            .margin_top(TERMINAL_STRIP_PX)
            .margin_bottom(CORNER_MARGIN_PX)
            .margin_end(CORNER_MARGIN_PX)
            .build();
        let motion = Motion::rising_within(&clamp, &card);
        clamp.set_child(Some(motion.widget()));
        let overlay = Rc::new(Self {
            clamp,
            card,
            motion,
            notice,
            rows,
            footer,
            handler,
            local_host: glib::host_name().to_string(),
            shown: RefCell::new(None),
            monograms: RefCell::default(),
        });
        overlay.connect();
        overlay
    }

    /// The list, for an overlay above the terminal.
    pub(crate) const fn widget(&self) -> &libadwaita::Clamp {
        &self.clamp
    }

    /// Whether the list shows, which then holds the keyboard.
    pub(crate) fn holds_keyboard(&self) -> bool {
        self.motion.is_open()
    }

    /// Gives the keyboard back to the shown list.
    pub(crate) fn focus(&self) {
        self.card.grab_focus();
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
        let had_keyboard = self.holds_keyboard();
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
            // Only an opening list takes the keyboard, so a refresh leaves it where the user put
            // it.
            let opening = !self.motion.is_open();
            self.motion.open();
            if opening {
                self.card.grab_focus();
            }
        } else {
            self.motion.close();
        }
        had_keyboard && !keyboard
    }

    /// Closes the list on a press in `area` outside its card, which still reaches what it
    /// pressed.
    pub(crate) fn close_on_press_outside(self: &Rc<Self>, area: &gtk4::Overlay) {
        let overlay = Rc::downgrade(self);
        on_press_outside(area, &self.card, OutsidePress::PassedOn, move || {
            if let Some(overlay) = overlay.upgrade()
                && overlay.holds_keyboard()
            {
                overlay.send_later(QuakeListCommand::Close);
            }
        });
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
        self.rows.select(list.selected);
        self.notice.show_text(list.notice.as_deref());
        self.footer.show(&list.footer);
    }

    fn rebuild_rows(self: &Rc<Self>, list: &QuakeListView) {
        let mut rebuild = self.rows.rebuild();
        let columns = RowColumns::new(&list.rows);
        let mut section: Option<&QuakeSection> = None;
        for (index, row) in list.rows.iter().enumerate() {
            if section != Some(&row.section) {
                section = Some(&row.section);
                rebuild.append(
                    &gtk4::Label::builder()
                        .label(self.section_title(&row.section))
                        .xalign(0.0)
                        .css_classes(["quake-group"])
                        .build(),
                );
            }
            rebuild.append_row(self.row(index, row, &columns));
        }
        rebuild.finish(list.rows.len());
    }

    fn section_title(&self, section: &QuakeSection) -> String {
        match section {
            QuakeSection::ProjectShells => "Projects".to_owned(),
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

    fn row(self: &Rc<Self>, index: usize, row: &QuakeRow, columns: &RowColumns) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["quake-row"])
            .build();
        set_class(&widget, "current", row.current);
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
            .label(row.detail.as_deref().unwrap_or_default())
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["quake-row-detail"])
            .visible(row.detail.is_some())
            .build();
        let title_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        if row.mark.is_some() {
            let mark = SessionMarkView::new();
            mark.show(row.mark);
            title_line.append(mark.widget());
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
        if let Some(column) = &columns.host {
            let slot = column.slot(&widget);
            if let Some(machine) = &row.machine {
                let marker = HostMarker::named();
                marker.show(
                    marked_machine(machine, &self.local_host),
                    &self.monograms.borrow(),
                );
                slot.append(marker.widget());
            }
        }
        let verb = gtk4::Label::builder()
            .label(row.verb)
            .xalign(1.0)
            .css_classes(["quake-row-verb"])
            .build();
        columns.verb.add_widget(&verb);
        widget.append(&verb);
        if let Some(column) = &columns.shortcut {
            let slot = column.slot(&widget);
            if let Some(shortcut) = row.shortcut {
                let cap = keycap(&shortcut.to_string());
                cap.set_hexpand(true);
                cap.set_halign(gtk4::Align::End);
                slot.append(&cap);
            }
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

/// The columns after a row's title, each as wide as its widest cell so rows line up: the host
/// marker, which rows under their own machine's header leave empty, what Enter does, and the
/// digit that shows a session. A column no row fills takes no room.
struct RowColumns {
    host: Option<RowColumn>,
    verb: gtk4::SizeGroup,
    shortcut: Option<RowColumn>,
}

impl RowColumns {
    fn new(rows: &[QuakeRow]) -> Self {
        let column = |filled: bool| filled.then(RowColumn::new);
        Self {
            host: column(rows.iter().any(|row| row.machine.is_some())),
            verb: gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal),
            shortcut: column(rows.iter().any(|row| row.shortcut.is_some())),
        }
    }
}

struct RowColumn {
    width: gtk4::SizeGroup,
}

impl RowColumn {
    fn new() -> Self {
        Self {
            width: gtk4::SizeGroup::new(gtk4::SizeGroupMode::Horizontal),
        }
    }

    /// Appends the column's cell to `row`, empty until the caller fills it.
    fn slot(&self, row: &gtk4::Box) -> gtk4::Box {
        let slot = gtk4::Box::builder().valign(gtk4::Align::Center).build();
        self.width.add_widget(&slot);
        row.append(&slot);
        slot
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
