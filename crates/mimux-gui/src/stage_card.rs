//! The parts the cards over a window's stage share, so the session palette, the task picker, and
//! the quake's session list look and behave alike: the [scrim](StageCardLayer) a centered card
//! opens over, the dismissal [on a press outside a card](on_press_outside), the
//! [notice](CardNotice) a card raises, its [list of rows](CardRows), the [body](body::CardBody)
//! that holds a searching card's height, the [text fields](GuardedText) it writes, and its
//! [footer of key hints](HintFooter). Each card builds its own rows.

pub(crate) mod body;
pub(crate) mod hint_wrap;

use std::{
    cell::{Ref, RefCell},
    time::Duration,
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::palette::{FooterHint, Notice};

use self::hint_wrap::HintWrap;
use crate::{
    motion::{self, Motion},
    stage_card_glass::{StageCard, StageCardGlass},
    widget_parts::{keycap, set_class},
};

/// Keeps a centered card clear of the stage's sides and bottom.
const CARD_MARGIN_PX: i32 = 16;
/// The classes that color a notice by its kind.
const NOTICE_KIND_CLASSES: [&str; 3] = ["failure", "success", "hint"];
/// Between a stage card's hints, as wide as the card's padding.
pub(crate) const CARD_HINT_SPACING_PX: i32 = 18;
const HINT_LINE_SPACING_PX: i32 = 4;
/// Between a hint's keys and what they do.
const HINT_KEYS_SPACING_PX: i32 = 6;

/// Where a centered card stands over the stage.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CardPlacement {
    pub(crate) width_max_px: i32,
    /// Between the stage's top and the card's.
    pub(crate) margin_top_px: i32,
}

/// A card centered near the top of the stage over a scrim, which dims the stage while a terminal
/// shows there and fades while the card rises, with the [glass](StageCardGlass) beneath the card.
/// The scrim and the card fade each on its own, so neither fade draws the whole stage again.
pub(crate) struct StageCardLayer {
    layer: gtk4::Overlay,
    scrim: gtk4::Box,
    card: gtk4::Box,
    motion: Motion,
    glass: StageCardGlass,
}

impl StageCardLayer {
    pub(crate) fn new(card: gtk4::Box, glass: StageCard, placement: CardPlacement) -> Self {
        let clamp = libadwaita::Clamp::builder()
            .maximum_size(placement.width_max_px)
            .tightening_threshold(placement.width_max_px)
            .child(&card)
            .valign(gtk4::Align::Start)
            .hexpand(true)
            .margin_top(placement.margin_top_px)
            .margin_bottom(CARD_MARGIN_PX)
            .margin_start(CARD_MARGIN_PX)
            .margin_end(CARD_MARGIN_PX)
            .build();
        let scrim = gtk4::Box::builder()
            .css_classes(["palette-scrim"])
            .hexpand(true)
            .vexpand(true)
            .build();
        let layer = gtk4::Overlay::builder()
            .css_classes(["palette-layer"])
            .child(&scrim)
            .hexpand(true)
            .vexpand(true)
            .build();
        let motion = Motion::rising_over_scrim(&layer, &scrim, &clamp);
        layer.add_overlay(motion.widget());
        layer.set_measure_overlay(motion.widget(), true);
        let glass = StageCardGlass::new(glass, &layer, &card);
        Self {
            layer,
            scrim,
            card,
            motion,
            glass,
        }
    }

    /// The layer holding the scrim and the card, for an overlay above the stage.
    pub(crate) const fn widget(&self) -> &gtk4::Overlay {
        &self.layer
    }

    pub(crate) const fn card(&self) -> &gtk4::Box {
        &self.card
    }

    pub(crate) const fn glass(&self) -> &StageCardGlass {
        &self.glass
    }

    /// Whether the card is open or opening, rather than closing or closed.
    pub(crate) fn is_open(&self) -> bool {
        self.motion.is_open()
    }

    /// Opens the card, or keeps it open, dimming the stage while `terminal_behind`. Returns
    /// whether it was closed or closing.
    pub(crate) fn open(&self, terminal_behind: bool) -> bool {
        set_class(&self.scrim, "dimming", terminal_behind);
        let opening = !self.motion.is_open();
        self.motion.open();
        if opening {
            self.glass.open();
        }
        opening
    }

    pub(crate) fn close(&self) {
        self.motion.close();
        self.glass.close();
    }

    /// Runs `dismiss` on each press on the scrim outside the card, which goes no further.
    pub(crate) fn dismiss_on_press_outside(&self, dismiss: impl Fn() + 'static) {
        on_press_outside(&self.layer, &self.card, OutsidePress::Taken, dismiss);
    }
}

