//! The session window's Agents sidebar, after the MUX-0340 Lamp pick. A lit shelf opens at the top
//! only while agents need the owner, each showing its session, what it asks, and its answers. Below
//! it, working agents show their project's icon, session, time, and title, and resting the pointer
//! on one unfolds what it does now, its task, and its context use. Done agents fold to one line.
//! Claude and Codex usage sits at the foot, with both windows and their resets in a popover.
//!
//! Clicking a row anywhere but a button opens its session, so no row has an Open button.
//! Right-clicking a row offers to pin it. The shelf also lists the apps' items that wait for the
//! owner, whose rows ask their app to show them.
//!
//! The sidebar draws an [`AgentsPanelView`] and reports clicks as [`AgentsPanelCommand`]s. Rows
//! keep their widgets across views, keyed by agent, so a row's menu and tooltip outlast the updates
//! that move it. A row that changes zone fades in at its new place while the rows around it glide
//! to close its old one and open the new.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f64::consts::FRAC_PI_2,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};
use libadwaita::prelude::*;
use mimux_gui::window_shell::agents::{
    AgentAskView, AgentRowView, AgentState, AgentTaskPopover, AgentTaskState, AgentsPanelView,
    app_items::{AppItemKey, NeedsYouRow},
    usage::{UsageAccountState, UsageAccountView, UsageView, UsageWindowView},
};
use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentAnswer, AgentHarness, AgentKey, AgentTaskId},
    apps::AppLink,
};

use self::app_item_row::{AppItemRow, AppMarks};
use crate::{
    file_actions, harness_icon::harness_icon, motion, once_timer::OnceTimer,
    project_icon::ProjectIconImage, side_panel_view::SlotPanel, widget_parts::set_class,
};

mod app_item_row;

/// Narrow enough for an icon, a session's first letters, and its time; every line of text shortens
/// to fit.
pub(crate) const PANEL_WIDTH_MIN_PX: i32 = 200;
const PROJECT_ICON_PX: i32 = 15;
const MAKER_MARK_PX: i32 = 12;
const USAGE_MARK_PX: i32 = 12;
const USAGE_COLUMNS: usize = 2;
const USAGE_PERCENT_MID: u8 = 65;
const USAGE_PERCENT_HIGH: u8 = 85;
/// How long a row or the shelf takes to unfold and fade in or out.
const ROW_MOTION_DURATION: Duration = Duration::from_millis(220);
/// How long the pointer rests on a row before its details unfold, so passing over it moves nothing.
const DETAILS_REST_DURATION: Duration = Duration::from_millis(300);
const DETAILS_MOTION_DURATION: Duration = Duration::from_millis(140);
/// How long the shelf stays brightened as it opens.
const SHELF_LIT_DURATION: Duration = Duration::from_millis(700);
const USAGE_METER_WIDTH_MIN_PX: i32 = 50;
const METER_HEIGHT_PX: i32 = 3;
const METER_TROUGH_ALPHA: f64 = 0.09;
const TASK_BODY_HEIGHT_MAX_PX: i32 = 360;
const TASK_POPOVER_WIDTH_PX: i32 = 420;
const ANSWERS_POPOVER_WIDTH_PX: i32 = 320;
/// Marks the space a row left behind, which the rows' order ignores while it closes.
const ROW_GAP_CLASS: &str = "agent-row-gap";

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
    /// Asks the item's app to show it in the app's own window.
    Reveal {
        item: AppItemKey,
        link: AppLink,
    },
}

pub(crate) type AgentsPanelHandler = Rc<dyn Fn(AgentsPanelCommand)>;

pub(crate) struct AgentsPanel {
    root: gtk4::Box,
    notice: gtk4::Label,
    shelf: Shelf,
    /// Says nothing needs the owner, where the shelf would open.
    rest: gtk4::Label,
    working: Zone,
    done: Zone,
    empty: gtk4::Label,
    unreachable: gtk4::Box,
    rows: RefCell<HashMap<AgentKey, Rc<AgentRow>>>,
    items: RefCell<HashMap<AppItemKey, Rc<AppItemRow>>>,
    marks: AppMarks,
    details: DetailsHover,
    usage: UsageLine,
    task: TaskPopover,
    handler: AgentsPanelHandler,
    drawn: RefCell<Option<AgentsPanelView>>,
}

