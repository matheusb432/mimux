//! The session window's Agents sidebar, after the MUX-0268, MUX-0325, and MUX-0330 picks (Live
//! rows, Numerals usage, Callout answers, Quiet motion): under the header and tab row, one list
//! of rows of one height. A row shows the agent's context ring around its maker's mark, with its
//! state as a dot on the ring; then its session, host letter, and time; its conversation's title
//! and linked task; and what it does now. Pinned sessions lead, above a rule. Clicking a row
//! opens its session; resting on a waiting row opens its answers beside it; right-clicking a row
//! offers to pin it. Claude and Codex usage sits at the foot as one line, with both windows and
//! their resets in a popover.
//!
//! The sidebar draws an [`AgentsPanelView`] and reports clicks as [`AgentsPanelCommand`]s. Rows
//! keep their widgets across views, keyed by agent, so a row's menu, its answers, and its ring's
//! sweep outlast the updates that move it. Rows fade and unfold in and out, and a row that moves to
//! or from the pinned rows fades in at its new place.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f64::consts::FRAC_PI_2,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::{
    agents::{
        AgentAskView, AgentRowView, AgentState, AgentTaskPopover, AgentTaskState, AgentsPanelView,
        usage::{UsageAccountState, UsageAccountView, UsageView, UsageWindowView},
    },
    host_monogram::HostMonograms,
};
use mimux_models::{
    HostSession,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentHarness, AgentKey, AgentTaskId, AgentTurnEnding,
    },
};

use crate::{
    agent_gauge::AgentGauge,
    file_actions,
    harness_icon::harness_icon,
    hover_card::HoverCard,
    motion,
    side_panel_view::SlotPanel,
    widget_parts::{HostMarker, MarkedMachine, set_class},
};

/// Narrow enough for a ring, a session's first letters, and its state; every line of text
/// shortens to fit, and the usage line cuts off its last accounts.
const PANEL_WIDTH_MIN_PX: i32 = 200;
const ROW_HEIGHT_PX: i32 = 76;
const ROW_GAUGE_PX: i32 = 36;
const ROW_GAUGE_STROKE_PX: f32 = 3.2;
const USAGE_MARK_PX: i32 = 12;
const USAGE_PERCENT_MID: u8 = 65;
const USAGE_PERCENT_HIGH: u8 = 85;
/// How long a row takes to unfold and fade in or out, and to fade in where a pin moved it.
const ROW_MOTION_DURATION: Duration = Duration::from_millis(220);
const USAGE_METER_WIDTH_MIN_PX: i32 = 50;
const METER_HEIGHT_PX: i32 = 4;
const METER_TROUGH_ALPHA: f64 = 0.1;
const TASK_BODY_HEIGHT_MAX_PX: i32 = 360;
const TASK_POPOVER_WIDTH_PX: i32 = 420;
const ASK_CARD_WIDTH_PX: i32 = 320;

/// What a click in the sidebar asks of the window.
#[derive(Clone, Debug)]
pub(crate) enum AgentsPanelCommand {
    Answer {
        key: AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    },
    Open(HostSession),
    ShowTask(AgentTaskId),
    CloseTask,
    TogglePin(HostSession),
}

pub(crate) type AgentsPanelHandler = Rc<dyn Fn(AgentsPanelCommand)>;

pub(crate) struct AgentsPanel {
    root: gtk4::Box,
    notice: gtk4::Label,
    list: gtk4::Box,
    /// Between the pinned rows and the others.
    pinned_rule: gtk4::Separator,
    empty: gtk4::Label,
    unreachable: gtk4::Box,
    rows: RefCell<HashMap<AgentKey, Rc<AgentRow>>>,
    /// The answers of the waiting row the pointer rests on, beside it over the terminal.
    ask: Rc<HoverCard<AgentKey>>,
    usage: UsageLine,
    task: TaskPopover,
    handler: AgentsPanelHandler,
    drawn: RefCell<Option<(AgentsPanelView, String)>>,
}

