//! The session palette, after the MUX-0268 command palette mockup: a card centered near the top
//! of the content area, over a scrim that dims the terminal behind it, with the search field,
//! the rows grouped by section, an inline kill confirmation, and the keys of the selected row.
//! The card is smoked glass, after the MUX-0379 pick, whose [glass](StageCardGlass) the window
//! blurs while only the terminal lies beneath it.
//!
//! The widget draws a [`PaletteView`] and forwards keys and clicks as [`PaletteCommand`]s; the
//! window shell owns every decision. Program titles update in place; other row or confirmation
//! changes rebuild the rows, and a selection change restyles them. The card keeps one size
//! whatever it shows: rows ellipsize their text instead of widening it, and [its body](CardBody)
//! holds its height.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::{
    host_monogram::HostMonograms,
    palette::{
        Highlighted, HostChip, KillConfirmation, PaletteCommand, PaletteRow, PaletteSection,
        PaletteView, RowIcon, RowKey,
    },
};

use crate::{
    appearance_icon::{profile_icon, project_icon},
    motion::Motion,
    palette_keys,
    stage_card::{
        CARD_HINT_SPACING_PX, CardNotice, CardPlacement, CardRows, GuardedText, HintFooter,
        RowsReveal, StageCardLayer,
        body::{BodyChildren, CardBody},
    },
    stage_card_glass::{StageCard, StageCardGlass},
    widget_parts::{HostMarker, MarkedMachine, keycap, set_class},
};

/// Receives what the user does in the palette.
pub(crate) type PaletteHandler = Rc<dyn Fn(PaletteCommand)>;

const CARD_PLACEMENT: CardPlacement = CardPlacement {
    width_max_px: 720,
    margin_top_px: 56,
};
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
    stage_card: StageCardLayer,
    search: GuardedText,
    spinner: gtk4::Spinner,
    scope: gtk4::Label,
    notice: CardNotice,
    rows: CardRows<SessionPaletteRow>,
    empty: gtk4::Label,
    footer: HintFooter,
    handler: PaletteHandler,
    local_host: String,
    shown: RefCell<Option<PaletteView>>,
    /// The monograms the shown rows' host markers draw.
    monograms: RefCell<HostMonograms>,
    confirmation: RefCell<Option<ShownConfirmation>>,
}

struct SessionPaletteRow {
    widget: gtk4::Box,
    program: Option<gtk4::Label>,
}

impl AsRef<gtk4::Widget> for SessionPaletteRow {
    fn as_ref(&self) -> &gtk4::Widget {
        self.widget.upcast_ref()
    }
}

/// The kill confirmation the rows show, kept across rebuilds so it rises in once and fades out
/// once it leaves.
struct ShownConfirmation {
    kill: KillConfirmation,
    widget: gtk4::Box,
    motion: Motion,
}