impl AgentsPanel {
    pub(crate) fn new(handler: AgentsPanelHandler) -> Rc<Self> {
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-notice"])
            .build();
        let shelf = Shelf::new();
        let rest = gtk4::Label::builder()
            .label("Nothing needs you")
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-rest"])
            .build();
        let working = Zone::new(true);
        let done = Zone::new(false);
        let empty = gtk4::Label::builder()
            .label("No agents are running")
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-empty"])
            .build();
        let unreachable = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        column.append(&shelf.frame);
        column.append(&rest);
        column.append(&working.heading);
        column.append(&working.rows);
        column.append(&done.heading);
        column.append(&done.rows);
        column.append(&empty);
        column.append(&unreachable);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&column)
            .build();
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
        let panel = Rc::new(Self {
            root,
            notice,
            shelf,
            rest,
            working,
            done,
            empty,
            unreachable,
            rows: RefCell::default(),
            items: RefCell::default(),
            marks: AppMarks::default(),
            details: DetailsHover::default(),
            usage,
            task,
            handler,
            drawn: RefCell::new(None),
        });
        let pointer = gtk4::EventControllerMotion::new();
        let left = Rc::downgrade(&panel);
        pointer.connect_leave(move |_| {
            if let Some(panel) = left.upgrade() {
                panel.details.rest_nowhere();
            }
        });
        scroller.add_controller(pointer);
        panel
    }

    /// Draws `view`.
    pub(crate) fn show(self: &Rc<Self>, view: &AgentsPanelView) {
        self.task.show(view.task.as_ref());
        // The task popover redraws itself; its changes leave the rows it points into alone.
        let rows_view = AgentsPanelView {
            task: None,
            ..view.clone()
        };
        if self.drawn.borrow().as_ref() == Some(&rows_view) {
            return;
        }
        self.notice
            .set_label(view.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(view.notice.is_some());
        self.usage.show(&view.usage);
        let animate = self.drawn.borrow().is_some();
        self.show_rows(view, animate);
        self.shelf.show(view.needing_owner.len(), animate);
        self.rest
            .set_visible(view.needing_owner.is_empty() && view.total() > 0);
        self.working.show(view.working.len(), "working");
        self.done.show(view.done.len(), "done");
        self.empty.set_visible(view.total() == 0);
        while let Some(child) = self.unreachable.first_child() {
            self.unreachable.remove(&child);
        }
        for (host, reason) in &view.unreachable {
            self.unreachable.append(
                &gtk4::Label::builder()
                    .label(format!("{host} disconnected, {reason}"))
                    .wrap(true)
                    .xalign(0.0)
                    .css_classes(["agents-unreachable"])
                    .build(),
            );
        }
        self.drawn.replace(Some(rows_view));
    }

    /// Updates each shown agent's and item's row in place, adds and removes rows, and puts each in
    /// its zone in the view's order.
    fn show_rows(self: &Rc<Self>, view: &AgentsPanelView, animate: bool) {
        let mut rows = self.rows.borrow_mut();
        rows.retain(|key, row| {
            let keep = view.rows().any(|shown| shown.key == *key);
            if !keep {
                row.leave(animate);
            }
            keep
        });
        let mut items = self.items.borrow_mut();
        items.retain(|key, row| {
            let keep = view.items().any(|shown| shown.key == *key);
            if !keep {
                row.leave(animate);
            }
            keep
        });
        let mut previous: Option<gtk4::Widget> = None;
        for entry in &view.needing_owner {
            let widget = match entry {
                NeedsYouRow::Agent(row_view) => self.show_agent_row(
                    &mut rows,
                    row_view,
                    (&self.shelf.rows, previous.as_ref()),
                    animate,
                ),
                NeedsYouRow::Item(item_view) => {
                    let row = items
                        .entry(item_view.key.clone())
                        .or_insert_with(|| AppItemRow::new(&self.handler))
                        .clone();
                    row.place(&self.shelf.rows, previous.as_ref(), animate);
                    row.show(item_view, &self.marks);
                    row.widget().clone().upcast()
                }
            };
            previous = Some(widget);
        }
        let zones = [
            (&self.working.rows, &view.working),
            (&self.done.rows, &view.done),
        ];
        for (container, zone) in zones {
            let mut previous: Option<gtk4::Widget> = None;
            for row_view in zone {
                previous = Some(self.show_agent_row(
                    &mut rows,
                    row_view,
                    (container, previous.as_ref()),
                    animate,
                ));
            }
        }
    }

    /// Shows `row_view`'s agent in `container` after `previous`, returning its row's widget.
    fn show_agent_row(
        self: &Rc<Self>,
        rows: &mut HashMap<AgentKey, Rc<AgentRow>>,
        row_view: &AgentRowView,
        (container, previous): (&gtk4::Box, Option<&gtk4::Widget>),
        animate: bool,
    ) -> gtk4::Widget {
        let row = rows
            .entry(row_view.key.clone())
            .or_insert_with(|| AgentRow::new(&self.handler, Rc::downgrade(self)))
            .clone();
        row.place(container, previous, animate);
        row.show(row_view, &self.handler);
        row.widget().clone().upcast()
    }

    /// Opens the task popover beside `anchor` and asks for the task.
    fn show_task(&self, anchor: &impl IsA<gtk4::Widget>, id: AgentTaskId) {
        self.task.point_to(anchor, &self.root);
        (self.handler)(AgentsPanelCommand::ShowTask(id));
    }

    /// Unfolds the row of `key`'s details as resting on it would, for development pictures.
    pub(crate) fn unfold_details(&self, key: &AgentKey) {
        if let Some(row) = self.rows.borrow().get(key) {
            self.details.unfold(row);
        }
    }
}

impl SlotPanel for AgentsPanel {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn closing(&self) {
        self.task.popover.popdown();
        for row in self.rows.borrow().values() {
            row.close_popovers();
        }
    }
}

