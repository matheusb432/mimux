//! The session palette, after the MUX-0268 command palette mockup: a card centered near the top
//! of the content area, over a scrim that dims the terminal behind it, with the search field,
//! the rows grouped by section, an inline kill confirmation, and the keys of the selected row.
//!
//! The widget draws a [`PaletteView`] and forwards keys and clicks as [`PaletteCommand`]s; the
//! window shell owns every decision. Program titles update in place; other row or confirmation
//! changes rebuild the rows, and a selection change restyles them. The card keeps one size
//! whatever it shows: rows ellipsize their text instead of widening it, and [`body::PaletteBody`]
//! holds its height.

mod body;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{
    host_monogram::HostMonograms,
    palette::{
        FooterHint, Highlighted, HostChip, KillConfirmation, Notice, PaletteCommand, PaletteRow,
        PaletteSection, PaletteView, RowIcon, RowKey,
    },
};

use self::body::{BodyChildren, PaletteBody};
use crate::{
    motion::Motion,
    palette_keys,
    project_icon::project_icon,
    widget_parts::{HostMarker, MarkedMachine, keycap, set_class},
};

/// Receives what the user does in the palette.
pub(crate) type PaletteHandler = Rc<dyn Fn(PaletteCommand)>;

const CARD_WIDTH_MAX: i32 = 720;
const CARD_MARGIN_TOP: i32 = 56;
const CARD_MARGIN_SIDE: i32 = 16;
const BODY_HEIGHT_PX: i32 = 460;
/// Bounds the rows drawn at once; the search narrows the rest.
const ROWS_SHOWN_MAX: usize = 200;
const ICON_PX: i32 = 16;
const ICON_TILE_PX: i32 = 30;
/// Space between a host offer's arrows and its host marker.
const HOST_ARROW_SPACING_PX: i32 = 3;
/// The mockup's accent, which marks the characters a search matched.
const MATCH_COLOR: &str = "#78aeed";

pub(crate) struct SessionPalette {
    layer: gtk4::Box,
    /// Fades the scrim while the card rises.
    motion: Motion,
    card: gtk4::Box,
    search: gtk4::Text,
    spinner: gtk4::Spinner,
    scope: gtk4::Label,
    notice: gtk4::Label,
    notice_motion: Motion,
    viewport: gtk4::Viewport,
    rows: gtk4::Box,
    empty: gtk4::Label,
    footer: gtk4::Box,
    handler: PaletteHandler,
    local_host: String,
    shown: RefCell<Option<PaletteView>>,
    /// The monograms the shown rows' host markers draw.
    monograms: RefCell<HostMonograms>,
    row_widgets: RefCell<Vec<SessionPaletteRow>>,
    confirmation: RefCell<Option<ShownConfirmation>>,
    /// Set while the palette writes the search field, so that write is not a command.
    writing_text: Rc<Cell<bool>>,
}

struct SessionPaletteRow {
    widget: gtk4::Box,
    program: Option<gtk4::Label>,
}

/// The kill confirmation the rows show, kept across rebuilds so it rises in once and fades out
/// once it leaves.
struct ShownConfirmation {
    kill: KillConfirmation,
    widget: gtk4::Box,
    motion: Motion,
}