impl SessionPalette {
    /// A closed palette that names this machine `local_host`.
    pub(crate) fn new(handler: PaletteHandler, local_host: String) -> Rc<Self> {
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
        let typed = Rc::clone(&handler);
        let search = GuardedText::new(search, move |text| typed(PaletteCommand::SetText(text)));
        let notice = CardNotice::new("palette-notice");
        let rows = CardRows::new("palette-rows", RowsReveal::AtOnce);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .child(rows.viewport())
            .build();
        let empty = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .justify(gtk4::Justification::Center)
            .css_classes(["palette-empty"])
            .visible(false)
            .build();
        let footer = HintFooter::new("palette-footer", CARD_HINT_SPACING_PX);
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["palette"])
            .build();
        let body = CardBody::new(
            BodyChildren {
                notice: notice.widget().clone().upcast(),
                rows: scroller.upcast(),
                empty: empty.clone().upcast(),
            },
            BODY_HEIGHT_PX,
        );
        card.append(&entry);
        card.append(&body);
        card.append(footer.widget());
        let palette = Rc::new(Self {
            stage_card: StageCardLayer::new(card, StageCard::Palette, CARD_PLACEMENT),
            search,
            spinner,
            scope,
            notice,
            rows,
            empty,
            footer,
            handler,
            local_host,
            shown: RefCell::new(None),
            monograms: RefCell::default(),
            confirmation: RefCell::new(None),
        });
        palette.connect();
        palette
    }

    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        self.stage_card.widget()
    }

    /// The glass beneath the card.
    pub(crate) const fn glass(&self) -> &StageCardGlass {
        self.stage_card.glass()
    }

    pub(crate) fn focus(&self) {
        self.search.widget().grab_focus();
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
                self.stage_card.close();
                // The rows rebuild when the palette opens again, without the confirmation.
                self.confirmation.replace(None);
            }
            return closing;
        };
        let opening = self.stage_card.open(terminal_behind);
        let monograms_changed = *self.monograms.borrow() != *monograms;
        if self.shown.borrow().as_ref() == Some(view) && !opening && !monograms_changed {
            return false;
        }
        if monograms_changed {
            self.monograms.replace(monograms.clone());
        }
        self.search.write(&view.text);
        self.search
            .widget()
            .set_placeholder_text(Some(view.placeholder));
        self.scope.set_label(&view.scope);
        self.spinner.set_visible(view.pending);
        self.spinner.set_spinning(view.pending);
        self.notice.show(view.notice.as_ref());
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
        for (widget, row) in self.rows.rows().iter().zip(&view.rows) {
            if let Some(program) = &widget.program {
                program.set_label(row.program.as_deref().unwrap_or_default());
                program.set_visible(row.program.is_some());
            }
        }
        self.rows.select(view.selected);
        self.footer.show(&view.footer);
        self.empty
            .set_label(view.empty.as_deref().unwrap_or_default());
        self.empty.set_visible(view.empty.is_some());
        self.shown.replace(Some(view.clone()));
        if opening {
            self.focus();
        }
        false
    }

    fn connect(self: &Rc<Self>) {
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
        self.search.widget().add_controller(keys);
        let palette = Rc::downgrade(self);
        self.stage_card.dismiss_on_press_outside(move || {
            if let Some(palette) = palette.upgrade() {
                palette.send_later(vec![PaletteCommand::Dismiss]);
            }
        });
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
            if palette.stage_card.is_open() {
                palette.focus();
            }
        });
    }

    fn rebuild_rows(self: &Rc<Self>, view: &PaletteView) {
        let mut rebuild = self.rows.rebuild();
        let mut leaving = self.confirmation.take();
        let mut section: Option<PaletteSection> = None;
        for (index, row) in view.rows.iter().take(ROWS_SHOWN_MAX).enumerate() {
            if section != Some(row.section) {
                section = Some(row.section);
                rebuild.append(
                    &gtk4::Label::builder()
                        .label(row.section.title())
                        .xalign(0.0)
                        .css_classes(["palette-group"])
                        .build(),
                );
            }
            let kill = view.kill.as_ref().filter(|kill| kill.row == index);
            let (widget, confirmation_bin) = match kill {
                Some(kill) => {
                    let (widget, bin) = self.confirmation_row(kill, &mut leaving);
                    let row = SessionPaletteRow {
                        widget,
                        program: None,
                    };
                    (row, Some(bin))
                }
                None => (self.row(index, row), None),
            };
            // A confirmation that left fades out over the row returning in its place, or after the
            // rows once a search filtered its own away.
            match leaving.take_if(|shown| shown.kill.row == index && kill.is_none()) {
                Some(shown) => {
                    let place = gtk4::Overlay::builder().child(&widget.widget).build();
                    place.add_overlay(shown.motion.widget());
                    place.set_measure_overlay(shown.motion.widget(), true);
                    rebuild.append_row_within(widget, &place);
                    shown.motion.close();
                }
                None => match confirmation_bin {
                    Some(bin) => rebuild.append_row_within(widget, &bin),
                    None => rebuild.append_row(widget),
                },
            }
        }
        if let Some(shown) = leaving {
            rebuild.append(shown.motion.widget());
            shown.motion.close();
        }
        if let Some(shown) = self.confirmation.borrow().as_ref() {
            shown.motion.open();
        }
        rebuild.finish(view.rows.len());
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
            PaletteSection::Sessions | PaletteSection::StartNew | PaletteSection::AwayTabs
                if row.tab.is_some() =>
            {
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
                widget.append(&self.edit_button(index, "Edit the profile"));
                widget.append(&self.row_button(
                    "view-list-symbolic",
                    "Edit the profile's projects",
                    vec![PaletteCommand::Select(index), PaletteCommand::EditProjects],
                ));
            }
            PaletteSection::Members => {
                if row.edit_target().is_some() {
                    widget.append(&self.edit_button(index, "Edit the project"));
                }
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
            PaletteSection::StartNew | PaletteSection::Available => {
                widget.append(&self.edit_button(index, "Edit the project"));
            }
            PaletteSection::Sessions | PaletteSection::Commands | PaletteSection::AwayTabs => {}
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

    /// The row confirming `kill` and the bin its motion moves it in, which the rows place: the one
    /// `leaving` holds while it confirms the same kill, else a new one, which rises in once the
    /// rows show it.
    fn confirmation_row(
        self: &Rc<Self>,
        kill: &KillConfirmation,
        leaving: &mut Option<ShownConfirmation>,
    ) -> (gtk4::Box, crate::motion::MotionBin) {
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
        let placed = (shown.widget.clone(), shown.motion.widget().clone());
        self.confirmation.replace(Some(shown));
        placed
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

    /// Opens the card that edits the row's profile or project.
    fn edit_button(self: &Rc<Self>, index: usize, tooltip: &str) -> gtk4::Button {
        self.row_button(
            "document-edit-symbolic",
            tooltip,
            vec![PaletteCommand::Select(index), PaletteCommand::EditRow],
        )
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
        RowIcon::Profile(appearance) => profile_icon(*appearance, ICON_PX),
        RowIcon::Upload => named_icon("document-send-symbolic"),
        RowIcon::Settings => named_icon("emblem-system-symbolic"),
        RowIcon::Appearance => named_icon("applications-graphics-symbolic"),
        RowIcon::Host => named_icon("network-server-symbolic"),
        RowIcon::Create => named_icon("list-add-symbolic"),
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
pub(crate) fn highlight_markup(text: &Highlighted) -> String {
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
