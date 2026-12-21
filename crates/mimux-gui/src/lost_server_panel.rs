//! The status panel over the content area while the window cannot reach its Mimux server or the
//! server refused it: a plug, the title naming which, the retry countdown while the window retries
//! on its own, what happens meanwhile, Retry now, Start server, Local shell in a window that offers
//! one, and the raw cause behind Details.
//!
//! The widget draws a [`LostServerView`] and forwards its buttons as [`LostServerCommand`]s.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk4::{glib, prelude::*};
use mimux_gui::window_shell::lost_server::{LostServerView, retry_countdown};

use crate::{
    motion::Motion,
    server_start::StartNotice,
    snapshot_area::SnapshotArea,
    widget_parts::{IconPen, icon_path, set_class, stroked_icon, stroked_icon_choosing},
};

const CARD_WIDTH: i32 = 500;
const CARD_MARGIN: i32 = 16;
const ICON_PX: i32 = 16;
const ICON_TILE_PX: i32 = 36;
const CHEVRON_PX: i32 = 12;
const CHEVRON_RIGHT: [(f32, f32); 3] = [(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)];
const CHEVRON_DOWN: [(f32, f32); 3] = [(3.5, 6.0), (8.0, 10.5), (12.5, 6.0)];
/// Redraws the countdown often enough that whole seconds change on time.
const COUNTDOWN_TICK: Duration = Duration::from_millis(250);

/// What the user asks of the panel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LostServerCommand {
    RetryNow,
    StartServer,
    OpenLocalShell,
}

/// The button the panel puts first and highlights.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LeadingAction {
    RetryNow,
    StartServer,
}

pub(crate) type LostServerHandler = Rc<dyn Fn(LostServerCommand)>;

/// Where the panel's Start server request stands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StartState {
    Idle,
    Starting,
    Ended(StartNotice),
}

pub(crate) struct LostServerPanel {
    layer: gtk4::Box,
    /// Fades the scrim while the card rises.
    motion: Motion,
    title: gtk4::Label,
    countdown: gtk4::Label,
    explanation: gtk4::Label,
    start: gtk4::Button,
    local_shell: gtk4::Button,
    notice: gtk4::Label,
    details_chevron: SnapshotArea,
    details_shown: Rc<Cell<bool>>,
    details: gtk4::Label,
    retry_at: Cell<Option<Instant>>,
    tick: RefCell<Option<glib::SourceId>>,
}

impl LostServerPanel {
    pub(crate) fn new(leading: LeadingAction, handler: LostServerHandler) -> Rc<Self> {
        let title = gtk4::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .css_classes(["lost-server-title"])
            .build();
        let countdown = gtk4::Label::builder()
            .css_classes(["lost-server-countdown"])
            .build();
        let explanation = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .css_classes(["lost-server-explanation"])
            .build();
        let actions = Actions::new(leading);
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["lost-server-notice"])
            .build();
        let details = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.0)
            .selectable(true)
            .visible(false)
            .css_classes(["lost-server-details"])
            .build();
        let card = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .css_classes(["lost-server-panel"])
            .build();
        for child in [
            head(&title, &countdown).upcast_ref::<gtk4::Widget>(),
            explanation.upcast_ref(),
            actions.row.upcast_ref(),
            notice.upcast_ref(),
            details.upcast_ref(),
        ] {
            card.append(child);
        }
        let (layer, motion) = layer(&card);
        let panel = Rc::new(Self {
            layer,
            motion,
            title,
            countdown,
            explanation,
            start: actions.start.clone(),
            local_shell: actions.local_shell.clone(),
            notice,
            details_chevron: actions.details_chevron.clone(),
            details_shown: Rc::clone(&actions.details_shown),
            details,
            retry_at: Cell::new(None),
            tick: RefCell::new(None),
        });
        let retry = Rc::clone(&handler);
        actions
            .retry
            .connect_clicked(move |_| retry(LostServerCommand::RetryNow));
        let local_shell = Rc::clone(&handler);
        actions
            .local_shell
            .connect_clicked(move |_| local_shell(LostServerCommand::OpenLocalShell));
        actions
            .start
            .connect_clicked(move |_| handler(LostServerCommand::StartServer));
        actions.details.connect_clicked(glib::clone!(
            #[weak]
            panel,
            move |_| panel.toggle_details()
        ));
        panel
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    /// Shows `view`, or hides the panel and forgets a finished start request without one.
    pub(crate) fn show(self: &Rc<Self>, view: Option<&LostServerView>) {
        let Some(view) = view else {
            if self.motion.is_open() {
                self.motion.close();
                self.show_start(&StartState::Idle);
            }
            self.retry_at.set(None);
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            return;
        };
        self.title.set_label(view.title);
        self.explanation.set_label(&view.explanation);
        self.local_shell.set_visible(view.local_shell);
        self.details.set_label(&view.cause);
        self.retry_at.set(view.retry_at);
        self.show_countdown();
        if self.tick.borrow().is_none() {
            let panel = Rc::downgrade(self);
            let tick = glib::timeout_add_local(COUNTDOWN_TICK, move || tick(&panel));
            self.tick.replace(Some(tick));
        }
        self.motion.open();
    }

    pub(crate) fn show_start(&self, state: &StartState) {
        let starting = *state == StartState::Starting;
        self.start.set_sensitive(!starting);
        self.start.set_label(if starting {
            "Starting…"
        } else {
            "Start server"
        });
        let StartState::Ended(notice) = state else {
            self.notice.set_visible(false);
            return;
        };
        let (text, failure) = match notice {
            StartNotice::Waiting(text) => (*text, false),
            StartNotice::Failure(text) => (text.as_str(), true),
        };
        self.notice.set_label(text);
        set_class(&self.notice, "failure", failure);
        self.notice.set_visible(true);
    }

    /// The countdown to the next attempt; blank while the window waits for Retry now.
    fn show_countdown(&self) {
        let text = self.retry_at.get().map_or_else(String::new, |retry_at| {
            retry_countdown(retry_at, Instant::now())
        });
        if self.countdown.label() != text {
            self.countdown.set_label(&text);
        }
    }

    fn toggle_details(&self) {
        let shown = !self.details.is_visible();
        self.details.set_visible(shown);
        self.details_shown.set(shown);
        self.details_chevron.queue_draw();
    }
}