/// The lit block at the panel's top, which holds the agents that need the owner.
struct Shelf {
    /// Unfolds the shelf; casts its shadow, which its child's bounds would clip.
    frame: gtk4::Revealer,
    plate: gtk4::Box,
    heading: gtk4::Label,
    rows: gtk4::Box,
    /// Ends the brightening as the shelf opens.
    lit: OnceTimer,
}

impl Shelf {
    fn new() -> Self {
        let heading = gtk4::Label::builder()
            .xalign(0.0)
            .css_classes(["agents-shelf-heading"])
            .build();
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        let plate = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agents-shelf"])
            .build();
        plate.append(&heading);
        plate.append(&rows);
        let frame = gtk4::Revealer::builder()
            .child(&plate)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(ROW_MOTION_DURATION))
            .visible(false)
            .css_classes(["agents-shelf-frame"])
            .build();
        frame.connect_child_revealed_notify(|frame| {
            if !frame.reveals_child() && !frame.is_child_revealed() {
                frame.set_visible(false);
            }
        });
        Self {
            frame,
            plate,
            heading,
            rows,
            lit: OnceTimer::default(),
        }
    }

    /// Opens with a brief brightening for `count` agents, or folds away, keeping its heading while
    /// it does.
    fn show(&self, count: usize, animate: bool) {
        if count == 0 {
            self.frame.set_reveal_child(false);
            if !animate {
                self.frame.set_visible(false);
            }
            return;
        }
        self.heading.set_label(&match count {
            1 => "1 needs you".to_owned(),
            count => format!("{count} need you"),
        });
        if self.frame.reveals_child() {
            return;
        }
        self.frame.set_visible(true);
        if !animate {
            self.frame.set_transition_duration(0);
            self.frame.set_reveal_child(true);
            self.frame
                .set_transition_duration(duration_ms(ROW_MOTION_DURATION));
            return;
        }
        self.frame.set_reveal_child(true);
        self.plate.add_css_class("lit");
        let plate = self.plate.downgrade();
        self.lit.start(SHELF_LIT_DURATION, move || {
            if let Some(plate) = plate.upgrade() {
                plate.remove_css_class("lit");
            }
        });
    }
}

/// The working or done agents, under a heading that counts them.
struct Zone {
    heading: gtk4::Box,
    count: gtk4::Label,
    rows: gtk4::Box,
}

impl Zone {
    /// `shows_working_dot` adds the dot that says the zone's agents are at work. It stays still,
    /// because an endless CSS animation restyles the window on every frame at any focus.
    fn new(shows_working_dot: bool) -> Self {
        let heading = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .visible(false)
            .css_classes(["agents-zone-heading"])
            .build();
        if shows_working_dot {
            heading.append(
                &gtk4::Box::builder()
                    .valign(gtk4::Align::Center)
                    .css_classes(["agents-zone-working-dot"])
                    .build(),
            );
        }
        let count = gtk4::Label::new(None);
        heading.append(&count);
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        Self {
            heading,
            count,
            rows,
        }
    }

    fn show(&self, count: usize, name: &str) {
        self.heading.set_visible(count > 0);
        self.count.set_label(&format!("{count} {name}"));
    }
}

/// Which working row shows its details. One row shows them at a time, and it folds in the same
/// motion that unfolds the next, which keeps the pointer on the row it rests on: the rows between
/// them shift by no more than the one row grows.
#[derive(Default)]
struct DetailsHover {
    unfolded: RefCell<Option<Weak<AgentRow>>>,
    rest: OnceTimer,
}

impl DetailsHover {
    /// Unfolds `row`'s details once the pointer has rested on it. A row without details leaves the
    /// unfolded row alone, so the rows under the pointer stay put.
    fn rest_on(&self, row: &Rc<AgentRow>, panel: Weak<AgentsPanel>) {
        self.rest.cancel();
        if !row.has_details() {
            return;
        }
        let row = Rc::downgrade(row);
        self.rest.start(DETAILS_REST_DURATION, move || {
            if let (Some(panel), Some(row)) = (panel.upgrade(), row.upgrade()) {
                panel.details.unfold(&row);
            }
        });
    }

    fn unfold(&self, row: &Rc<AgentRow>) {
        self.fold();
        row.unfold_details(true);
        self.unfolded.replace(Some(Rc::downgrade(row)));
    }

    /// Folds the unfolded row now that the pointer left the rows.
    fn rest_nowhere(&self) {
        self.rest.cancel();
        self.fold();
    }

    fn fold(&self) {
        if let Some(row) = self.unfolded.take().and_then(|row| row.upgrade()) {
            row.unfold_details(false);
        }
    }
}

/// The line every row starts with: its session, where that runs, and its time.
struct RowTop {
    root: gtk4::Box,
    session: gtk4::Label,
    host: gtk4::Label,
    maker: gtk4::Box,
    maker_shown: Cell<Option<AgentHarness>>,
    pin: gtk4::Image,
    /// The title beside the session, on a done agent's one line.
    inline_title: gtk4::Label,
    /// Holds the time at the line's end where no inline title does.
    push: gtk4::Box,
    elapsed: gtk4::Label,
}