/// What becomes of a press outside a card besides what the card does about it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum OutsidePress {
    /// The press goes no further, as on a scrim that covers the stage.
    Taken,
    /// The press still reaches what it landed on, as beside a card that leaves the terminal
    /// uncovered; the area hears it before its children do.
    PassedOn,
}

/// Runs `outside` on each press within `area` that lands outside `card`, which lies within it.
pub(crate) fn on_press_outside(
    area: &impl IsA<gtk4::Widget>,
    card: &impl IsA<gtk4::Widget>,
    press: OutsidePress,
    outside: impl Fn() + 'static,
) {
    let gesture = gtk4::GestureClick::new();
    if press == OutsidePress::PassedOn {
        gesture.set_propagation_phase(gtk4::PropagationPhase::Capture);
    }
    let card = card.upcast_ref::<gtk4::Widget>().downgrade();
    gesture.connect_pressed(move |gesture, _, x, y| {
        let (Some(area), Some(card)) = (gesture.widget(), card.upgrade()) else {
            return;
        };
        let inside = area
            .pick(x, y, gtk4::PickFlags::DEFAULT)
            .is_some_and(|picked| picked == card || picked.is_ancestor(&card));
        if inside {
            return;
        }
        if press == OutsidePress::Taken {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
        }
        outside();
    });
    area.add_controller(gesture);
}

/// A line a card raises with something to say, which rises in and sinks away as the card's do and
/// wraps rather than widen the card.
pub(crate) struct CardNotice {
    label: gtk4::Label,
    motion: Motion,
}

impl CardNotice {
    /// A notice the card's stylesheet draws under `class`.
    pub(crate) fn new(class: &str) -> Self {
        let label = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .css_classes([class])
            .build();
        let motion = Motion::rising(&label);
        Self { label, motion }
    }

    /// The line within the bin its motion moves it in, which the card places.
    pub(crate) fn widget(&self) -> &crate::motion::MotionBin {
        self.motion.widget()
    }

    /// Shows `notice`, colored by its kind, or hides the line for `None`.
    pub(crate) fn show(&self, notice: Option<&Notice>) {
        match notice {
            Some(Notice::Failure(text)) => self.reveal(text, Some("failure")),
            Some(Notice::Success(text)) => self.reveal(text, Some("success")),
            Some(Notice::Hint(text)) => self.reveal(text, Some("hint")),
            None => self.motion.close(),
        }
    }

    /// Shows `text` in the card's own notice color, or hides the line for `None`.
    pub(crate) fn show_text(&self, text: Option<&str>) {
        match text {
            Some(text) => self.reveal(text, None),
            None => self.motion.close(),
        }
    }

    fn reveal(&self, text: &str, kind_class: Option<&str>) {
        for class in NOTICE_KIND_CLASSES {
            set_class(&self.label, class, Some(class) == kind_class);
        }
        self.label.set_label(text);
        self.motion.open();
    }
}

/// When a card scrolls its selected row into view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RowsReveal {
    /// As it marks the row, for rows in a scroller whose height stays put.
    AtOnce,
    /// Once the card lays out again, for rows in a scroller that grows with them, which knows
    /// where its rows lie only then.
    AfterLayout,
}

/// A card's rows in a viewport the card scrolls, rebuilt whole when they change, with the selected
/// row marked `selected` and kept in view. `R` is a card's own record of a row it built.
pub(crate) struct CardRows<R> {
    viewport: gtk4::Viewport,
    list: gtk4::Box,
    rows: RefCell<Vec<R>>,
    reveal: RowsReveal,
}

impl<R: AsRef<gtk4::Widget>> CardRows<R> {
    /// Rows the card's stylesheet draws under `class`.
    pub(crate) fn new(class: &str, reveal: RowsReveal) -> Self {
        let list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes([class])
            .build();
        let viewport = gtk4::Viewport::builder().child(&list).build();
        Self {
            viewport,
            list,
            rows: RefCell::new(Vec::new()),
            reveal,
        }
    }

    /// The rows' viewport, for the card's scroller.
    pub(crate) const fn viewport(&self) -> &gtk4::Viewport {
        &self.viewport
    }

    /// The rows the last rebuild appended, in order.
    pub(crate) fn rows(&self) -> Ref<'_, [R]> {
        Ref::map(self.rows.borrow(), Vec::as_slice)
    }

    /// Empties the list for the rows the returned rebuild appends.
    pub(crate) fn rebuild(&self) -> RowsRebuild<'_, R> {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        RowsRebuild {
            card_rows: self,
            rows: Vec::new(),
        }
    }

    /// Marks the row at `selected` and scrolls it into view, as when what the card shows around
    /// it changed.
    pub(crate) fn select(&self, selected: Option<usize>) {
        let rows = self.rows.borrow();
        for (index, row) in rows.iter().enumerate() {
            set_class(row.as_ref(), "selected", Some(index) == selected);
        }
        let Some(row) = selected.and_then(|index| rows.get(index)) else {
            return;
        };
        match self.reveal {
            RowsReveal::AtOnce => self.viewport.scroll_to(row.as_ref(), None),
            RowsReveal::AfterLayout => scroll_after_layout(&self.viewport, row.as_ref()),
        }
    }
}