impl SessionPalette {
    pub(crate) fn new(handler: PaletteHandler) -> Rc<Self> {
        let search = gtk4::Text::builder()
            .hexpand(true)
            .css_classes(["palette-search"])
            .build();
        let spinner = gtk4::Spinner::builder().visible(false).build();
        let scope = gtk4::Label::builder()
            .css_classes(["palette-scope"])
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .build();
        let entry = search_entry(&search, &spinner, &scope);
        let notice = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .css_classes(["palette-notice"])
            .build();
        let notice_motion = Motion::rising(&notice);
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["palette-rows"])
            .build();
        let viewport = gtk4::Viewport::builder().child(&rows).build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(&viewport)
            .build();
        let empty = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .justify(gtk4::Justification::Center)
            .css_classes(["palette-empty"])
            .visible(false)
            .build();
        let footer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(18)
            .css_classes(["palette-footer"])
            .build();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["palette"])
            .build();
        let body = PaletteBody::new(
            BodyChildren {
                notice: notice.clone().upcast(),
                rows: scroller.upcast(),
                empty: empty.clone().upcast(),
            },
            BODY_HEIGHT_PX,
        );
        card.append(&entry);
        card.append(&body);
        card.append(&footer);
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(CARD_WIDTH_MAX)
            .tightening_threshold(CARD_WIDTH_MAX)
            .child(&card)
            .valign(gtk4::Align::Start)
            .hexpand(true)
            .margin_top(CARD_MARGIN_TOP)
            .margin_start(CARD_MARGIN_SIDE)
            .margin_end(CARD_MARGIN_SIDE)
            .build();
        let layer = gtk4::Box::builder()
            .css_classes(["palette-layer"])
            .hexpand(true)
            .vexpand(true)
            .build();
        layer.append(&clamp);
        let motion = Motion::rising_within(&layer, &clamp);
        let palette = Rc::new(Self {
            layer,
            motion,
            card,
            search,
            spinner,
            scope,
            notice,
            notice_motion,
            viewport,
            rows,
            empty,
            footer,
            handler,
            local_host: glib::host_name().to_string(),
            shown: RefCell::new(None),
            monograms: RefCell::default(),
            row_widgets: RefCell::new(Vec::new()),
            confirmation: RefCell::new(None),
            writing_text: Rc::default(),
        });
        palette.connect();
        palette
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    pub(crate) fn focus(&self) {
        self.search.grab_focus();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.shown.borrow().is_some()
    }

    /// Shows `view`, dimming the content behind it when a terminal shows there; `None` hides
    /// the palette. Returns whether the palette just closed, so the caller can give the keyboard
    /// back to the terminal.
    pub(crate) fn show(
        self: &Rc<Self>,
        view: Option<&PaletteView>,
        terminal_behind: bool,
        monograms: &HostMonograms,
    ) -> bool {
        let Some(view) = view else {
            let closing = self.shown.replace(None).is_some();
            if closing {
                self.motion.close();
                // The rows rebuild when the palette opens again, without the confirmation.
                self.confirmation.replace(None);
            }
            return closing;
        };
        set_class(&self.layer, "dimming", terminal_behind);
        let opening = !self.motion.is_open();
        let monograms_changed = *self.monograms.borrow() != *monograms;
        if self.shown.borrow().as_ref() == Some(view) && !opening && !monograms_changed {
            return false;
        }
        if monograms_changed {
            self.monograms.replace(monograms.clone());
        }
        self.motion.open();
        if self.search.text() != view.text {
            self.writing_text.set(true);
            self.search.set_text(&view.text);
            self.search.set_position(-1);
            self.writing_text.set(false);
        }
        self.search.set_placeholder_text(Some(view.placeholder));
        self.scope.set_label(&view.scope);
        self.spinner.set_visible(view.pending);
        self.spinner.set_spinning(view.pending);
        self.show_notice(view.notice.as_ref());
        let rebuild = monograms_changed
            || self.shown.borrow().as_ref().is_none_or(|shown| {
                shown.kill != view.kill
                    || shown.rows.len() != view.rows.len()
                    || shown.rows.iter().zip(&view.rows).any(|(previous, row)| {
                        let mut previous = previous.clone();
                        previous.program.clone_from(&row.program);
                        previous != *row
                    })
            });
        if rebuild {
            self.rebuild_rows(view);
        }
        for (widget, row) in self.row_widgets.borrow().iter().zip(&view.rows) {
            if let Some(program) = &widget.program {
                program.set_label(row.program.as_deref().unwrap_or_default());
                program.set_visible(row.program.is_some());
            }
        }
        self.show_selection(view.selected);
        self.show_footer(&view.footer);
        self.empty
            .set_label(view.empty.as_deref().unwrap_or_default());
        self.empty.set_visible(view.empty.is_some());
        self.shown.replace(Some(view.clone()));
        if opening {
            self.search.grab_focus();
        }
        false
    }

    fn connect(self: &Rc<Self>) {
        let handler = Rc::clone(&self.handler);
        let writing = Rc::clone(&self.writing_text);
        self.search.connect_changed(move |search| {
            if !writing.get() {
                handler(PaletteCommand::SetText(search.text().to_string()));
            }
        });
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = palette)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| {
                let Some(page) = palette.shown.borrow().as_ref().map(|view| view.page) else {
                    return glib::Propagation::Proceed;
                };
                match palette_keys::palette_command(key, modifiers, page) {
                    Some(command) => {
                        (palette.handler)(command);
                        glib::Propagation::Stop
                    }
                    None => glib::Propagation::Proceed,
                }
            }
        ));
        self.search.add_controller(keys);
        // A press outside the card dismisses the palette.
        let outside = gtk4::GestureClick::new();
        outside.connect_pressed(glib::clone!(
            #[weak(rename_to = palette)]
            self,
            move |gesture, _, x, y| {
                let inside = palette
                    .layer
                    .pick(x, y, gtk4::PickFlags::DEFAULT)
                    .is_some_and(|picked| {
                        picked == palette.card || picked.is_ancestor(&palette.card)
                    });
                if !inside {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    palette.send_later(vec![PaletteCommand::Dismiss]);
                }
            }
        ));
        self.layer.add_controller(outside);
    }

    /// Runs `commands` once the current signal returns, since they may rebuild the widget that
    /// emitted it, then returns focus to the search field.
    fn send_later(self: &Rc<Self>, commands: Vec<PaletteCommand>) {
        let palette = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(palette) = palette.upgrade() else {
                return;
            };
            for command in commands {
                (palette.handler)(command);
            }
            if palette.motion.is_open() {
                palette.search.grab_focus();
            }
        });
    }

    fn show_notice(&self, notice: Option<&Notice>) {
        let Some(notice) = notice else {
            self.notice_motion.close();
            return;
        };
        let (text, class) = match notice {
            Notice::Failure(text) => (text, "failure"),
            Notice::Success(text) => (text, "success"),
            Notice::Hint(text) => (text, "hint"),
        };
        for candidate in ["failure", "success", "hint"] {
            set_class(&self.notice, candidate, candidate == class);
        }
        self.notice.set_label(text);
        self.notice_motion.open();
    }

    fn rebuild_rows(self: &Rc<Self>, view: &PaletteView) {
        while let Some(child) = self.rows.first_child() {
            self.rows.remove(&child);
        }
        let mut leaving = self.confirmation.take();
        let mut widgets = Vec::with_capacity(view.rows.len().min(ROWS_SHOWN_MAX));
        let mut section: Option<PaletteSection> = None;
        for (index, row) in view.rows.iter().take(ROWS_SHOWN_MAX).enumerate() {
            if section != Some(row.section) {
                section = Some(row.section);
                self.rows.append(
                    &gtk4::Label::builder()
                        .label(row.section.title())
                        .xalign(0.0)
                        .css_classes(["palette-group"])
                        .build(),
                );
            }
            let kill = view.kill.as_ref().filter(|kill| kill.row == index);
            let widget = match kill {
                Some(kill) => SessionPaletteRow {
                    widget: self.confirmation_row(kill, &mut leaving),
                    program: None,
                },
                None => self.row(index, row),
            };
            // A confirmation that left fades out over the row returning in its place, or after the
            // rows once a search filtered its own away.
            match leaving.take_if(|shown| shown.kill.row == index && kill.is_none()) {
                Some(shown) => {
                    let place = gtk4::Overlay::builder().child(&widget.widget).build();
                    place.add_overlay(&shown.widget);
                    place.set_measure_overlay(&shown.widget, true);
                    self.rows.append(&place);
                    shown.motion.close();
                }
                None => self.rows.append(&widget.widget),
            }
            widgets.push(widget);
        }
        if let Some(shown) = leaving {
            self.rows.append(&shown.widget);
            shown.motion.close();
        }
        if let Some(shown) = self.confirmation.borrow().as_ref() {
            shown.motion.open();
        }
        if let Some(hidden) = view
            .rows
            .len()
            .checked_sub(ROWS_SHOWN_MAX)
            .filter(|n| *n > 0)
        {
            self.rows.append(
                &gtk4::Label::builder()
                    .label(format!("{hidden} more; type to narrow the list"))
                    .css_classes(["palette-more"])
                    .build(),
            );
        }
        self.row_widgets.replace(widgets);
    }

    fn show_selection(&self, selected: Option<usize>) {
        let widgets = self.row_widgets.borrow();
        for (index, widget) in widgets.iter().enumerate() {
            set_class(&widget.widget, "selected", Some(index) == selected);
        }
        if let Some(widget) = selected.and_then(|index| widgets.get(index)) {
            self.viewport.scroll_to(&widget.widget, None);
        }
    }

    fn show_footer(&self, hints: &[FooterHint]) {
        while let Some(child) = self.footer.first_child() {
            self.footer.remove(&child);
        }
        for hint in hints {
            let item = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(6)
                .build();
            item.append(&keycap(hint.keys));
            item.append(&gtk4::Label::new(Some(&hint.label)));
            self.footer.append(&item);
        }
    }

    fn row(self: &Rc<Self>, index: usize, row: &PaletteRow) -> SessionPaletteRow {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["palette-row"])
            .build();
        set_class(&widget, "dimmed", row.dimmed);
        set_class(&widget, "offer", row.section == PaletteSection::StartNew);
        widget.append(&row_icon(row));
        let (text, program) = Self::row_text(row);
        widget.append(&text);
        if let Some(chip) = &row.host {
            widget.append(&self.host_chip(index, chip));
        }
        let verb = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .hexpand(true)
            .halign(gtk4::Align::End)
            .css_classes(["palette-verb"])
            .build();
        verb.append(&gtk4::Label::new(Some(&row.verb)));
        let enter = keycap("Enter");
        enter.add_css_class("palette-enter");
        verb.append(&enter);
        widget.append(&verb);
        match row.section {
            PaletteSection::Sessions | PaletteSection::StartNew if row.tab.is_some() => {
                let close = self.row_button(
                    "window-close-symbolic",
                    "Close the tab and keep the session",
                    vec![PaletteCommand::Select(index), PaletteCommand::CloseTab],
                );
                close.add_css_class("palette-close");
                widget.append(&close);
            }
            PaletteSection::Hosts => {
                if matches!(row.key, RowKey::Host(_)) {
                    widget.append(&self.row_button(
                        "dialog-information-symbolic",
                        "Show or hide connection diagnostics",
                        vec![
                            PaletteCommand::Select(index),
                            PaletteCommand::ToggleHostDiagnostics,
                        ],
                    ));
                }
            }
            PaletteSection::Profiles => {
                widget.append(&self.row_button(
                    "document-edit-symbolic",
                    "Edit the profile's projects",
                    vec![PaletteCommand::Select(index), PaletteCommand::EditProjects],
                ));
            }
            PaletteSection::Members => {
                for (icon, tooltip, toward_start) in [
                    ("go-up-symbolic", "Move up", true),
                    ("go-down-symbolic", "Move down", false),
                ] {
                    widget.append(&self.row_button(
                        icon,
                        tooltip,
                        vec![
                            PaletteCommand::Select(index),
                            PaletteCommand::MoveProject { toward_start },
                        ],
                    ));
                }
            }
            PaletteSection::Sessions
            | PaletteSection::StartNew
            | PaletteSection::Commands
            | PaletteSection::Available => {}
        }
        let click = gtk4::GestureClick::new();
        click.connect_released(glib::clone!(
            #[weak(rename_to = palette)]
            self,
            move |gesture, _, _, _| {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                palette.send_later(vec![
                    PaletteCommand::Select(index),
                    PaletteCommand::Activate,
                ]);
            }
        ));
        widget.add_controller(click);
        SessionPaletteRow {
            widget,
            program: Some(program),
        }
    }

    fn row_text(row: &PaletteRow) -> (gtk4::Box, gtk4::Label) {
        let title = gtk4::Label::builder()
            .use_markup(true)
            .label(highlight_markup(&row.title))
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["palette-title"])
            .build();
        let first = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        first.append(&title);
        let program = gtk4::Label::builder()
            .label(row.program.as_deref().unwrap_or_default())
            .visible(row.program.is_some())
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["palette-program"])
            .build();
        first.append(&program);
        let detail = gtk4::Label::builder()
            .use_markup(true)
            .label(highlight_markup(&row.detail))
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["palette-detail"])
            .build();
        if row.section == PaletteSection::Hosts {
            detail.set_ellipsize(gtk4::pango::EllipsizeMode::None);
            detail.set_wrap(true);
            detail.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        }
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .build();
        text.append(&first);
        text.append(&detail);
        (text, program)
    }

    /// The row's host marker, between arrows when the row's offer can move to another host.
    fn host_chip(self: &Rc<Self>, index: usize, chip: &HostChip) -> gtk4::Box {
        let marker = HostMarker::named();
        let monograms = self.monograms.borrow();
        let HostChip::Remote {
            host,
            offline,
            cycles,
        } = chip
        else {
            marker.show(MarkedMachine::Local(&self.local_host), &monograms);
            return marker.widget().clone();
        };
        marker.show(
            MarkedMachine::Remote {
                host: &host.text,
                offline: *offline,
            },
            &monograms,
        );
        marker.set_name_markup(&highlight_markup(host));
        if !cycles {
            return marker.widget().clone();
        }
        let offer = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(HOST_ARROW_SPACING_PX)
            .valign(gtk4::Align::Center)
            .build();
        offer.append(&self.chip_arrow(index, false));
        offer.append(marker.widget());
        offer.append(&self.chip_arrow(index, true));
        offer
    }

    fn chip_arrow(self: &Rc<Self>, index: usize, forward: bool) -> gtk4::Button {
        let button = self.row_button(
            if forward {
                "go-next-symbolic"
            } else {
                "go-previous-symbolic"
            },
            if forward {
                "Next host"
            } else {
                "Previous host"
            },
            vec![
                PaletteCommand::Select(index),
                PaletteCommand::CycleHost { forward },
            ],
        );
        button.add_css_class("palette-host-arrow");
        button
    }

    /// The row confirming `kill`: the one `leaving` holds while it confirms the same kill, else a
    /// new one, which rises in once the rows show it.
    fn confirmation_row(
        self: &Rc<Self>,
        kill: &KillConfirmation,
        leaving: &mut Option<ShownConfirmation>,
    ) -> gtk4::Box {
        let shown = leaving
            .take_if(|shown| shown.kill == *kill)
            .unwrap_or_else(|| {
                let widget = self.kill_row(kill);
                ShownConfirmation {
                    kill: kill.clone(),
                    motion: Motion::rising(&widget),
                    widget,
                }
            });
        let widget = shown.widget.clone();
        self.confirmation.replace(Some(shown));
        widget
    }

    fn kill_row(self: &Rc<Self>, kill: &KillConfirmation) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["palette-row", "kill"])
            .build();
        let icon = row_icon_tile(&named_icon("user-trash-symbolic"));
        widget.append(&icon);
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .build();
        text.append(
            &gtk4::Label::builder()
                .label(&kill.title)
                .xalign(0.0)
                .ellipsize(gtk4::pango::EllipsizeMode::End)
                .css_classes(["palette-title"])
                .build(),
        );
        text.append(
            &gtk4::Label::builder()
                .label(&kill.detail)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .css_classes(["palette-detail"])
                .build(),
        );
        widget.append(&text);
        for (label, class, command) in [
            ("Keep", "palette-keep", PaletteCommand::CancelKill),
            (
                "Kill session",
                "destructive-action",
                PaletteCommand::ConfirmKill,
            ),
        ] {
            let button = gtk4::Button::builder()
                .label(label)
                .valign(gtk4::Align::Center)
                .css_classes([class])
                .build();
            button.connect_clicked(glib::clone!(
                #[weak(rename_to = palette)]
                self,
                move |_| palette.send_later(vec![command.clone()])
            ));
            widget.append(&button);
        }
        widget
    }

    fn row_button(
        self: &Rc<Self>,
        icon: &str,
        tooltip: &str,
        commands: Vec<PaletteCommand>,
    ) -> gtk4::Button {
        let button = gtk4::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "circular", "palette-row-button"])
            .build();
        button.connect_clicked(glib::clone!(
            #[weak(rename_to = palette)]
            self,
            move |_| palette.send_later(commands.clone())
        ));
        button
    }
}

