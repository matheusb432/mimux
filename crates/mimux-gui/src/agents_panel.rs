//! The session window's Agents panel, after the MUX-0268 agents panel pick: a right-side column
//! with a card for each agent that needs the owner, holding its pending command, question, or
//! error and its answers, then compact rows for working and done agents.
//!
//! The panel draws an [`AgentsPanelView`] and reports clicks as [`AgentsPanelCommand`]s; it
//! rebuilds its rows only when the view changed.

use std::{cell::RefCell, rc::Rc};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::window_shell::{
    agents::{
        AgentCardView, AgentRowView, AgentState, AgentTaskLink, AgentTaskPopover, AgentTaskState,
        AgentsPanelView,
    },
    host_monogram::HostMonograms,
};
use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentAnswer, AgentKey, AgentTaskId},
};

use crate::{
    file_actions, motion,
    side_panel_view::SlotPanel,
    widget_parts::{HostMarker, MarkedMachine, set_class},
};

const PANEL_WIDTH_MIN_PX: i32 = 280;
const TASK_BODY_HEIGHT_MAX_PX: i32 = 360;
const TASK_POPOVER_WIDTH_PX: i32 = 420;

/// What a click in the panel asks of the window.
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
}

pub(crate) type AgentsPanelHandler = Rc<dyn Fn(AgentsPanelCommand)>;

pub(crate) struct AgentsPanel {
    root: gtk4::Box,
    places: gtk4::Label,
    notice: gtk4::Label,
    rows: gtk4::Box,
    task: TaskPopover,
    handler: AgentsPanelHandler,
    drawn: RefCell<Option<(AgentsPanelView, String)>>,
}