/// Scrolls `viewport` to `row` once its window draws a frame and lays out again.
fn scroll_after_layout(viewport: &gtk4::Viewport, row: &gtk4::Widget) {
    // The viewport keeps the callback until it runs, so the callback holds neither widget.
    let weak_viewport = viewport.downgrade();
    let row = row.downgrade();
    motion::after_frames(viewport.upcast_ref(), Duration::ZERO, move || {
        if let (Some(viewport), Some(row)) = (weak_viewport.upgrade(), row.upgrade()) {
            viewport.scroll_to(&row, None);
        }
    });
}

/// The rows a [`CardRows`] rebuild appends, which count once it finishes.
#[must_use = "the appended rows count once the rebuild finishes"]
pub(crate) struct RowsRebuild<'a, R> {
    card_rows: &'a CardRows<R>,
    rows: Vec<R>,
}

impl<R: AsRef<gtk4::Widget>> RowsRebuild<'_, R> {
    /// Appends `widget`, such as a section's title, which the selection passes over.
    pub(crate) fn append(&mut self, widget: &impl IsA<gtk4::Widget>) {
        self.card_rows.list.append(widget);
    }

    /// Appends `row`, the next one the selection counts.
    pub(crate) fn append_row(&mut self, row: R) {
        self.card_rows.list.append(row.as_ref());
        self.rows.push(row);
    }

    /// Appends `place`, holding `row`, the next one the selection counts, such as an overlay that
    /// fades something out over it.
    pub(crate) fn append_row_within(&mut self, row: R, place: &impl IsA<gtk4::Widget>) {
        self.card_rows.list.append(place);
        self.rows.push(row);
    }

    /// Ends the rebuild of a card's `total` rows; past the appended ones, a line says how many
    /// more a search narrows to.
    pub(crate) fn finish(self, total: usize) {
        let hidden = total.saturating_sub(self.rows.len());
        if hidden > 0 {
            self.card_rows.list.append(
                &gtk4::Label::builder()
                    .label(format!("{hidden} more; type to narrow the list"))
                    .css_classes(["palette-more"])
                    .build(),
            );
        }
        self.card_rows.rows.replace(self.rows);
    }
}

/// A text field whose edits reach the card, while what the card writes into it does not.
pub(crate) struct GuardedText {
    text: gtk4::Text,
    edited: glib::SignalHandlerId,
}

impl GuardedText {
    /// Tells `edited` the field's text after each edit the user makes.
    pub(crate) fn new(text: gtk4::Text, edited: impl Fn(String) + 'static) -> Self {
        let edited = text.connect_changed(move |text| edited(text.text().into()));
        Self { text, edited }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Text {
        &self.text
    }

    /// Writes `value` unless the field holds it already, leaving the cursor at its end.
    pub(crate) fn write(&self, value: &str) {
        if self.text.text() == value {
            return;
        }
        self.text.block_signal(&self.edited);
        self.text.set_text(value);
        self.text.set_position(-1);
        self.text.unblock_signal(&self.edited);
    }
}

/// A card's footer: the keys that act and what each does, side by side from its start, which wrap
/// onto more lines on a card too narrow for them rather than widen it.
pub(crate) struct HintFooter {
    footer: gtk4::Box,
    hints: HintWrap,
    shown: RefCell<Vec<FooterHint>>,
}

impl HintFooter {
    /// A footer the card's stylesheet draws under `class`, `hint_spacing_px` between its hints.
    pub(crate) fn new(class: &str, hint_spacing_px: i32) -> Self {
        let hints = HintWrap::new(hint_spacing_px, HINT_LINE_SPACING_PX);
        hints.set_hexpand(true);
        let footer = gtk4::Box::builder().css_classes([class]).build();
        footer.append(&hints);
        Self {
            footer,
            hints,
            shown: RefCell::new(Vec::new()),
        }
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.footer
    }

    pub(crate) fn show(&self, hints: &[FooterHint]) {
        if *self.shown.borrow() == hints {
            return;
        }
        self.hints.remove_all();
        for hint in hints {
            let item = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(HINT_KEYS_SPACING_PX)
                .build();
            item.append(&keycap(hint.keys));
            item.append(&gtk4::Label::new(Some(&hint.label)));
            self.hints.append(&item);
        }
        self.shown.replace(hints.to_vec());
    }
}