impl RowTop {
    fn new() -> Self {
        let session = line_label("agent-session");
        // Keeps the session's first letters when the sidebar narrows, before the time.
        session.set_width_chars(3);
        let host = gtk4::Label::builder()
            .visible(false)
            .css_classes(["agent-host"])
            .build();
        let maker = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["agent-maker"])
            .build();
        let pin = gtk4::Image::builder()
            .icon_name("view-pin-symbolic")
            .pixel_size(12)
            .tooltip_text("Pinned")
            .visible(false)
            .css_classes(["agent-pin"])
            .build();
        let inline_title = line_label("agent-inline-title");
        inline_title.set_hexpand(true);
        let push = gtk4::Box::builder().hexpand(true).build();
        let elapsed = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agent-elapsed"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        root.append(&session);
        root.append(&host);
        root.append(&maker);
        root.append(&pin);
        root.append(&inline_title);
        root.append(&push);
        root.append(&elapsed);
        Self {
            root,
            session,
            host,
            maker,
            maker_shown: Cell::default(),
            pin,
            inline_title,
            push,
            elapsed,
        }
    }

    fn show(&self, view: &AgentRowView, done: bool) {
        self.session.set_label(view.session.name().as_ref());
        self.session.set_tooltip_text(Some(&view.title));
        let host = view.session.host();
        self.host
            .set_label(host.map(AsRef::as_ref).unwrap_or_default());
        self.host.set_visible(host.is_some());
        self.show_maker(view);
        self.pin.set_visible(view.pinned);
        self.elapsed.set_label(&view.elapsed);
        self.inline_title.set_label(&view.title);
        self.inline_title.set_tooltip_text(Some(&view.title));
        self.inline_title.set_visible(done);
        self.push.set_visible(!done);
    }

    /// Shows the agent's maker's mark while it differs from most agents'.
    fn show_maker(&self, view: &AgentRowView) {
        self.maker.set_visible(view.shows_maker);
        if self.maker_shown.replace(Some(view.harness)) == Some(view.harness) {
            return;
        }
        while let Some(child) = self.maker.first_child() {
            self.maker.remove(&child);
        }
        self.maker
            .append(&harness_icon(view.harness, MAKER_MARK_PX));
    }
}

/// What resting on a working row unfolds: what it does now, its task, and its context use.
struct RowDetails {
    revealer: gtk4::Revealer,
    activity: gtk4::Label,
    foot: gtk4::Box,
    task: gtk4::Button,
    context: gtk4::Label,
}

impl RowDetails {
    fn new() -> Self {
        let activity = line_label("agent-activity");
        let task = gtk4::Button::builder()
            .visible(false)
            .css_classes(["flat", "agent-task-link"])
            .build();
        let context = gtk4::Label::builder()
            .hexpand(true)
            .xalign(1.0)
            .css_classes(["agent-context"])
            .build();
        let foot = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        foot.append(&task);
        foot.append(&context);
        let lines = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(1)
            .css_classes(["agent-details"])
            .build();
        lines.append(&activity);
        lines.append(&foot);
        let revealer = gtk4::Revealer::builder()
            .child(&lines)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(DETAILS_MOTION_DURATION))
            .build();
        Self {
            revealer,
            activity,
            foot,
            task,
            context,
        }
    }

    fn show(&self, view: &AgentRowView) {
        self.activity.set_label(&view.activity);
        self.activity.set_tooltip_text(Some(&view.activity));
        match &view.task {
            Some(task) => {
                self.task.set_label(task.id.as_ref());
                self.task.set_tooltip_text(Some(&match &task.title {
                    Some(title) => format!("{} {title}", task.id),
                    None => task.id.to_string(),
                }));
                self.task.set_visible(true);
            }
            None => self.task.set_visible(false),
        }
        let context = view
            .context_percent
            .map(|percent| format!("{percent}% of context"));
        self.context
            .set_label(context.as_deref().unwrap_or_default());
        self.context.set_visible(context.is_some());
        self.foot
            .set_visible(view.task.is_some() || context.is_some());
    }
}

/// What a waiting or failed agent asks, with its answers.
struct RowAsk {
    root: gtk4::Box,
    detail: gtk4::Label,
    notice: gtk4::Label,
    answers: gtk4::Box,
    /// Says only the session can answer, where a row with answers shows them.
    hint: gtk4::Label,
}

