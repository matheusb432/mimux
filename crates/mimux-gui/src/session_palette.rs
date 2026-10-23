//! The session palette, after the MUX-0268 command palette mockup: a card centered near the top
//! of the content area, over a scrim that dims the terminal behind it, with the search field,
//! the rows grouped by section, an inline kill confirmation, and the keys of the selected row.
//!
//! The widget draws a [`PaletteView`] and forwards keys and clicks as [`PaletteCommand`]s; the
//! window shell owns every decision. Rows are rebuilt only when the rows or the confirmation
//! change, and a selection change restyles them.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::palette::{
    FooterHint, Highlighted, HostChip, KillConfirmation, Notice, PaletteCommand, PaletteRow,
    PaletteSection, PaletteView, RowIcon,
};
use mimux_models::rgb_color::RgbColor;

use crate::{
    palette_keys,
    widget_parts::{color_dot, keycap, set_class},
};

/// Receives what the user does in the palette.
pub(crate) type PaletteHandler = Rc<dyn Fn(PaletteCommand)>;

const CARD_WIDTH_MAX: i32 = 720;
const CARD_MARGIN_TOP: i32 = 56;
const CARD_MARGIN_SIDE: i32 = 16;
const ROWS_HEIGHT_MAX: i32 = 460;
/// Bounds the rows drawn at once; the search narrows the rest.
const ROWS_SHOWN_MAX: usize = 200;
const ICON_PX: i32 = 16;
const ICON_TILE_PX: i32 = 30;
const HOST_ICON_PX: i32 = 12;
/// The mockup's accent, which marks the characters a search matched.
const MATCH_COLOR: &str = "#78aeed";