impl AgentsPanel {
    /// `card_layer` holds the sidebar and the terminal beside it, which the answers open over.
    pub(crate) fn new(handler: AgentsPanelHandler, card_layer: &gtk4::Overlay) -> Rc<Self> {
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-notice"])
            .build();
        let pinned_rule = gtk4::Separator::builder()
            .visible(false)
            .css_classes(["agents-pinned-rule"])
            .build();
        let empty = gtk4::Label::builder()
            .label("No agents are running")
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-empty"])
            .build();
        let list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agents-rows"])
            .build();
        list.append(&pinned_rule);
        let unreachable = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        column.append(&list);
        column.append(&empty);
        column.append(&unreachable);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&column)
            .build();
        let ask = HoverCard::new(card_layer, ASK_CARD_WIDTH_PX);
        let follow = Rc::downgrade(&ask);
        scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(ask) = follow.upgrade() {
                ask.repick();
            }
        });
        let usage = UsageLine::new();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(PANEL_WIDTH_MIN_PX)
            .css_classes(["agents-panel"])
            .build();
        root.append(&notice);
        root.append(&scroller);
        root.append(usage.widget());
        let task = TaskPopover::new(&root, handler.clone());
        Rc::new(Self {
            root,
            notice,
            list,
            pinned_rule,
            empty,
            unreachable,
            rows: RefCell::default(),
            ask,
            usage,
            task,
            handler,
            drawn: RefCell::new(None),
        })
    }

    /// Draws `view`; `local_host` names this machine.
    pub(crate) fn show(
        self: &Rc<Self>,
        view: &AgentsPanelView,
        local_host: &str,
        monograms: &HostMonograms,
    ) {
        self.task.show(view.task.as_ref());
        // The task popover redraws itself; its changes leave the rows it points into alone.
        let rows_view = AgentsPanelView {
            task: None,
            ..view.clone()
        };
        let unchanged = self
            .drawn
            .borrow()
            .as_ref()
            .is_some_and(|(drawn, host)| *drawn == rows_view && host == local_host);
        if unchanged {
            return;
        }
        self.notice
            .set_label(view.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(view.notice.is_some());
        self.usage.show(&view.usage);
        self.show_rows(view, local_host, monograms);
        self.empty.set_visible(view.total() == 0);
        while let Some(child) = self.unreachable.first_child() {
            self.unreachable.remove(&child);
        }
        for (host, reason) in &view.unreachable {
            self.unreachable.append(
                &gtk4::Label::builder()
                    .label(format!("{host} cannot report its agents: {reason}"))
                    .wrap(true)
                    .xalign(0.0)
                    .css_classes(["agents-unreachable"])
                    .build(),
            );
        }
        self.drawn.replace(Some((rows_view, local_host.to_owned())));
    }

    /// Updates each shown agent's row in place, adds and removes rows, and puts them in the
    /// view's order, the pinned ones above the rule. Rows come and go in motion once the sidebar
    /// has drawn.
    fn show_rows(
        self: &Rc<Self>,
        view: &AgentsPanelView,
        local_host: &str,
        monograms: &HostMonograms,
    ) {
        let animate = self.drawn.borrow().is_some();
        let mut rows = self.rows.borrow_mut();
        let shown: Vec<&AgentRowView> = view.pinned.iter().chain(&view.rows).collect();
        rows.retain(|key, row| {
            let keep = shown.iter().any(|shown| shown.key == *key);
            if !keep {
                self.ask.withdraw(key);
                row.leave(&self.list, animate);
            }
            keep
        });
        let mut previous: Option<gtk4::Widget> = None;
        for (index, row_view) in shown.iter().enumerate() {
            let mut arrived = false;
            let row = rows
                .entry(row_view.key.clone())
                .or_insert_with(|| {
                    arrived = true;
                    let row = AgentRow::new(&self.handler, Rc::downgrade(self));
                    self.list.append(row.widget());
                    row
                })
                .clone();
            let ask_changed = row
                .view
                .borrow()
                .as_ref()
                .is_none_or(|drawn| drawn.ask != row_view.ask);
            row.show(row_view, machine(row_view, local_host), monograms);
            self.offer_ask(&row);
            if ask_changed {
                self.ask.redraw(&row_view.key);
            }
            if arrived {
                row.arrive(animate);
            }
            self.list
                .reorder_child_after(row.widget(), previous.as_ref());
            previous = Some(row.widget().clone().upcast());
            if index + 1 == view.pinned.len() {
                self.list
                    .reorder_child_after(&self.pinned_rule, previous.as_ref());
                previous = Some(self.pinned_rule.clone().upcast());
            }
        }
        self.pinned_rule
            .set_visible(!view.pinned.is_empty() && !view.rows.is_empty());
        self.ask.repick();
    }

    /// Lets resting on `row` open its answers while it asks something and its menu is closed,
    /// since the menu takes the row's place for the pointer until it closes.
    fn offer_ask(&self, row: &Rc<AgentRow>) {
        let Some((key, asks)) = row
            .view
            .borrow()
            .as_ref()
            .map(|view| (view.key.clone(), view.ask.is_some()))
        else {
            return;
        };
        if asks && !row.menu.is_open() {
            let fill = ask_fill(
                Rc::downgrade(row),
                self.handler.clone(),
                Rc::downgrade(&self.ask),
            );
            self.ask.offer(key, &row.root, fill);
        } else {
            self.ask.withdraw(&key);
        }
    }

    /// Opens the task popover beside `anchor` and asks for the task.
    fn show_task(&self, anchor: &impl IsA<gtk4::Widget>, id: AgentTaskId) {
        self.task.point_to(anchor, &self.root);
        (self.handler)(AgentsPanelCommand::ShowTask(id));
    }
}

impl SlotPanel for AgentsPanel {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn closing(&self) {
        self.task.popover.popdown();
        self.ask.close_now();
        for row in self.rows.borrow().values() {
            row.close_popovers();
        }
    }
}