impl RowAsk {
    fn new() -> Self {
        let detail = gtk4::Label::builder()
            .wrap(true)
            .wrap_mode(gtk4::pango::WrapMode::WordChar)
            .xalign(0.0)
            .css_classes(["agent-ask-detail"])
            .build();
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agent-notice"])
            .build();
        let answers = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["agent-answers"])
            .build();
        let hint = gtk4::Label::builder()
            .label("Answer in its session")
            .xalign(0.0)
            .visible(false)
            .css_classes(["agent-answer-hint"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .build();
        root.append(&detail);
        root.append(&notice);
        root.append(&answers);
        root.append(&hint);
        Self {
            root,
            detail,
            notice,
            answers,
            hint,
        }
    }

    /// Shows what `view` asks. Its answers redraw only when they change from `drawn`'s, so the
    /// pointer keeps its button.
    fn show(
        &self,
        view: &AgentRowView,
        drawn: Option<&AgentRowView>,
        handler: &AgentsPanelHandler,
    ) {
        self.root.set_visible(view.ask.is_some());
        let Some(ask) = &view.ask else {
            return;
        };
        self.detail.set_label(&ask.detail);
        self.detail.set_visible(!ask.detail.is_empty());
        set_class(&self.detail, "command", ask.detail_is_command);
        self.notice
            .set_label(ask.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(ask.notice.is_some());
        self.hint
            .set_visible(ask.open_to_answer && view.state == AgentState::Waiting);
        self.answers.set_visible(!ask.answers.is_empty());
        set_class(&self.answers, "answering", ask.answering);
        let unchanged = drawn.is_some_and(|drawn| {
            drawn.revision == view.revision
                && drawn
                    .ask
                    .as_ref()
                    .is_some_and(|drawn| drawn.answers == ask.answers)
        });
        if unchanged {
            return;
        }
        while let Some(child) = self.answers.first_child() {
            self.answers.remove(&child);
        }
        append_answers(&self.answers, view, ask, handler);
    }
}

/// A row's content in the revealer that unfolds it as it comes and folds it as it goes, for agents'
/// and apps' items' rows alike.
struct RowFrame {
    revealer: gtk4::Revealer,
    root: gtk4::Box,
}

impl RowFrame {
    /// Frames `root`, which takes the pointer cursor, since clicking a row acts on it.
    fn new(root: gtk4::Box) -> Self {
        root.set_cursor_from_name(Some("pointer"));
        let revealer = gtk4::Revealer::builder()
            .child(&root)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(ROW_MOTION_DURATION))
            .build();
        Self { revealer, root }
    }

    /// Puts the row after `previous` in `container`. A row changing zone leaves a closing gap at
    /// its old place and unfolds at the new one, which the rows around it glide to make room for.
    fn place(&self, container: &gtk4::Box, previous: Option<&gtk4::Widget>, animate: bool) {
        let parent = self
            .revealer
            .parent()
            .and_then(|parent| parent.downcast::<gtk4::Box>().ok());
        match parent {
            Some(parent) if parent == *container => {
                if previous_row(self.revealer.upcast_ref()).as_ref() != previous {
                    container.reorder_child_after(&self.revealer, previous);
                }
            }
            Some(parent) => {
                leave_gap(&parent, &self.revealer, animate);
                parent.remove(&self.revealer);
                container.insert_child_after(&self.revealer, previous);
                self.arrive(animate);
            }
            None => {
                container.insert_child_after(&self.revealer, previous);
                self.arrive(animate);
            }
        }
    }

    /// Unfolds and fades the row in, or shows it at once.
    fn arrive(&self, animate: bool) {
        self.revealer.set_transition_duration(0);
        self.revealer.set_reveal_child(!animate);
        self.revealer
            .set_transition_duration(duration_ms(ROW_MOTION_DURATION));
        if !animate {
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

    /// Fades and folds the row out of its zone, then removes it.
    fn leave(&self, animate: bool) {
        let Some(list) = self
            .revealer
            .parent()
            .and_then(|parent| parent.downcast::<gtk4::Box>().ok())
        else {
            return;
        };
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
}

/// One agent's row, which keeps its widgets while the agent stays in the list.
struct AgentRow {
    frame: RowFrame,
    mark: ProjectIconImage,
    top: RowTop,
    title: gtk4::Label,
    context_warning: gtk4::Label,
    details: RowDetails,
    details_unfolded: Cell<bool>,
    ask: RowAsk,
    view: RefCell<Option<AgentRowView>>,
    menu: RowMenu,
    /// Ends the fade a pin's move started.
    settling: OnceTimer,
}

impl AgentRow {
    fn new(handler: &AgentsPanelHandler, panel: Weak<AgentsPanel>) -> Rc<Self> {
        let mark = ProjectIconImage::new(PROJECT_ICON_PX);
        mark.widget().add_css_class("agent-mark");
        mark.widget().set_valign(gtk4::Align::Start);
        let top = RowTop::new();
        let title = line_label("agent-title");
        let context_warning = line_label("agent-context-warning");
        let details = RowDetails::new();
        let ask = RowAsk::new();
        let lines = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .build();
        lines.append(&top.root);
        lines.append(&title);
        lines.append(&context_warning);
        lines.append(&details.revealer);
        lines.append(&ask.root);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["agent-row"])
            .build();
        root.append(mark.widget());
        root.append(&lines);
        let menu = RowMenu::new(&root, handler.clone());
        let row = Rc::new(Self {
            frame: RowFrame::new(root),
            mark,
            top,
            title,
            context_warning,
            details,
            details_unfolded: Cell::default(),
            ask,
            view: RefCell::default(),
            menu,
            settling: OnceTimer::default(),
        });
        row.connect(handler, panel);
        row
    }

    fn widget(&self) -> &gtk4::Revealer {
        &self.frame.revealer
    }

    fn place(&self, container: &gtk4::Box, previous: Option<&gtk4::Widget>, animate: bool) {
        self.frame.place(container, previous, animate);
    }

    fn leave(&self, animate: bool) {
        self.close_popovers();
        self.frame.leave(animate);
    }

    /// Fades the row in at the place a pin moved it to.
    fn settle(&self) {
        self.frame.root.remove_css_class("moved");
        self.frame.root.add_css_class("moved");
        let root = self.frame.root.downgrade();
        self.settling.start(ROW_MOTION_DURATION, move || {
            if let Some(root) = root.upgrade() {
                root.remove_css_class("moved");
            }
        });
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
        self.frame.root.add_controller(open);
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
        });
        self.frame.root.add_controller(context);
        let pointer = gtk4::EventControllerMotion::new();
        let row = Rc::downgrade(self);
        let rest_panel = panel.clone();
        pointer.connect_enter(move |_, _, _| {
            if let (Some(row), Some(panel)) = (row.upgrade(), rest_panel.upgrade()) {
                panel.details.rest_on(&row, Rc::downgrade(&panel));
            }
        });
        self.frame.root.add_controller(pointer);
        let row = Rc::downgrade(self);
        self.details.task.connect_clicked(move |button| {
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

    /// Whether resting on the row unfolds anything.
    fn has_details(&self) -> bool {
        self.view
            .borrow()
            .as_ref()
            .is_some_and(|view| view.state == AgentState::Working)
    }

    fn unfold_details(&self, unfolded: bool) {
        self.details_unfolded.set(unfolded);
        self.details
            .revealer
            .set_reveal_child(unfolded && self.has_details());
    }

    /// Draws `view`.
    fn show(&self, view: &AgentRowView, handler: &AgentsPanelHandler) {
        let class = state_class(view.state);
        for state in ["working", "waiting", "done", "errored"] {
            set_class(&self.frame.root, state, state == class);
        }
        let done = matches!(view.state, AgentState::Done(_));
        let working = view.state == AgentState::Working;
        set_class(&self.frame.root, "needs", view.ask.is_some());
        set_class(&self.frame.root, "calm", working);
        set_class(&self.frame.root, "gone", done);
        self.mark.show(view.project.icon(), view.project.color());
        self.mark.widget().set_valign(if done {
            gtk4::Align::Center
        } else {
            gtk4::Align::Start
        });
        self.top.show(view, done);
        self.title.set_label(&view.title);
        self.title.set_tooltip_text(Some(&view.title));
        self.title.set_visible(working);
        let warning = view.context_percent_warning().filter(|_| working);
        self.context_warning.set_label(
            &warning.map_or_else(String::new, |percent| format!("{percent}% of context used")),
        );
        self.context_warning.set_visible(warning.is_some());
        self.details.show(view);
        self.details
            .revealer
            .set_reveal_child(self.details_unfolded.get() && working);
        self.ask.show(view, self.view.borrow().as_ref(), handler);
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
        self.menu.popover.unparent();
    }
}

/// `widget`'s nearest earlier sibling that is a row rather than a closing gap.
fn previous_row(widget: &gtk4::Widget) -> Option<gtk4::Widget> {
    let mut sibling = widget.prev_sibling();
    while let Some(widget) = &sibling {
        if !widget.has_css_class(ROW_GAP_CLASS) {
            break;
        }
        sibling = widget.prev_sibling();
    }
    sibling
}

/// Leaves a gap as tall as `row` where it stands in `container`, which closes over the row's
/// motion, so the rows below glide up rather than jump.
fn leave_gap(container: &gtk4::Box, row: &gtk4::Revealer, animate: bool) {
    let height = row.height();
    if !animate || height == 0 || !row.settings().is_gtk_enable_animations() {
        return;
    }
    let gap = gtk4::Box::builder()
        .height_request(height)
        .css_classes([ROW_GAP_CLASS])
        .build();
    container.insert_child_after(&gap, row.prev_sibling().as_ref());
    let closing = gap.downgrade();
    let animation = libadwaita::TimedAnimation::builder()
        .widget(&gap)
        .value_from(f64::from(height))
        .value_to(0.0)
        .duration(duration_ms(ROW_MOTION_DURATION))
        .easing(libadwaita::Easing::EaseOutCubic)
        .target(&libadwaita::CallbackAnimationTarget::new(move |height| {
            if let Some(gap) = closing.upgrade() {
                // Whole pixels within the row's height.
                #[allow(clippy::cast_possible_truncation)]
                gap.set_height_request(height as i32);
            }
        }))
        .build();
    let closed = gap.downgrade();
    let list = container.downgrade();
    animation.connect_done(move |_| {
        if let (Some(gap), Some(list)) = (closed.upgrade(), list.upgrade()) {
            list.remove(&gap);
        }
    });
    animation.play();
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

/// Draws a waiting or failed agent's answers into `answers`: short ones side by side, and a
/// question's options, which read as sentences, behind one Answer button.
fn append_answers(
    answers: &gtk4::Box,
    row: &AgentRowView,
    ask: &AgentAskView,
    handler: &AgentsPanelHandler,
) {
    let command = |answer: &AgentAnswer| AgentsPanelCommand::Answer {
        key: row.key.clone(),
        revision: row.revision,
        answer: answer.clone(),
    };
    let has_options = ask
        .answers
        .iter()
        .any(|choice| matches!(choice.answer, AgentAnswer::Option(_)));
    if has_options {
        answers.append(&answer_menu(ask, &command, handler));
        return;
    }
    for choice in &ask.answers {
        let button = gtk4::Button::builder()
            .label(&choice.label)
            .css_classes(["agent-answer"])
            .build();
        set_class(&button, "primary", choice.suggested);
        let command = command(&choice.answer);
        let handler = handler.clone();
        // Stays sensitive while its answer is in flight, when the model refuses another: an
        // insensitive button would let a double click's second press through to the row.
        button.connect_clicked(move |_| handler(command.clone()));
        answers.append(&button);
    }
}

/// The Answer button, which opens a question's options, sentences stacked to wrap, beside the row.
fn answer_menu(
    ask: &AgentAskView,
    command: &dyn Fn(&AgentAnswer) -> AgentsPanelCommand,
    handler: &AgentsPanelHandler,
) -> gtk4::MenuButton {
    let options = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(4)
        .width_request(ANSWERS_POPOVER_WIDTH_PX)
        .css_classes(["agent-answer-options"])
        .build();
    let popover = gtk4::Popover::builder().child(&options).build();
    motion::animate_popover(&popover);
    for choice in &ask.answers {
        options.append(&answer_option(
            &choice.label,
            command(&choice.answer),
            handler,
            popover.downgrade(),
        ));
    }
    // A custom child, since a label would add a dropdown arrow.
    gtk4::MenuButton::builder()
        .child(&gtk4::Label::new(Some("Answer")))
        .direction(gtk4::ArrowType::Right)
        .popover(&popover)
        .css_classes(["agent-answer", "primary"])
        .build()
}

/// One of a question's options, which closes `popover` as it answers.
fn answer_option(
    label: &str,
    command: AgentsPanelCommand,
    handler: &AgentsPanelHandler,
    popover: glib::WeakRef<gtk4::Popover>,
) -> gtk4::Button {
    let label = gtk4::Label::builder()
        .label(label)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .xalign(0.0)
        .build();
    let button = gtk4::Button::builder().child(&label).build();
    let handler = handler.clone();
    button.connect_clicked(move |_| {
        if let Some(popover) = popover.upgrade() {
            popover.popdown();
        }
        handler(command.clone());
    });
    button
}

/// The menu a right click on a row opens: pin or unpin its session, and show its task.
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

    /// Opens at `(x, y)` in the row with the choices `view` offers.
    fn open(&self, view: &AgentRowView, x: f64, y: f64, panel: Weak<AgentsPanel>) {
        while let Some(child) = self.items.first_child() {
            self.items.remove(&child);
        }
        self.item(
            "view-pin-symbolic",
            if view.pinned { "Unpin" } else { "Pin to top" },
            AgentsPanelCommand::TogglePin(view.session.clone()),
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

/// The sidebar's foot: each account's lead window as its tagged share and a meter, which together
/// open both windows and their resets beside the sidebar.
struct UsageLine {
    root: gtk4::MenuButton,
    accounts: gtk4::Grid,
    /// Updated in place, so a refresh keeps the tooltip under the pointer.
    items: RefCell<Vec<UsageItem>>,
    details: gtk4::Box,
    shown: RefCell<Option<UsageView>>,
}

impl UsageLine {
    fn new() -> Self {
        let accounts = gtk4::Grid::builder()
            .column_homogeneous(true)
            .column_spacing(14)
            .row_spacing(8)
            .hexpand(true)
            .build();
        let details = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["usage-details"])
            .build();
        let popover = gtk4::Popover::builder().child(&details).build();
        motion::animate_popover(&popover);
        let root = gtk4::MenuButton::builder()
            .child(&accounts)
            .direction(gtk4::ArrowType::Right)
            .popover(&popover)
            .visible(false)
            .css_classes(["usage"])
            .build();
        Self {
            root,
            accounts,
            items: RefCell::default(),
            details,
            shown: RefCell::default(),
        }
    }

    const fn widget(&self) -> &gtk4::MenuButton {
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
            for (index, item) in items.iter().enumerate() {
                let (column, row) = (index % USAGE_COLUMNS, index / USAGE_COLUMNS);
                self.accounts.attach(
                    &item.root,
                    i32::try_from(column).unwrap_or_default(),
                    i32::try_from(row).unwrap_or_default(),
                    1,
                    1,
                );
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

/// An account on the usage line: its maker's mark, its name, the 5-hour share faint when it sits
/// beside the week, the lead window's tagged share, and that window's meter.
struct UsageItem {
    root: gtk4::Box,
    harness: AgentHarness,
    name: gtk4::Label,
    /// A dot while the account has no usage to show.
    problem: gtk4::Box,
    beside: UsageFigure,
    lead: UsageFigure,
    meter: UsageMeter,
}

impl UsageItem {
    fn new(harness: AgentHarness) -> Self {
        let name = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .hexpand(true)
            .xalign(0.0)
            .css_classes(["usage-name"])
            .build();
        let problem = gtk4::Box::builder()
            .valign(gtk4::Align::Center)
            .css_classes(["usage-problem"])
            .build();
        let beside = UsageFigure::new();
        beside.root.add_css_class("usage-beside");
        let lead = UsageFigure::new();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .build();
        top.append(&harness_icon(harness, USAGE_MARK_PX));
        top.append(&name);
        top.append(&problem);
        top.append(&beside.root);
        top.append(&lead.root);
        let meter = UsageMeter::new();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(5)
            .css_classes(["usage-item"])
            .build();
        root.append(&top);
        root.append(&meter.area);
        Self {
            root,
            harness,
            name,
            problem,
            beside,
            lead,
            meter,
        }
    }

    fn show(&self, account: &UsageAccountView) {
        let (lead, beside, tooltip, percent) = match &account.usage {
            UsageAccountState::Unavailable(reason) => {
                (UsageFigureShown::Hidden, None, (*reason).to_owned(), None)
            }
            UsageAccountState::Pending => (
                UsageFigureShown::Pending,
                None,
                "Waiting for this account's usage".to_owned(),
                None,
            ),
            UsageAccountState::Sampled {
                lead,
                beside,
                five_hour,
                seven_day,
            } => {
                let windows: Vec<String> = [("5 hours", five_hour), ("Week", seven_day)]
                    .into_iter()
                    .filter_map(|(kind, window)| Some(window_summary(kind, window.as_ref()?)))
                    .collect();
                (
                    lead.as_ref()
                        .map_or(UsageFigureShown::Hidden, UsageFigureShown::Window),
                    beside.as_ref(),
                    windows.join("\n"),
                    lead.as_ref().map(|window| window.percent),
                )
            }
        };
        self.name
            .set_label(account.name.as_deref().unwrap_or("Usage"));
        self.problem
            .set_visible(matches!(account.usage, UsageAccountState::Unavailable(_)));
        self.beside
            .show(beside.map_or(UsageFigureShown::Hidden, UsageFigureShown::Window));
        self.lead.show(lead);
        self.meter.show(percent);
        self.root.set_tooltip_text(Some(&tooltip));
    }
}

/// A window's share after its kind, such as `5h 15%`.
struct UsageFigure {
    root: gtk4::Box,
    kind: gtk4::Label,
    share: gtk4::Label,
}

#[derive(Clone, Copy)]
enum UsageFigureShown<'a> {
    Hidden,
    /// An ellipsis while the first sample is on its way.
    Pending,
    Window(&'a UsageWindowView),
}

impl UsageFigure {
    fn new() -> Self {
        let kind = gtk4::Label::builder().css_classes(["usage-kind"]).build();
        let share = gtk4::Label::new(None);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(3)
            .visible(false)
            .build();
        root.append(&kind);
        root.append(&share);
        Self { root, kind, share }
    }

    fn show(&self, shown: UsageFigureShown<'_>) {
        match shown {
            UsageFigureShown::Hidden => self.root.set_visible(false),
            UsageFigureShown::Pending => {
                self.kind.set_visible(false);
                self.share.set_label("…");
                self.share.set_css_classes(&["usage-reset"]);
                self.root.set_visible(true);
            }
            UsageFigureShown::Window(window) => {
                self.kind.set_label(window.kind);
                self.kind.set_visible(true);
                self.share.set_label(&format!("{}%", window.percent));
                self.share
                    .set_css_classes(&["usage-percent", usage_class(window.percent)]);
                self.root.set_visible(true);
            }
        }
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
    let meter = UsageMeter::new();
    meter.show(Some(window.percent));
    top.append(&meter.area);
    top.append(
        &gtk4::Label::builder()
            .label(format!("{}%", window.percent))
            .css_classes(["usage-percent", usage_class(window.percent)])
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

/// A rounded bar filled to a window's share in its usage color; empty without a share.
struct UsageMeter {
    area: gtk4::DrawingArea,
    share: Rc<Cell<f64>>,
}

impl UsageMeter {
    fn new() -> Self {
        let area = gtk4::DrawingArea::builder()
            .content_width(USAGE_METER_WIDTH_MIN_PX)
            .content_height(METER_HEIGHT_PX)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .css_classes(["usage-meter"])
            .build();
        let share: Rc<Cell<f64>> = Rc::default();
        let drawn = Rc::clone(&share);
        area.set_draw_func(move |area, context, width, height| {
            let (width, height) = (f64::from(width), f64::from(height));
            let color = area.color();
            context.set_source_rgba(1.0, 1.0, 1.0, METER_TROUGH_ALPHA);
            rounded_bar(context, width, height);
            report_draw(context.fill());
            let share = drawn.get();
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
        Self { area, share }
    }

    fn show(&self, percent: Option<u8>) {
        for class in ["usage-low", "usage-mid", "usage-high"] {
            self.area.remove_css_class(class);
        }
        if let Some(percent) = percent {
            self.area.add_css_class(usage_class(percent));
        }
        self.share
            .set(f64::from(percent.unwrap_or_default().min(100)) / 100.0);
        self.area.queue_draw();
    }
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