/// The card's top bar: the search field between its icon and what it covers.
fn search_entry(search: &gtk4::Text, spinner: &gtk4::Spinner, scope: &gtk4::Label) -> gtk4::Box {
    let entry = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .css_classes(["palette-entry"])
        .build();
    entry.append(&gtk4::Image::from_icon_name("system-search-symbolic"));
    entry.append(search);
    entry.append(spinner);
    entry.append(scope);
    entry
}

fn row_icon(row: &PaletteRow) -> gtk4::Box {
    let tile = row_icon_tile(&match &row.icon {
        RowIcon::Project { icon, color } => project_icon(icon, *color, ICON_PX),
        RowIcon::MissingProject => named_icon("dialog-question-symbolic"),
        RowIcon::Profile => named_icon("folder-symbolic"),
        RowIcon::Upload => named_icon("document-send-symbolic"),
        RowIcon::Settings => named_icon("emblem-system-symbolic"),
        RowIcon::Appearance => named_icon("applications-graphics-symbolic"),
        RowIcon::Host => named_icon("network-server-symbolic"),
    });
    set_class(&tile, "new", row.section == PaletteSection::StartNew);
    tile
}

fn named_icon(name: &str) -> gtk4::Image {
    gtk4::Image::builder()
        .icon_name(name)
        .pixel_size(ICON_PX)
        .build()
}