/// One agent's row, which keeps its widgets while the agent stays in the list.
struct AgentRow {
    /// Unfolds the row as it comes and folds it as it goes.
    revealer: gtk4::Revealer,
    root: gtk4::Box,
    gauge: AgentGauge,
    state: gtk4::Box,
    session: gtk4::Label,
    host: HostMarker,
    pin: gtk4::Image,
    elapsed: gtk4::Label,
    headline: gtk4::Label,
    title: gtk4::Label,
    task: gtk4::Button,
    activity: gtk4::Label,
    view: RefCell<Option<AgentRowView>>,
    menu: RowMenu,
    /// Ends the fade a pin's move started.
    settling: Cell<Option<glib::SourceId>>,
}

impl AgentRow {
    fn new(handler: &AgentsPanelHandler, panel: Weak<AgentsPanel>) -> Rc<Self> {
        let gauge = AgentGauge::new(ROW_GAUGE_PX, ROW_GAUGE_STROKE_PX);
        let state = gtk4::Box::builder()
            .halign(gtk4::Align::End)
            .valign(gtk4::Align::End)
            .css_classes(["agent-state"])
            .build();
        let avatar = gtk4::Overlay::builder()
            .child(&gauge)
            .valign(gtk4::Align::Center)
            .build();
        avatar.add_overlay(&state);
        let session = line_label("agent-session");
        // Keeps the session's first letters when the sidebar narrows, before the time.
        session.set_width_chars(3);
        let host = HostMarker::monogram();
        let pin = gtk4::Image::builder()
            .icon_name("view-pin-symbolic")
            .pixel_size(12)
            .visible(false)
            .css_classes(["agent-pin"])
            .build();
        let elapsed = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agent-elapsed"])
            .build();
        let headline = gtk4::Label::builder()
            .visible(false)
            .css_classes(["agent-headline"])
            .build();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        top.append(&session);
        top.append(host.widget());
        top.append(&gtk4::Box::builder().hexpand(true).build());
        top.append(&pin);
        top.append(&elapsed);
        top.append(&headline);
        let title = line_label("agent-title");
        title.set_hexpand(true);
        let task = gtk4::Button::builder()
            .visible(false)
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "agent-task-tag"])
            .build();
        let bottom = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        bottom.append(&title);
        bottom.append(&task);
        let activity = line_label("agent-activity");
        let lines = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .valign(gtk4::Align::Center)
            .hexpand(true)
            .spacing(4)
            .build();
        lines.append(&top);
        lines.append(&bottom);
        lines.append(&activity);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .height_request(ROW_HEIGHT_PX)
            .css_classes(["agent-row"])
            .build();
        root.append(&avatar);
        root.append(&lines);
        root.set_cursor_from_name(Some("pointer"));
        let revealer = gtk4::Revealer::builder()
            .child(&root)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(ROW_MOTION_DURATION))
            .build();
        let menu = RowMenu::new(&root, handler.clone());
        let row = Rc::new(Self {
            revealer,
            root,
            gauge,
            state,
            session,
            host,
            pin,
            elapsed,
            headline,
            title,
            task,
            activity,
            view: RefCell::default(),
            menu,
            settling: Cell::default(),
        });
        row.connect(handler, panel);
        row
    }

    fn widget(&self) -> &gtk4::Revealer {
        &self.revealer
    }

    /// Unfolds and fades the new row in, or shows it at once.
    fn arrive(&self, animate: bool) {
        if !animate {
            self.revealer.set_transition_duration(0);
            self.revealer.set_reveal_child(true);
            self.revealer
                .set_transition_duration(duration_ms(ROW_MOTION_DURATION));
            return;
        }
        self.root.add_css_class("hidden");
        self.revealer.set_reveal_child(true);
        let root = self.root.downgrade();
        motion::after_frames(self.root.upcast_ref(), 0, move || {
            if let Some(root) = root.upgrade() {
                root.remove_css_class("hidden");
            }
        });
    }

    /// Fades and folds the row out of `list`, then removes it.
    fn leave(&self, list: &gtk4::Box, animate: bool) {
        self.close_popovers();
        if !animate || !self.root.settings().is_gtk_enable_animations() {
            list.remove(&self.revealer);
            return;
        }
        self.root.add_css_class("hidden");
        self.revealer.set_reveal_child(false);
        let list = list.downgrade();
        self.revealer
            .connect_child_revealed_notify(move |revealer| {
                if !revealer.is_child_revealed()
                    && let Some(list) = list.upgrade()
                    && revealer.parent().as_ref() == Some(list.upcast_ref())
                {
                    list.remove(revealer);
                }
            });
    }

    /// Fades the row in at the place a pin moved it to.
    fn settle(&self) {
        if let Some(source) = self.settling.take() {
            source.remove();
        }
        self.root.remove_css_class("moved");
        self.root.add_css_class("moved");
        let root = self.root.downgrade();
        self.settling.set(Some(glib::timeout_add_local_once(
            ROW_MOTION_DURATION,
            move || {
                if let Some(root) = root.upgrade() {
                    root.remove_css_class("moved");
                }
            },
        )));
    }

    fn connect(self: &Rc<Self>, handler: &AgentsPanelHandler, panel: Weak<AgentsPanel>) {
        let open = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .build();
        let row = Rc::downgrade(self);
        let open_handler = handler.clone();
        open.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            if let Some(session) = row.upgrade().and_then(|row| row.session()) {
                open_handler(AgentsPanelCommand::Open(session));
            }
        });
        self.root.add_controller(open);
        let context = gtk4::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let row = Rc::downgrade(self);
        let menu_panel = panel.clone();
        context.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let Some(row) = row.upgrade() else {
                return;
            };
            if let Some(view) = row.view.borrow().as_ref() {
                row.menu.open(view, x, y, menu_panel.clone());
            }
            if let Some(panel) = menu_panel.upgrade() {
                panel.offer_ask(&row);
            }
        });
        self.root.add_controller(context);
        let row = Rc::downgrade(self);
        let closed_panel = panel.clone();
        self.menu.popover.connect_closed(move |_| {
            if let (Some(row), Some(panel)) = (row.upgrade(), closed_panel.upgrade()) {
                panel.offer_ask(&row);
            }
        });
        let row = Rc::downgrade(self);
        self.task.connect_clicked(move |button| {
            if let (Some(row), Some(panel)) = (row.upgrade(), panel.upgrade())
                && let Some(task) = row
                    .view
                    .borrow()
                    .as_ref()
                    .and_then(|view| view.task.clone())
            {
                panel.show_task(button, task.id);
            }
        });
    }

    fn session(&self) -> Option<HostSession> {
        self.view.borrow().as_ref().map(|view| view.session.clone())
    }

    /// Draws `view`. A waiting row's answers say what it asks, so none of its parts shows a
    /// tooltip, which would open over the row as the answers open beside it.
    fn show(&self, view: &AgentRowView, machine: MarkedMachine<'_>, monograms: &HostMonograms) {
        let tooltips = view.ask.is_none();
        let class = state_class(view.state);
        for state in ["working", "waiting", "done", "errored"] {
            set_class(&self.root, state, state == class);
            set_class(&self.state, state, state == class);
        }
        set_class(
            &self.state,
            "stopped",
            view.state == AgentState::Done(Some(AgentTurnEnding::Aborted)),
        );
        self.state
            .set_tooltip_text(tooltips.then_some(state_description(view.state)));
        self.gauge.show(view.harness, view.context_percent);
        let harness = crate::harness_icon::harness_name(view.harness);
        self.gauge.set_tooltip_text(
            tooltips
                .then(|| match view.context_percent {
                    Some(percent) => format!("{harness}: {percent}% of the context used"),
                    None => harness.to_owned(),
                })
                .as_deref(),
        );
        self.session.set_label(view.session.name().as_ref());
        self.host.show(machine, monograms);
        if !tooltips {
            self.host.widget().set_tooltip_text(None);
        }
        self.pin.set_visible(view.pinned);
        self.pin.set_tooltip_text(tooltips.then_some("Pinned"));
        self.elapsed.set_label(&view.elapsed);
        let headline = view.ask.as_ref().map(|ask| ask.headline);
        self.headline.set_label(headline.unwrap_or_default());
        self.headline.set_visible(headline.is_some());
        self.elapsed.set_visible(headline.is_none());
        self.title.set_label(&view.title);
        self.title
            .set_tooltip_text(tooltips.then_some(view.title.as_str()));
        match &view.task {
            Some(task) => {
                self.task.set_label(task.id.as_ref());
                self.task.set_tooltip_text(
                    tooltips
                        .then(|| match &task.title {
                            Some(title) => format!("{} {title}", task.id),
                            None => task.id.to_string(),
                        })
                        .as_deref(),
                );
                self.task.set_visible(true);
            }
            None => self.task.set_visible(false),
        }
        self.activity.set_label(&view.activity);
        self.activity
            .set_tooltip_text(tooltips.then_some(view.activity.as_str()));
        let moved = self
            .view
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.pinned != view.pinned);
        if moved {
            self.settle();
        }
        self.view.replace(Some(view.clone()));
    }

    fn close_popovers(&self) {
        self.menu.popover.popdown();
    }
}