/// Redraws the countdown until the panel is gone.
fn tick(panel: &Weak<LostServerPanel>) -> glib::ControlFlow {
    match panel.upgrade() {
        Some(panel) => {
            panel.show_countdown();
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    }
}

/// The scrim over the content area, centering `card` at most [`CARD_WIDTH`] wide, and its
/// motion.
fn layer(card: &gtk4::Box) -> (gtk4::Box, Motion) {
    let clamp = libadwaita::Clamp::builder()
        .maximum_size(CARD_WIDTH)
        .tightening_threshold(CARD_WIDTH)
        .child(card)
        .valign(gtk4::Align::Center)
        .hexpand(true)
        .margin_start(CARD_MARGIN)
        .margin_end(CARD_MARGIN)
        .build();
    let layer = gtk4::Box::builder()
        .hexpand(true)
        .vexpand(true)
        .css_classes(["lost-server"])
        .build();
    let motion = Motion::rising_within(&layer, &clamp);
    layer.append(motion.widget());
    (layer, motion)
}

/// The plug, the title, and the countdown.
fn head(title: &gtk4::Label, countdown: &gtk4::Label) -> gtk4::Box {
    let icon = stroked_icon(ICON_TILE_PX, ICON_PX, plug);
    icon.set_valign(gtk4::Align::Center);
    icon.add_css_class("lost-server-icon");
    let head = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(12)
        .build();
    head.append(&icon);
    head.append(title);
    head.append(countdown);
    head
}

/// Retry now and Start server, the leading one first, then Local shell, and the Details link at the
/// row's end.
struct Actions {
    row: gtk4::Box,
    retry: gtk4::Button,
    start: gtk4::Button,
    local_shell: gtk4::Button,
    details: gtk4::Button,
    details_chevron: SnapshotArea,
    details_shown: Rc<Cell<bool>>,
}

impl Actions {
    fn new(leading: LeadingAction) -> Self {
        let retry = button("Retry now", &["lost-server-button"]);
        let start = button("Start server", &["lost-server-button"]);
        let (first, second) = match leading {
            LeadingAction::RetryNow => (&retry, &start),
            LeadingAction::StartServer => (&start, &retry),
        };
        first.add_css_class("leading");
        let local_shell = button("Local shell", &["lost-server-button"]);
        local_shell.set_tooltip_text(Some(
            "Opens a shell on this computer, outside the Mimux server and the phone",
        ));
        local_shell.set_visible(false);
        let details_shown = Rc::new(Cell::new(false));
        let shown = Rc::clone(&details_shown);
        let chevron_down = icon_path(CHEVRON_PX, |pen| pen.polyline(&CHEVRON_DOWN));
        let chevron_right = icon_path(CHEVRON_PX, |pen| pen.polyline(&CHEVRON_RIGHT));
        let details_chevron = stroked_icon_choosing(CHEVRON_PX, CHEVRON_PX, move || {
            if shown.get() {
                chevron_down.clone()
            } else {
                chevron_right.clone()
            }
        });
        details_chevron.set_valign(gtk4::Align::Center);
        let disclosure = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        disclosure.append(&gtk4::Label::new(Some("Details")));
        disclosure.append(&details_chevron);
        let details = gtk4::Button::builder()
            .child(&disclosure)
            .focus_on_click(false)
            .hexpand(true)
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::Center)
            .tooltip_text("Show the error")
            .css_classes(["flat", "lost-server-disclosure"])
            .build();
        let row = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        row.append(first);
        row.append(second);
        row.append(&local_shell);
        row.append(&details);
        Self {
            row,
            retry,
            start,
            local_shell,
            details,
            details_chevron,
            details_shown,
        }
    }
}

/// Clicking it leaves the keyboard on the terminal, which keeps it once the panel hides.
fn button(label: &str, classes: &[&str]) -> gtk4::Button {
    gtk4::Button::builder()
        .label(label)
        .valign(gtk4::Align::Center)
        .focus_on_click(false)
        .css_classes(classes)
        .build()
}

/// A plug: its prongs, the body rounding into the cord, and the cord.
fn plug(pen: &IconPen) {
    pen.polyline(&[(5.5, 1.75), (5.5, 4.75)]);
    pen.polyline(&[(10.5, 1.75), (10.5, 4.75)]);
    pen.polyline(&[(3.5, 4.75), (12.5, 4.75), (12.5, 7.25)]);
    pen.quarter_arc((12.5, 11.75), (8.0, 11.75));
    pen.quarter_arc((3.5, 11.75), (3.5, 7.25));
    pen.close();
    pen.polyline(&[(8.0, 11.75), (8.0, 14.25)]);
}