impl AgentsPanel {
    pub(crate) fn new(handler: AgentsPanelHandler) -> Rc<Self> {
        let title = gtk4::Label::builder()
            .label("Agents")
            .css_classes(["agents-title"])
            .build();
        let places = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agents-places"])
            .build();
        let heading = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["agents-heading"])
            .build();
        heading.append(&title);
        heading.append(&places);
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-notice"])
            .build();
        let rows = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agents-rows"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&rows)
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(PANEL_WIDTH_MIN_PX)
            .css_classes(["agents-panel"])
            .build();
        root.append(&heading);
        root.append(&notice);
        root.append(&scroller);
        let task = TaskPopover::new(&root, handler.clone());
        Rc::new(Self {
            root,
            places,
            notice,
            rows,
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
        self.places.set_label(&view.places);
        self.notice
            .set_label(view.notice.as_deref().unwrap_or_default());
        self.notice.set_visible(view.notice.is_some());
        while let Some(child) = self.rows.first_child() {
            self.rows.remove(&child);
        }
        if view.total() == 0 {
            self.rows.append(
                &gtk4::Label::builder()
                    .label("No agents are running")
                    .css_classes(["agents-empty"])
                    .build(),
            );
        }
        if !view.cards.is_empty() {
            self.rows.append(&section("Needs you", view.cards.len()));
            for card in &view.cards {
                self.rows
                    .append(&self.card(card, machine(&card.row, local_host), monograms));
            }
        }
        for (name, rows) in [("Working", &view.working), ("Done", &view.done)] {
            if rows.is_empty() {
                continue;
            }
            self.rows.append(&section(name, rows.len()));
            for row in rows {
                self.rows
                    .append(&self.compact(row, machine(row, local_host), monograms));
            }
        }
        for (host, reason) in &view.unreachable {
            self.rows.append(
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

    fn card(
        self: &Rc<Self>,
        card: &AgentCardView,
        machine: MarkedMachine<'_>,
        monograms: &HostMonograms,
    ) -> gtk4::Box {
        let row = &card.row;
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(6)
            .css_classes(["agent-card", state_class(row.state)])
            .build();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .build();
        top.append(&state_dot(row.state));
        top.append(
            &gtk4::Label::builder()
                .label(card.headline)
                .css_classes(["agent-headline"])
                .build(),
        );
        top.append(&meta_label(row));
        widget.append(&top);
        if let Some(task) = &row.task {
            widget.append(&self.task_link(task));
        }
        widget.append(&who(row, machine, monograms));
        if !card.detail.is_empty() {
            let detail = gtk4::Label::builder()
                .label(&card.detail)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .xalign(0.0)
                .selectable(true)
                .css_classes(["agent-detail"])
                .build();
            set_class(&detail, "command", card.detail_is_command);
            widget.append(&detail);
        }
        if let Some(notice) = &card.notice {
            widget.append(
                &gtk4::Label::builder()
                    .label(notice)
                    .wrap(true)
                    .xalign(0.0)
                    .css_classes(["agent-notice"])
                    .build(),
            );
        }
        self.append_answers(&widget, card);
        widget
    }

    /// Appends the card's answers and its Open button.
    fn append_answers(&self, widget: &gtk4::Box, card: &AgentCardView) {
        let row = &card.row;
        let buttons = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["agent-answers"])
            .build();
        // A question's options read as sentences, so they stack and wrap within the panel; short
        // answers such as Allow once share the row with Open.
        let stacked = card
            .answers
            .iter()
            .any(|choice| matches!(choice.answer, AgentAnswer::Option(_)));
        let choices = if stacked {
            gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .spacing(4)
                .css_classes(["agent-options"])
                .build()
        } else {
            buttons.clone()
        };
        for choice in &card.answers {
            let label = gtk4::Label::builder()
                .label(&choice.label)
                .wrap(stacked)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .xalign(if stacked { 0.0 } else { 0.5 })
                .build();
            let button = gtk4::Button::builder()
                .child(&label)
                .sensitive(!card.answering)
                .build();
            set_class(&button, "suggested-action", choice.suggested);
            let command = AgentsPanelCommand::Answer {
                key: row.key.clone(),
                revision: row.revision,
                answer: choice.answer,
            };
            let handler = self.handler.clone();
            button.connect_clicked(move |_| handler(command.clone()));
            choices.append(&button);
        }
        if stacked {
            widget.append(&choices);
        }
        let open = gtk4::Button::builder()
            .label(if card.open_to_answer {
                "Open to answer"
            } else {
                "Open"
            })
            .hexpand(true)
            .halign(gtk4::Align::End)
            .build();
        let handler = self.handler.clone();
        let session = row.session.clone();
        open.connect_clicked(move |_| handler(AgentsPanelCommand::Open(session.clone())));
        buttons.append(&open);
        widget.append(&buttons);
    }

    fn compact(
        self: &Rc<Self>,
        row: &AgentRowView,
        machine: MarkedMachine<'_>,
        monograms: &HostMonograms,
    ) -> gtk4::Box {
        let widget = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(2)
            .css_classes(["agent-row", state_class(row.state)])
            .tooltip_text("Open the session")
            .build();
        let top = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .build();
        top.append(&state_dot(row.state));
        top.append(&who(row, machine, monograms));
        top.append(&meta_label(row));
        widget.append(&top);
        if let Some(task) = &row.task {
            widget.append(&self.task_link(task));
        }
        if let Some(step) = &row.step {
            widget.append(
                &gtk4::Label::builder()
                    .label(step)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .xalign(0.0)
                    .css_classes(["agent-step"])
                    .build(),
            );
        }
        let click = gtk4::GestureClick::new();
        let handler = self.handler.clone();
        let session = row.session.clone();
        click.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            handler(AgentsPanelCommand::Open(session.clone()));
        });
        widget.add_controller(click);
        widget
    }

    /// The linked task's ID and title; clicking shows its body.
    fn task_link(self: &Rc<Self>, task: &AgentTaskLink) -> gtk4::Button {
        let label = match &task.title {
            Some(title) => format!("{} {title}", task.id),
            None => task.id.to_string(),
        };
        let button = gtk4::Button::builder()
            .child(
                &gtk4::Label::builder()
                    .label(label)
                    .ellipsize(gtk4::pango::EllipsizeMode::End)
                    .xalign(0.0)
                    .build(),
            )
            .halign(gtk4::Align::Start)
            .tooltip_text("Show the task")
            .css_classes(["flat", "agent-task"])
            .build();
        let panel = Rc::downgrade(self);
        let id = task.id.clone();
        button.connect_clicked(move |button| {
            if let Some(panel) = panel.upgrade() {
                panel.task.point_to(button, &panel.root);
                (panel.handler)(AgentsPanelCommand::ShowTask(id.clone()));
            }
        });
        button
    }
}

impl SlotPanel for AgentsPanel {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn closing(&self) {
        self.task.popover.popdown();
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
            .position(gtk4::PositionType::Left)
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

fn section(name: &str, count: usize) -> gtk4::Box {
    let section = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .css_classes(["agents-section"])
        .build();
    section.append(&gtk4::Label::new(Some(name)));
    section.append(
        &gtk4::Label::builder()
            .label(count.to_string())
            .css_classes(["agents-section-count"])
            .build(),
    );
    section
}

const fn state_class(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Done => "done",
        AgentState::Errored => "errored",
    }
}

fn state_dot(state: AgentState) -> gtk4::Box {
    gtk4::Box::builder()
        .valign(gtk4::Align::Center)
        .css_classes(["agent-state-dot", state_class(state)])
        .build()
}

/// The agent's elapsed time and context use, such as `4m · ctx 42%`.
fn meta_label(row: &AgentRowView) -> gtk4::Label {
    let meta = match row.context_percent {
        Some(percent) => format!("{} · ctx {percent}%", row.elapsed),
        None => row.elapsed.clone(),
    };
    gtk4::Label::builder()
        .label(meta)
        .hexpand(true)
        .halign(gtk4::Align::End)
        .css_classes(["agent-meta"])
        .build()
}

/// The agent's session and machine.
fn who(row: &AgentRowView, machine: MarkedMachine<'_>, monograms: &HostMonograms) -> gtk4::Box {
    let who = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(7)
        .css_classes(["agent-who"])
        .build();
    who.append(
        &gtk4::Label::builder()
            .label(row.session.name().as_ref())
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agent-session"])
            .build(),
    );
    let marker = HostMarker::named();
    marker.show(machine, monograms);
    who.append(marker.widget());
    who
}