impl Drop for AgentRow {
    fn drop(&mut self) {
        if let Some(source) = self.settling.take() {
            source.remove();
        }
        self.menu.popover.unparent();
    }
}

/// One of a row's lines of text, cut short with an ellipsis where the sidebar ends.
fn line_label(class: &str) -> gtk4::Label {
    gtk4::Label::builder()
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .xalign(0.0)
        .css_classes([class])
        .build()
}

fn duration_ms(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

/// Draws the answers of the agent `row` shows, while it asks something; `card` closes once the
/// owner opens the session to answer there.
fn ask_fill(
    row: Weak<AgentRow>,
    handler: AgentsPanelHandler,
    card: Weak<HoverCard<AgentKey>>,
) -> impl Fn(&gtk4::Box) {
    move |content| {
        content.set_spacing(10);
        content.add_css_class("agent-ask");
        if let Some(row) = row.upgrade()
            && let Some(view) = row.view.borrow().as_ref()
            && let Some(ask) = &view.ask
        {
            draw_ask(content, view, ask, &handler, &card);
        }
    }
}

/// Draws a waiting or failed agent's question and answers into `content`.
fn draw_ask(
    content: &gtk4::Box,
    row: &AgentRowView,
    ask: &AgentAskView,
    handler: &AgentsPanelHandler,
    card: &Weak<HoverCard<AgentKey>>,
) {
    let heading = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .build();
    let headline = gtk4::Label::builder()
        .label(ask.headline)
        .css_classes(["agent-headline", state_class(row.state)])
        .build();
    heading.append(&headline);
    heading.append(
        &gtk4::Label::builder()
            .label(row.session.name().as_ref())
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agent-ask-session"])
            .build(),
    );
    content.append(&heading);
    if !ask.detail.is_empty() {
        let detail = gtk4::Label::builder()
            .label(&ask.detail)
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.0)
            .selectable(true)
            .css_classes(["agent-detail"])
            .build();
        set_class(&detail, "command", ask.detail_is_command);
        content.append(&detail);
    }
    if let Some(notice) = &ask.notice {
        content.append(
            &gtk4::Label::builder()
                .label(notice)
                .wrap(true)
                .xalign(0.0)
                .css_classes(["agent-notice"])
                .build(),
        );
    }
    append_answers(content, row, ask, handler, card);
}