pub(crate) struct SessionPalette {
    layer: gtk4::Box,
    card: gtk4::Box,
    search: gtk4::Text,
    spinner: gtk4::Spinner,
    scope: gtk4::Label,
    notice: gtk4::Label,
    viewport: gtk4::Viewport,
    rows: gtk4::Box,
    empty: gtk4::Label,
    footer: gtk4::Box,
    handler: PaletteHandler,
    local_host: String,
    shown: RefCell<Option<PaletteView>>,
    row_widgets: RefCell<Vec<gtk4::Box>>,
    /// Set while the palette writes the search field, so that write is not a command.
    writing_text: Rc<Cell<bool>>,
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
        let entry = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["palette-entry"])
            .build();
        entry.append(&gtk4::Image::from_icon_name("system-search-symbolic"));
        entry.append(&search);
        entry.append(&spinner);
        entry.append(&scope);
        let notice = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .css_classes(["palette-notice"])
            .visible(false)
            .build();
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["palette-rows"])
            .build();
        let viewport = gtk4::Viewport::builder().child(&rows).build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(ROWS_HEIGHT_MAX)
            .child(&viewport)
            .build();
        let empty = gtk4::Label::builder()
            .wrap(true)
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
        for child in [
            entry.upcast_ref::<gtk4::Widget>(),
            notice.upcast_ref(),
            scroller.upcast_ref(),
            empty.upcast_ref(),
            footer.upcast_ref(),
        ] {
            card.append(child);
        }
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
            .visible(false)
            .build();
        layer.append(&clamp);
        let palette = Rc::new(Self {
            layer,
            card,
            search,
            spinner,
            scope,
            notice,
            viewport,
            rows,
            empty,
            footer,
            handler,
            local_host: glib::host_name().to_string(),
            shown: RefCell::new(None),
            row_widgets: RefCell::new(Vec::new()),
            writing_text: Rc::default(),
        });
        palette.connect();
        palette
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    /// Shows `view`, dimming the content behind it when a terminal shows there; `None` hides
    /// the palette. Returns whether the palette just closed, so the caller can give the keyboard
    /// back to the terminal.
    pub(crate) fn show(self: &Rc<Self>, view: Option<&PaletteView>, terminal_behind: bool) -> bool {
        let Some(view) = view else {
            let closing = self.shown.replace(None).is_some();
            if closing {
                self.layer.set_visible(false);
            }
            return closing;
        };
        set_class(&self.layer, "dimming", terminal_behind);
        let opening = !self.layer.is_visible();
        if self.shown.borrow().as_ref() == Some(view) && !opening {
            return false;
        }
        self.layer.set_visible(true);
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
        let rebuild = self
            .shown
            .borrow()
            .as_ref()
            .is_none_or(|shown| shown.rows != view.rows || shown.kill != view.kill);
        if rebuild {
            self.rebuild_rows(view);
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
            if palette.layer.is_visible() {
                palette.search.grab_focus();
            }
        });
    }

    fn show_notice(&self, notice: Option<&Notice>) {
        let Some(notice) = notice else {
            self.notice.set_visible(false);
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
        self.notice.set_visible(true);
    }

    fn rebuild_rows(self: &Rc<Self>, view: &PaletteView) {
        while let Some(child) = self.rows.first_child() {
            self.rows.remove(&child);
        }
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
            let widget = match view.kill.as_ref().filter(|kill| kill.row == index) {
                Some(kill) => self.kill_row(kill),
                None => self.row(index, row),
            };
            self.rows.append(&widget);
            widgets.push(widget);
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
            set_class(widget, "selected", Some(index) == selected);
        }
        if let Some(widget) = selected.and_then(|index| widgets.get(index)) {
            self.viewport.scroll_to(widget, None);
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

    fn row(self: &Rc<Self>, index: usize, row: &PaletteRow) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["palette-row"])
            .build();
        set_class(&widget, "dimmed", row.dimmed);
        set_class(&widget, "offer", row.icon == RowIcon::New);
        widget.append(&row_icon(row));
        widget.append(&Self::row_text(row));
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
            PaletteSection::Sessions | PaletteSection::StartNew | PaletteSection::Available => {}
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
        widget
    }

    fn row_text(row: &PaletteRow) -> gtk4::Box {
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
        if let Some(color) = row.color {
            first.append(&color_dot(RgbColor::from(color)));
        }
        first.append(&title);
        if let Some(program) = &row.program {
            first.append(
                &gtk4::Label::builder()
                    .label(program)
                    .css_classes(["palette-program"])
                    .build(),
            );
        }
        let detail = gtk4::Label::builder()
            .use_markup(true)
            .label(highlight_markup(&row.detail))
            .xalign(0.0)
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["palette-detail"])
            .build();
        let text = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .build();
        text.append(&first);
        text.append(&detail);
        text
    }

    fn host_chip(self: &Rc<Self>, index: usize, chip: &HostChip) -> gtk4::Box {
        let badge = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .valign(gtk4::Align::Center)
            .css_classes(["host-badge"])
            .build();
        let icon = gtk4::Image::builder().pixel_size(HOST_ICON_PX).build();
        match chip {
            HostChip::Local => {
                badge.add_css_class("local");
                icon.set_icon_name(Some("computer-symbolic"));
                badge.append(&icon);
                badge.append(&gtk4::Label::new(Some(&self.local_host)));
                badge.set_tooltip_text(Some("Runs on this machine"));
            }
            HostChip::Remote {
                host,
                offline,
                cycles,
            } => {
                set_class(&badge, "offline", *offline);
                icon.set_icon_name(Some(if *offline {
                    "network-offline-symbolic"
                } else {
                    "computer-symbolic"
                }));
                if *cycles {
                    badge.append(&self.chip_arrow(index, false));
                }
                badge.append(&icon);
                badge.append(
                    &gtk4::Label::builder()
                        .use_markup(true)
                        .label(highlight_markup(host))
                        .build(),
                );
                if *cycles {
                    badge.append(&self.chip_arrow(index, true));
                }
                badge.set_tooltip_text(Some(&if *offline {
                    format!("{} is offline", host.text)
                } else {
                    format!("Runs on {}", host.text)
                }));
            }
        }
        badge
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

    fn kill_row(self: &Rc<Self>, kill: &KillConfirmation) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(12)
            .css_classes(["palette-row", "kill"])
            .build();
        let icon = row_icon_named("user-trash-symbolic");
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
                .css_classes(["palette-title"])
                .build(),
        );
        text.append(
            &gtk4::Label::builder()
                .label(&kill.detail)
                .xalign(0.0)
                .wrap(true)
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

fn row_icon(row: &PaletteRow) -> gtk4::Box {
    let tile = row_icon_named(match row.icon {
        RowIcon::Tab => "utilities-terminal-symbolic",
        RowIcon::Running => "insert-link-symbolic",
        RowIcon::New => "list-add-symbolic",
        RowIcon::Profile => "folder-symbolic",
        RowIcon::Project => "folder-open-symbolic",
    });
    set_class(&tile, "new", row.icon == RowIcon::New);
    tile
}

fn row_icon_named(name: &str) -> gtk4::Box {
    let tile = gtk4::Box::builder()
        .width_request(ICON_TILE_PX)
        .height_request(ICON_TILE_PX)
        .halign(gtk4::Align::Start)
        .valign(gtk4::Align::Center)
        .css_classes(["palette-icon"])
        .build();
    tile.append(
        &gtk4::Image::builder()
            .icon_name(name)
            .pixel_size(ICON_PX)
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .build(),
    );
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