fn row_icon_tile(icon: &gtk4::Image) -> gtk4::Box {
    let tile = gtk4::Box::builder()
        .width_request(ICON_TILE_PX)
        .height_request(ICON_TILE_PX)
        .hexpand(false)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .css_classes(["palette-icon"])
        .build();
    // The box gives a child only its natural width unless it expands, so centering needs both.
    icon.set_hexpand(true);
    icon.set_halign(gtk4::Align::Center);
    icon.set_valign(gtk4::Align::Center);
    tile.append(icon);
    tile
}

/// Pango markup for `text` with its matched characters underlined in the accent.
fn highlight_markup(text: &Highlighted) -> String {
    let mut markup = String::with_capacity(text.text.len());
    let mut marking = false;
    for (index, character) in text.text.chars().enumerate() {
        let matched = text.positions.contains(&index);
        if matched != marking {
            markup.push_str(if matched {
                "<span underline=\"single\" underline_color=\""
            } else {
                "</span>"
            });
            if matched {
                markup.push_str(MATCH_COLOR);
                markup.push_str("\">");
            }
            marking = matched;
        }
        markup.push_str(&glib::markup_escape_text(
            character.encode_utf8(&mut [0; 4]),
        ));
    }
    if marking {
        markup.push_str("</span>");
    }
    markup
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_underlines_matched_runs_and_escapes_text() {
        let text = Highlighted {
            text: "a<b&c".to_owned(),
            positions: vec![1, 2, 4],
        };
        assert_eq!(
            highlight_markup(&text),
            "a<span underline=\"single\" underline_color=\"#78aeed\">&lt;b</span>&amp;\
             <span underline=\"single\" underline_color=\"#78aeed\">c</span>"
        );
    }
}