fn append_answers(
    content: &gtk4::Box,
    row: &AgentRowView,
    ask: &AgentAskView,
    handler: &AgentsPanelHandler,
    card: &Weak<HoverCard<AgentKey>>,
) {
    // A question's options read as sentences, so they stack and wrap; short answers such as
    // Allow once share a line with Open.
    let stacked = ask
        .answers
        .iter()
        .any(|choice| matches!(choice.answer, AgentAnswer::Option(_)));
    let buttons = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(6)
        .build();
    let choices = if stacked {
        gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .build()
    } else {
        buttons.clone()
    };
    for choice in &ask.answers {
        let label = gtk4::Label::builder()
            .label(&choice.label)
            .wrap(stacked)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(if stacked { 0.0 } else { 0.5 })
            .build();
        let button = gtk4::Button::builder()
            .child(&label)
            .sensitive(!ask.answering)
            .build();
        set_class(&button, "suggested-action", choice.suggested);
        let command = AgentsPanelCommand::Answer {
            key: row.key.clone(),
            revision: row.revision,
            answer: choice.answer.clone(),
        };
        let handler = handler.clone();
        button.connect_clicked(move |_| handler(command.clone()));
        choices.append(&button);
    }
    if stacked {
        content.append(&choices);
    }
    let open = gtk4::Button::builder()
        .label(if ask.open_to_answer {
            "Open to answer"
        } else {
            "Open session"
        })
        .hexpand(true)
        .halign(gtk4::Align::End)
        .css_classes(if ask.open_to_answer {
            &["suggested-action"][..]
        } else {
            &["flat"][..]
        })
        .build();
    let handler = handler.clone();
    let session = row.session.clone();
    let card = card.clone();
    open.connect_clicked(move |_| {
        if let Some(card) = card.upgrade() {
            card.close_now();
        }
        handler(AgentsPanelCommand::Open(session.clone()));
    });
    buttons.append(&open);
    content.append(&buttons);
}

/// The menu a right click on a row opens: pin or unpin its session, open it, and show its task.
struct RowMenu {
    popover: gtk4::Popover,
    items: gtk4::Box,
    handler: AgentsPanelHandler,
}

impl RowMenu {
    fn new(parent: &gtk4::Box, handler: AgentsPanelHandler) -> Self {
        let items = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agent-menu"])
            .build();
        let popover = gtk4::Popover::builder()
            .child(&items)
            .position(gtk4::PositionType::Bottom)
            .has_arrow(false)
            .halign(gtk4::Align::Start)
            .css_classes(["menu", "agent-menu-popover"])
            .build();
        motion::animate_popover(&popover);
        popover.set_parent(parent);
        Self {
            popover,
            items,
            handler,
        }
    }

    fn is_open(&self) -> bool {
        self.popover.is_visible()
    }

    /// Opens at `(x, y)` in the row with the choices `view` offers.
    fn open(&self, view: &AgentRowView, x: f64, y: f64, panel: Weak<AgentsPanel>) {
        while let Some(child) = self.items.first_child() {
            self.items.remove(&child);
        }
        let session = view.session.clone();
        self.item(
            "view-pin-symbolic",
            if view.pinned { "Unpin" } else { "Pin to top" },
            AgentsPanelCommand::TogglePin(session.clone()),
        );
        self.item(
            "go-next-symbolic",
            "Open session",
            AgentsPanelCommand::Open(session),
        );
        if let Some(task) = &view.task {
            let button = menu_item("x-office-document-symbolic", &format!("Show {}", task.id));
            let popover = self.popover.downgrade();
            let id = task.id.clone();
            button.connect_clicked(move |_| show_menu_task(&popover, &panel, &id));
            self.items.append(&button);
        }
        // Truncating to whole pixels is how GTK rounds pointer positions.
        #[allow(clippy::cast_possible_truncation)]
        self.popover
            .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        self.popover.popup();
    }

    fn item(&self, icon: &str, label: &str, command: AgentsPanelCommand) {
        let button = menu_item(icon, label);
        let handler = self.handler.clone();
        let popover = self.popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            handler(command.clone());
        });
        self.items.append(&button);
    }
}

/// Closes the row menu `popover` and shows the task `id` beside its row.
fn show_menu_task(
    popover: &glib::WeakRef<gtk4::Popover>,
    panel: &Weak<AgentsPanel>,
    id: &AgentTaskId,
) {
    let Some(popover) = popover.upgrade() else {
        return;
    };
    popover.popdown();
    if let (Some(panel), Some(row)) = (panel.upgrade(), popover.parent()) {
        panel.show_task(&row, id.clone());
    }
}

fn menu_item(icon: &str, label: &str) -> gtk4::Button {
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .build();
    content.append(&gtk4::Image::from_icon_name(icon));
    content.append(&gtk4::Label::builder().label(label).xalign(0.0).build());
    gtk4::Button::builder()
        .child(&content)
        .css_classes(["flat", "agent-menu-item"])
        .build()
}

/// The sidebar's foot: each account's fuller window on one line, and a button that opens both
/// windows and their resets beside the sidebar.
struct UsageLine {
    root: gtk4::Box,
    accounts: gtk4::Box,
    /// Updated in place, so a refresh keeps the tooltip under the pointer.
    items: RefCell<Vec<UsageItem>>,
    details: gtk4::Box,
    shown: RefCell<Option<UsageView>>,
}

impl UsageLine {
    fn new() -> Self {
        let accounts = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .build();
        // Cuts the line off where a narrow sidebar ends, rather than widening the sidebar or
        // wrapping; the wheel never scrolls it.
        let clip = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_width(true)
            .hexpand(true)
            .child(&accounts)
            .build();
        let still = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
        still.set_propagation_phase(gtk4::PropagationPhase::Capture);
        still.connect_scroll(|_, _, _| glib::Propagation::Stop);
        clip.add_controller(still);
        let details = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["usage-details"])
            .build();
        let popover = gtk4::Popover::builder()
            .child(&details)
            .position(gtk4::PositionType::Right)
            .build();
        motion::animate_popover(&popover);
        let button = gtk4::MenuButton::builder()
            .icon_name("power-profile-performance-symbolic")
            .tooltip_text("Usage windows and resets")
            .popover(&popover)
            .valign(gtk4::Align::Center)
            .css_classes(["flat", "usage-details-button"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .visible(false)
            .css_classes(["usage"])
            .build();
        root.append(&clip);
        root.append(&button);
        Self {
            root,
            accounts,
            items: RefCell::default(),
            details,
            shown: RefCell::default(),
        }
    }

    const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn show(&self, usage: &UsageView) {
        if self.shown.borrow().as_ref() == Some(usage) {
            return;
        }
        self.root.set_visible(!usage.accounts.is_empty());
        let mut items = self.items.borrow_mut();
        let same_accounts = items.len() == usage.accounts.len()
            && items
                .iter()
                .zip(&usage.accounts)
                .all(|(item, account)| item.harness == account.harness);
        if !same_accounts {
            while let Some(child) = self.accounts.first_child() {
                self.accounts.remove(&child);
            }
            *items = usage
                .accounts
                .iter()
                .map(|account| UsageItem::new(account.harness))
                .collect();
            for item in items.iter() {
                self.accounts.append(&item.root);
            }
        }
        for (item, account) in items.iter().zip(&usage.accounts) {
            item.show(account);
        }
        while let Some(child) = self.details.first_child() {
            self.details.remove(&child);
        }
        self.details.append(&usage_rows(&usage.accounts));
        self.shown.replace(Some(usage.clone()));
    }
}

/// The machine the agent runs on.
fn machine<'a>(row: &'a AgentRowView, local_host: &'a str) -> MarkedMachine<'a> {
    match row.session.host() {
        Some(host) => MarkedMachine::Remote {
            host: host.as_ref(),
            offline: false,
        },
        None => MarkedMachine::Local(local_host),
    }
}

/// An account on the usage line: its maker's mark, its name, or a lone account's window, and
/// that window's share in its usage color.
struct UsageItem {
    root: gtk4::Box,
    harness: AgentHarness,
    name: gtk4::Label,
    /// A dot while the account has no usage to show.
    problem: gtk4::Box,
    /// The share, or an ellipsis while the first sample is on its way.
    share: gtk4::Label,
}

impl UsageItem {
    fn new(harness: AgentHarness) -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .css_classes(["usage-item"])
            .build();
        let name = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["usage-name"])
            .build();
        let problem = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["usage-problem"])
            .build();
        let share = gtk4::Label::new(None);
        root.append(&harness_icon(harness, USAGE_MARK_PX));
        root.append(&name);
        root.append(&problem);
        root.append(&share);
        Self {
            root,
            harness,
            name,
            problem,
            share,
        }
    }

    fn show(&self, account: &UsageAccountView) {
        let (name, share, tooltip) = match &account.usage {
            UsageAccountState::Unavailable(reason) => (None, None, (*reason).to_owned()),
            UsageAccountState::Pending => (
                None,
                Some(("…".to_owned(), "usage-reset")),
                "Waiting for this account's usage".to_owned(),
            ),
            UsageAccountState::Sampled {
                fuller,
                five_hour,
                seven_day,
            } => {
                let windows: Vec<String> = [("5 hours", five_hour), ("Week", seven_day)]
                    .into_iter()
                    .filter_map(|(kind, window)| Some(window_summary(kind, window.as_ref()?)))
                    .collect();
                (
                    fuller.as_ref().map(|window| window.kind),
                    fuller.as_ref().map(|window| {
                        (format!("{}%", window.percent), usage_class(window.percent))
                    }),
                    windows.join("\n"),
                )
            }
        };
        self.name
            .set_label(account.name.as_deref().or(name).unwrap_or("Usage"));
        self.problem
            .set_visible(matches!(account.usage, UsageAccountState::Unavailable(_)));
        match share {
            Some((text, class)) => {
                self.share.set_label(&text);
                self.share.set_css_classes(&["usage-percent", class]);
                self.share.set_visible(true);
            }
            None => self.share.set_visible(false),
        }
        self.root.set_tooltip_text(Some(&tooltip));
    }
}

/// Such as `5 hours: 64%, resets in 1h 52m`.
fn window_summary(kind: &str, window: &UsageWindowView) -> String {
    match &window.resets_in {
        Some(resets_in) => format!("{kind}: {}%, resets in {resets_in}", window.percent),
        None => format!("{kind}: {}%", window.percent),
    }
}

const fn usage_class(percent: u8) -> &'static str {
    if percent >= USAGE_PERCENT_HIGH {
        "usage-high"
    } else if percent >= USAGE_PERCENT_MID {
        "usage-mid"
    } else {
        "usage-low"
    }
}

/// A row per account under a 5 hours and a Week column, each cell a meter, the share, and when
/// the window resets.
fn usage_rows(accounts: &[UsageAccountView]) -> gtk4::Grid {
    let grid = gtk4::Grid::builder()
        .column_spacing(14)
        .row_spacing(8)
        .css_classes(["usage-rows"])
        .build();
    let label = |text: &str, class: &'static str| {
        gtk4::Label::builder()
            .label(text)
            .xalign(0.0)
            .css_classes([class])
            .build()
    };
    grid.attach(&label("5 hours", "usage-heading"), 1, 0, 1, 1);
    grid.attach(&label("Week", "usage-heading"), 2, 0, 1, 1);
    for (row, account) in (1..).zip(accounts) {
        let name = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .valign(gtk4::Align::Start)
            .build();
        name.append(&harness_icon(account.harness, USAGE_MARK_PX));
        if let Some(account_name) = &account.name {
            name.append(&label(account_name, "usage-name"));
        }
        grid.attach(&name, 0, row, 1, 1);
        match &account.usage {
            UsageAccountState::Sampled {
                five_hour,
                seven_day,
                ..
            } => {
                for (column, window) in [(1, five_hour), (2, seven_day)] {
                    let cell: gtk4::Widget = match window {
                        Some(window) => usage_cell(window).upcast(),
                        None => label("No limit", "usage-reset").upcast(),
                    };
                    grid.attach(&cell, column, row, 1, 1);
                }
            }
            UsageAccountState::Pending => {
                grid.attach(&label("Waiting for usage", "usage-reason"), 1, row, 2, 1);
            }
            UsageAccountState::Unavailable(reason) => {
                let reason_line = gtk4::Box::builder()
                    .orientation(gtk4::Orientation::Horizontal)
                    .spacing(6)
                    .build();
                reason_line.append(
                    &gtk4::Box::builder()
                        .valign(gtk4::Align::Center)
                        .css_classes(["usage-problem"])
                        .build(),
                );
                let reason = label(reason, "usage-reason");
                reason.set_wrap(true);
                reason_line.append(&reason);
                grid.attach(&reason_line, 1, row, 2, 1);
            }
        }
    }
    grid
}

fn usage_cell(window: &UsageWindowView) -> gtk4::Box {
    let cell = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .build();
    let top = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(7)
        .build();
    let meter = usage_meter(window);
    meter.set_hexpand(true);
    top.append(&meter);
    top.append(
        &gtk4::Label::builder()
            .label(format!("{}%", window.percent))
            .css_classes(["usage-percent"])
            .build(),
    );
    cell.append(&top);
    if let Some(resets_in) = &window.resets_in {
        cell.append(
            &gtk4::Label::builder()
                .label(format!("resets in {resets_in}"))
                .xalign(0.0)
                .css_classes(["usage-reset"])
                .build(),
        );
    }
    cell
}

/// A rounded bar filled to the window's share in its usage color.
fn usage_meter(window: &UsageWindowView) -> gtk4::DrawingArea {
    let meter = gtk4::DrawingArea::builder()
        .content_width(USAGE_METER_WIDTH_MIN_PX)
        .content_height(METER_HEIGHT_PX)
        .valign(gtk4::Align::Center)
        .css_classes(["usage-meter", usage_class(window.percent)])
        .build();
    let share = f64::from(window.percent.min(100)) / 100.0;
    meter.set_draw_func(move |area, context, width, height| {
        let (width, height) = (f64::from(width), f64::from(height));
        let color = area.color();
        context.set_source_rgba(1.0, 1.0, 1.0, METER_TROUGH_ALPHA);
        rounded_bar(context, width, height);
        report_draw(context.fill());
        if share > 0.0 {
            context.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                f64::from(color.alpha()),
            );
            rounded_bar(context, (width * share).max(height), height);
            report_draw(context.fill());
        }
    });
    meter
}

fn rounded_bar(context: &gtk4::cairo::Context, width: f64, height: f64) {
    let radius = height / 2.0;
    context.new_sub_path();
    context.arc(width - radius, radius, radius, -FRAC_PI_2, FRAC_PI_2);
    context.arc(radius, radius, radius, FRAC_PI_2, 3.0 * FRAC_PI_2);
    context.close_path();
}

fn report_draw(result: Result<(), gtk4::cairo::Error>) {
    if let Err(error) = result {
        eprintln!("drawing the Agents sidebar: {error}");
    }
}

const fn state_class(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Done(_) => "done",
        AgentState::Errored => "errored",
    }
}

const fn state_description(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "Working",
        AgentState::Waiting => "Waiting for you",
        AgentState::Done(Some(AgentTurnEnding::Aborted)) => "Stopped",
        AgentState::Done(_) => "Finished its turn",
        AgentState::Errored => "Failed",
    }
}

/// The popover that shows a linked task's status and body, with an action that opens its file.
struct TaskPopover {
    popover: gtk4::Popover,
    title: gtk4::Label,
    status: gtk4::Label,
    body: gtk4::Label,
    open_file: gtk4::Button,
    path: Rc<RefCell<Option<std::path::PathBuf>>>,
}

impl TaskPopover {
    fn new(parent: &gtk4::Box, handler: AgentsPanelHandler) -> Self {
        let title = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .css_classes(["agent-task-title"])
            .build();
        let status = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["agent-task-status"])
            .build();
        let body = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.0)
            .yalign(0.0)
            .selectable(true)
            .css_classes(["agent-task-body"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(TASK_BODY_HEIGHT_MAX_PX)
            .child(&body)
            .build();
        let open_file = gtk4::Button::builder()
            .label("Open file")
            .halign(gtk4::Align::End)
            .build();
        let content = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .width_request(TASK_POPOVER_WIDTH_PX)
            .css_classes(["agent-task-popover"])
            .build();
        content.append(&title);
        content.append(&status);
        content.append(&scroller);
        content.append(&open_file);
        let popover = gtk4::Popover::builder()
            .child(&content)
            .position(gtk4::PositionType::Right)
            .build();
        motion::animate_popover(&popover);
        popover.set_parent(parent);
        parent.connect_destroy(glib::clone!(
            #[weak]
            popover,
            move |_| popover.unparent()
        ));
        popover.connect_closed(move |_| handler(AgentsPanelCommand::CloseTask));
        let path: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::default();
        open_file.connect_clicked(glib::clone!(
            #[strong]
            path,
            move |button| {
                if let Some(path) = path.borrow().as_ref() {
                    file_actions::open_in_app(button, path);
                }
            }
        ));
        Self {
            popover,
            title,
            status,
            body,
            open_file,
            path,
        }
    }

    /// Opens the popover beside `anchor`, a widget inside `parent`.
    fn point_to(&self, anchor: &impl IsA<gtk4::Widget>, parent: &gtk4::Box) {
        if let Some(bounds) = anchor.compute_bounds(parent) {
            // Truncating to whole pixels is how GTK rounds widget positions.
            #[allow(clippy::cast_possible_truncation)]
            let rectangle = gdk::Rectangle::new(
                bounds.x() as i32,
                bounds.y() as i32,
                bounds.width() as i32,
                bounds.height() as i32,
            );
            self.popover.set_pointing_to(Some(&rectangle));
        }
        self.popover.popup();
    }

    fn show(&self, task: Option<&AgentTaskPopover>) {
        let Some(task) = task else {
            self.path.replace(None);
            return;
        };
        match &task.state {
            AgentTaskState::Loading => {
                self.title.set_label(task.id.as_ref());
                self.status.set_label("Loading…");
                self.body.set_label("");
                self.path.replace(None);
            }
            AgentTaskState::Loaded(details) => {
                self.title
                    .set_label(&format!("{} {}", task.id, details.title));
                self.status.set_label(&details.status);
                self.body.set_label(&details.body);
                self.path.replace(Some(details.path.clone()));
            }
            AgentTaskState::Failed(message) => {
                self.title.set_label(task.id.as_ref());
                self.status.set_label(message);
                self.body.set_label("");
                self.path.replace(None);
            }
        }
        self.open_file.set_sensitive(self.path.borrow().is_some());
    }
}
