//! The session window's Agents sidebar: glass over the terminal, with no shelf. Agents that need
//! the owner are raised cards lit amber while they wait or coral once they failed, each showing its
//! session, what it asks, and its answers; threads to review are glass rows lit green or coral by
//! how their turn ended, which the owner closes with their quiet ✓; working agents carry a blue
//! light; each row's time is a pill tinted with its state; and the newest closed threads sit dim in
//! a list the owner opens. Claude and Codex usage sits at the foot, with both windows and their
//! resets in a panel beside it.
//!
//! Rows are Detailed or Compact, as the settings picker chose: Detailed rows always show what the
//! agent does, how a thread to review ended, and the row's first task at the end of its last
//! line, while Compact rows stay calm. Cards that need the owner show what they ask in up to
//! eight lines in both, and every row's project icon wears a ring filled to the share of its
//! context window the agent used. A row marks the subagents running for its agent with small marks
//! of its maker that circle its project icon or trail its session's name, as the settings picker
//! chose. Clicking a row anywhere but a button opens its session, so no
//! row has an Open button. Right-clicking a row offers to pin it, and to close, reopen, or resume
//! its thread. The menus, a question's options, and the usage details open as panels on the
//! window's overlay layer, one menu and one options list serving every row.
//! The needs-you zone also lists the apps' items that wait for the owner, whose rows ask their app
//! to show them.
//!
//! The sidebar draws an [`AgentsPanelView`] and reports clicks as [`AgentsPanelCommand`]s. Rows
//! keep their widgets across views, keyed by agent, so a row's menu and tooltip outlast elapsed
//! updates. A row that changes zone moves at once and fades in at its new place.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt::Write as _,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gdk, prelude::*};
use mimux_gui::window_shell::agents::{
    ANSWER_TYPED_NOTE, AgentAskView, AgentElapsedTone, AgentLinkedTask, AgentReviewAction,
    AgentRowFreshness, AgentRowLines, AgentRowQuestion, AgentRowTitle, AgentRowView, AgentState,
    AgentTaskLine, AgentZone, AgentsPanelView, ClosedSearchMore, ClosedSearchStatus,
    ClosedSearchView,
    app_items::{AppItemKey, AppItemRowView, NeedsYouRow},
};
use mimux_models::{
    HostSession, ProjectPath,
    agents::{AgentActivityRevision, AgentAnswer, AgentHarness, AgentKey, AgentTurnEnding},
    apps::{AppActivationToken, AppLink},
};
use mimux_wire::usage_display::{SidebarAgentRows, SidebarSubagentMark};

use self::{
    app_item_row::{AppItemRow, AppMarks},
    context_ring::ContextRing,
    row_column::RowColumn,
    row_mark::RowMark,
    subagent_mark::{OrbitMarks, SubagentTrail},
    usage::UsageLine,
};
use crate::{
    context_menu::{ContextMenu, menu_item},
    harness_icon::harness_icon,
    overlay_layer::{OverlayLayer, PanelAnchor, PanelSide},
    side_panel_view::SlotPanel,
    widget_parts::set_class,
};

mod app_item_row;
pub(crate) mod context_ring;
mod orbit_clock;
pub(crate) mod row_column;
mod row_mark;
pub(crate) mod subagent_mark;
#[cfg(test)]
mod tests;
mod usage;

/// Narrow enough for an icon, a session's first letters, and its time; every line of text shortens
/// to fit.
pub(crate) const PANEL_WIDTH_MIN_PX: i32 = 200;
const PROJECT_ICON_PX: i32 = 15;
/// The most lines a card shows of what it asks; its tooltip holds the rest.
const ASK_LINES_MAX: i32 = 8;
const MAKER_MARK_PX: i32 = 12;
const CLOSE_ICON_PX: i32 = 14;
/// How long a row takes to fade in where it arrives, and the Closed list to unfold or fold.
const ROW_MOTION_DURATION: Duration = Duration::from_millis(220);
/// How long a revealed row stays lit, as its style's animation runs.
const ROW_REVEALED_DURATION: Duration = Duration::from_millis(1400);
const ANSWERS_PANEL_WIDTH_PX: i32 = 320;
/// Keeps an option's wrapped lines within the options' width.
const ANSWER_WIDTH_CHARS_MAX: i32 = 40;
/// The classes that say which zone a row sits in, which its glass and light follow.
const ZONE_CLASSES: [&str; 4] = ["zone-needs", "zone-review", "zone-working", "zone-closed"];
const STATE_CLASSES: [&str; 5] = ["working", "waiting", "done", "errored", "ended"];
const ELAPSED_ICON_PX: i32 = 9;
const ELAPSED_TONE_CLASSES: [&str; 5] = [
    "tone-working",
    "tone-waiting",
    "tone-errored",
    "tone-done",
    "tone-plain",
];

/// What a click in the sidebar asks of the window.
#[derive(Clone, Debug)]
pub(crate) enum AgentsPanelCommand {
    Answer {
        key: AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    },
    Open(HostSession),
    TogglePin(HostSession),
    /// Asks the item's app to show it in the app's own window, which the click's activation
    /// token lets come forward.
    Reveal {
        item: AppItemKey,
        link: AppLink,
        activation_token: Option<AppActivationToken>,
    },
    /// Closes the row's thread, as the row showed it at `revision`.
    Close {
        key: AgentKey,
        revision: AgentActivityRevision,
    },
    Reopen(AgentKey),
    /// Asks to confirm resuming the row's thread.
    AskResume(AgentKey),
    /// Opens a shell in `directory` on the machine of the row's session.
    OpenShell {
        session: HostSession,
        directory: ProjectPath,
    },
    ConfirmResume,
    CancelResume,
    /// Opens the Closed list or folds it.
    ToggleClosed,
    /// Searches every closed thread for the words typed in the Closed list's search.
    SearchClosed(String),
    /// Reads the next page of what the Closed list's search found.
    MoreClosed,
}

pub(crate) type AgentsPanelHandler = Rc<dyn Fn(AgentsPanelCommand)>;

pub(crate) struct AgentsPanel {
    root: gtk4::Box,
    scroller: gtk4::ScrolledWindow,
    notice: gtk4::Label,
    needs: Zone,
    review: Zone,
    working: Zone,
    closed: ClosedZone,
    empty: gtk4::Label,
    unreachable: RowColumn,
    rows: RefCell<HashMap<AgentKey, Rc<AgentRow>>>,
    items: RefCell<HashMap<AppItemKey, Rc<AppItemRow>>>,
    marks: AppMarks,
    usage: UsageLine,
    /// The menu a right click opens on any row.
    row_menu: Rc<RowMenu>,
    /// The options an Answer button opens on any row.
    answers: Rc<AnswerMenu>,
    handler: AgentsPanelHandler,
    drawn: RefCell<Option<AgentsPanelView>>,
}

impl AgentsPanel {
    /// A sidebar whose menus and details open on `layer`.
    pub(crate) fn new(layer: &OverlayLayer, handler: AgentsPanelHandler) -> Rc<Self> {
        let notice = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-notice"])
            .build();
        let needs = Zone::new(ZoneMark::None, "agents-zone-needs");
        let review = Zone::new(ZoneMark::None, "agents-zone-review");
        let working = Zone::new(ZoneMark::WorkingDot, "agents-zone-working");
        let closed = ClosedZone::new(&handler);
        let empty = gtk4::Label::builder()
            .label("No agents yet. Run `mimux agents install` once, then start Claude Code or Codex in a tab.")
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-empty"])
            .build();
        let unreachable = RowColumn::new("agents-unreachable-hosts");
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .css_classes(["agents-zones"])
            .build();
        column.append(&needs.root);
        column.append(&review.root);
        column.append(&working.root);
        column.append(&empty);
        column.append(&closed.root);
        column.append(&unreachable);
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vexpand(true)
            .child(&column)
            .build();
        let usage = UsageLine::new(layer);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .width_request(PANEL_WIDTH_MIN_PX)
            .css_classes(["agents-panel"])
            .build();
        root.append(&notice);
        root.append(&scroller);
        root.append(usage.widget());
        Rc::new(Self {
            root,
            scroller,
            notice,
            needs,
            review,
            working,
            closed,
            empty,
            unreachable,
            rows: RefCell::default(),
            items: RefCell::default(),
            marks: AppMarks::default(),
            usage,
            row_menu: Rc::new(RowMenu::new(layer, handler.clone())),
            answers: Rc::new(AnswerMenu::new(layer, handler.clone())),
            handler,
            drawn: RefCell::new(None),
        })
    }

    /// Draws `view`.
    pub(crate) fn show(self: &Rc<Self>, view: &AgentsPanelView) {
        let drawn = self.drawn.borrow();
        let previous = drawn.as_ref();
        if previous.is_some_and(|drawn| panel_content(drawn) == panel_content(view)) {
            return;
        }
        show_text(&self.notice, view.notice.as_deref());
        self.usage.show(&view.usage);
        let animate = previous.is_some();
        let detailed = view.agent_rows == SidebarAgentRows::Detailed;
        set_class(&self.root, "detailed", detailed);
        set_class(&self.root, "compact", !detailed);
        if previous.is_none_or(|drawn| {
            drawn.agent_rows != view.agent_rows
                || drawn.subagent_mark != view.subagent_mark
                || drawn.needing_owner != view.needing_owner
                || drawn.to_review != view.to_review
                || drawn.working != view.working
                || drawn.closed != view.closed
        }) {
            self.show_rows(view, animate);
        }
        self.needs.show(match view.needing_owner.len() {
            0 => None,
            1 => Some("1 needs you".to_owned()),
            count => Some(format!("{count} need you")),
        });
        self.review
            .show(count_heading(view.to_review.len(), "to review"));
        self.working
            .show(count_heading(view.working.len(), "working"));
        self.closed.show(
            view.closed.len(),
            view.closed_open,
            view.closed_search.as_ref(),
        );
        self.empty.set_visible(view.active() == 0);
        if previous.is_none_or(|drawn| drawn.unreachable != view.unreachable) {
            self.unreachable.clear();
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
        }
        drop(drawn);
        self.drawn.replace(Some(AgentsPanelView {
            usage: view.usage.clone(),
            needing_owner: view.needing_owner.clone(),
            to_review: view.to_review.clone(),
            working: view.working.clone(),
            closed: view.closed.clone(),
            closed_open: view.closed_open,
            closed_search: view.closed_search.clone(),
            unreachable: view.unreachable.clone(),
            notice: view.notice.clone(),
            resume: None,
            agent_rows: view.agent_rows,
            subagent_mark: view.subagent_mark,
        }));
    }

    /// Updates each shown agent's and item's row in place, adds and removes rows, and puts each in
    /// its zone in the view's order.
    fn show_rows(self: &Rc<Self>, view: &AgentsPanelView, animate: bool) {
        let keys: HashSet<_> = view.rows().map(|row| &row.key).collect();
        let mut rows = self.rows.borrow_mut();
        rows.retain(|key, row| {
            let keep = keys.contains(key);
            if !keep {
                self.row_menu.close_for(key);
                self.answers.close_for(key);
                row.leave();
            }
            keep
        });
        let keys: HashSet<_> = view.items().map(|row| &row.key).collect();
        let mut items = self.items.borrow_mut();
        items.retain(|key, row| {
            let keep = keys.contains(key);
            if !keep {
                row.leave();
            }
            keep
        });
        let look = RowLook {
            rows: view.agent_rows,
            subagent_mark: view.subagent_mark,
        };
        let mut previous: Option<gtk4::Widget> = None;
        for entry in &view.needing_owner {
            let widget = match entry {
                NeedsYouRow::Agent(row_view) => self.show_agent_row(
                    &mut rows,
                    row_view,
                    look,
                    (&self.needs.rows, previous.as_ref()),
                    animate,
                ),
                NeedsYouRow::Item(item_view) => {
                    self.show_app_item_row(&mut items, item_view, previous.as_ref(), animate)
                }
            };
            previous = Some(widget);
        }
        let zones = [
            (&self.review.rows, &view.to_review),
            (&self.working.rows, &view.working),
            (&self.closed.rows, &view.closed),
        ];
        for (container, zone) in zones {
            let mut previous: Option<gtk4::Widget> = None;
            for row_view in zone {
                previous = Some(self.show_agent_row(
                    &mut rows,
                    row_view,
                    look,
                    (container, previous.as_ref()),
                    animate,
                ));
            }
        }
        self.marks
            .retain(&view.items().map(|row| &row.key.app).collect());
    }

    /// Shows `row_view`'s agent in `container` after `previous`, returning its row's widget.
    fn show_agent_row(
        self: &Rc<Self>,
        rows: &mut HashMap<AgentKey, Rc<AgentRow>>,
        row_view: &AgentRowView,
        look: RowLook,
        (container, previous): (&RowColumn, Option<&gtk4::Widget>),
        animate: bool,
    ) -> gtk4::Widget {
        let row = rows.get(&row_view.key).cloned().unwrap_or_else(|| {
            let row = AgentRow::new(&self.handler, Rc::downgrade(self));
            rows.insert(row_view.key.clone(), Rc::clone(&row));
            row
        });
        row.place(container, previous, animate);
        row.show(row_view, look, &self.handler, &self.answers);
        self.row_menu.follow(row_view);
        self.answers.follow(row_view);
        row.widget().clone().upcast()
    }

    fn show_app_item_row(
        &self,
        items: &mut HashMap<AppItemKey, Rc<AppItemRow>>,
        item_view: &AppItemRowView,
        previous: Option<&gtk4::Widget>,
        animate: bool,
    ) -> gtk4::Widget {
        let row = items.get(&item_view.key).cloned().unwrap_or_else(|| {
            let row = AppItemRow::new(&self.handler);
            items.insert(item_view.key.clone(), Rc::clone(&row));
            row
        });
        row.place(&self.needs.rows, previous, animate);
        row.show(item_view, &self.marks);
        row.widget().clone().upcast()
    }

    /// Scrolls to `key`'s row and lights it for a moment, so the owner finds it among the rest.
    pub(crate) fn reveal(&self, key: &AgentKey) {
        let Some(row) = self.rows.borrow().get(key).cloned() else {
            return;
        };
        if let Some(viewport) = self.scroller.child().and_downcast::<gtk4::Viewport>() {
            viewport.scroll_to(row.widget(), None);
        }
        row.frame.reveal();
    }
}

/// The Resume surface updates independently from the rows and usage line.
fn panel_content(view: &AgentsPanelView) -> impl PartialEq + '_ {
    let AgentsPanelView {
        usage,
        needing_owner,
        to_review,
        working,
        closed,
        closed_open,
        closed_search,
        unreachable,
        notice,
        resume: _,
        agent_rows,
        subagent_mark,
    } = view;
    (
        usage,
        needing_owner,
        to_review,
        working,
        closed,
        closed_open,
        closed_search,
        unreachable,
        notice,
        agent_rows,
        subagent_mark,
    )
}

impl SlotPanel for AgentsPanel {
    fn widget(&self) -> gtk4::Widget {
        self.root.clone().upcast()
    }

    fn closing(&self) {
        self.row_menu.menu.close();
        self.answers.close();
        self.usage.close_details();
    }
}

/// Beside the sidebar that holds `widget`, at `widget`'s height, so a panel opened from a row or
/// the foot lies over the terminal rather than the sidebar's glass.
fn beside_sidebar(widget: &impl IsA<gtk4::Widget>) -> Option<PanelAnchor> {
    let widget = widget.upcast_ref::<gtk4::Widget>();
    let sidebar = std::iter::successors(Some(widget.clone()), gtk4::Widget::parent)
        .find(|ancestor| ancestor.has_css_class("agents-panel"))?;
    let top = widget.compute_point(&sidebar, &gtk4::graphene::Point::zero())?;
    Some(PanelAnchor::beside(&sidebar, PanelSide::Right).starting_at(f64::from(top.y())))
}

/// Such as `3 working`, or `None` for an empty zone.
fn count_heading(count: usize, name: &str) -> Option<String> {
    (count > 0).then(|| format!("{count} {name}"))
}

/// What a zone's heading shows before its words.
#[derive(Clone, Copy, Eq, PartialEq)]
enum ZoneMark {
    None,
    /// The dot that says the zone's agents are at work. It stays still, because an endless CSS
    /// animation restyles the window on every frame at any focus.
    WorkingDot,
}

/// A zone of rows under a small, dim heading that counts them, which hides with its zone.
struct Zone {
    root: gtk4::Box,
    heading: gtk4::Label,
    rows: RowColumn,
}

impl Zone {
    fn new(mark: ZoneMark, class: &str) -> Self {
        let heading_line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(7)
            .css_classes(["agents-zone-heading"])
            .build();
        if mark == ZoneMark::WorkingDot {
            heading_line.append(
                &gtk4::Box::builder()
                    .valign(gtk4::Align::Center)
                    .css_classes(["agents-zone-working-dot"])
                    .build(),
            );
        }
        let heading = gtk4::Label::new(None);
        heading_line.append(&heading);
        let rows = RowColumn::new("agents-zone-rows");
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["agents-zone", class])
            .build();
        root.append(&heading_line);
        root.append(&rows);
        Self {
            root,
            heading,
            rows,
        }
    }

    /// Shows the zone under `heading`, or hides it without one.
    fn show(&self, heading: Option<String>) {
        self.root.set_visible(heading.is_some());
        if let Some(heading) = heading {
            self.heading.set_label(&heading);
        }
    }
}

/// The newest closed threads, or what the search above them found, under a heading that counts
/// them and opens or folds them.
struct ClosedZone {
    root: gtk4::Box,
    disclosure: gtk4::Image,
    heading: gtk4::Label,
    revealer: gtk4::Revealer,
    search: gtk4::SearchEntry,
    /// Says that the search runs, found nothing, or failed.
    status: gtk4::Label,
    rows: RowColumn,
    more: gtk4::Button,
}

impl ClosedZone {
    fn new(handler: &AgentsPanelHandler) -> Self {
        let disclosure = gtk4::Image::builder()
            .icon_name("pan-end-symbolic")
            .pixel_size(12)
            .css_classes(["agents-closed-disclosure"])
            .build();
        let heading = gtk4::Label::new(None);
        let line = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(5)
            .build();
        line.append(&disclosure);
        line.append(&heading);
        let toggle = gtk4::Button::builder()
            .child(&line)
            .halign(gtk4::Align::Start)
            .css_classes(["flat", "agents-zone-heading", "agents-closed-toggle"])
            .build();
        let toggled = handler.clone();
        toggle.connect_clicked(move |_| toggled(AgentsPanelCommand::ToggleClosed));
        let search = gtk4::SearchEntry::builder()
            .placeholder_text("Search closed threads")
            .max_width_chars(1)
            .css_classes(["agents-closed-search"])
            .build();
        let searched = handler.clone();
        search.connect_search_changed(move |entry| {
            searched(AgentsPanelCommand::SearchClosed(entry.text().to_string()));
        });
        let status = gtk4::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agents-closed-status"])
            .build();
        let rows = RowColumn::new("agents-zone-rows");
        let more = gtk4::Button::builder()
            .label("Show more")
            .halign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["flat", "agents-closed-more"])
            .build();
        let asked = handler.clone();
        more.connect_clicked(move |_| asked(AgentsPanelCommand::MoreClosed));
        let list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .build();
        list.append(&search);
        list.append(&status);
        list.append(&rows);
        list.append(&more);
        let revealer = gtk4::Revealer::builder()
            .child(&list)
            .transition_type(gtk4::RevealerTransitionType::SlideDown)
            .transition_duration(duration_ms(ROW_MOTION_DURATION))
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["agents-zone", "agents-zone-closed"])
            .build();
        root.append(&toggle);
        root.append(&revealer);
        Self {
            root,
            disclosure,
            heading,
            revealer,
            search,
            status,
            rows,
            more,
        }
    }

    fn show(&self, count: usize, open: bool, search: Option<&ClosedSearchView>) {
        self.root.set_visible(count > 0 || search.is_some());
        self.heading.set_label(&match search {
            None => format!("Closed ({count})"),
            Some(_) => format!("Closed ({count} found)"),
        });
        // Typing leads the view, which takes the words only where the owner is not typing.
        if let Some(search) = search
            && !self.search.has_focus()
            && self.search.text() != search.query
        {
            self.search.set_text(&search.query);
        }
        let status = search.map(|search| &search.status);
        show_text(
            &self.status,
            match status {
                None | Some(ClosedSearchStatus::Found { none: false, .. }) => None,
                Some(ClosedSearchStatus::Searching) => Some("Searching…"),
                Some(ClosedSearchStatus::Found { none: true, .. }) => {
                    Some("No closed thread matches")
                }
                Some(ClosedSearchStatus::Failed(message)) => Some(message.as_str()),
            },
        );
        let more = match status {
            Some(ClosedSearchStatus::Found { more, .. }) => *more,
            None | Some(ClosedSearchStatus::Searching | ClosedSearchStatus::Failed(_)) => {
                ClosedSearchMore::None
            }
        };
        self.more.set_visible(more != ClosedSearchMore::None);
        self.more.set_sensitive(more == ClosedSearchMore::Available);
        self.disclosure.set_icon_name(Some(if open {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
        if self.revealer.reveals_child() != open {
            self.revealer.set_reveal_child(open);
        }
    }
}

/// The line every row starts with: its session, where that runs, and its time, and on a thread to
/// review the quiet ✓ that closes it.
struct RowTop {
    root: gtk4::Box,
    session: gtk4::Label,
    host: gtk4::Label,
    maker: gtk4::Box,
    maker_shown: Cell<Option<AgentHarness>>,
    /// The running subagents' marks after the maker's, while the trail is the chosen mark.
    trail: SubagentTrail,
    pin: gtk4::Image,
    stale: gtk4::Label,
    /// The title beside the session, on a one-line row.
    inline_title: gtk4::Label,
    /// Holds the time at the line's end where no inline title does.
    push: gtk4::Box,
    /// The time, in a pill tinted with the row's state.
    elapsed_pill: gtk4::Box,
    elapsed_icon: gtk4::Image,
    elapsed: gtk4::Label,
    close: gtk4::Button,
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
            .css_classes(["agent-maker"])
            .build();
        let pin = gtk4::Image::builder()
            .icon_name("view-pin-symbolic")
            .pixel_size(12)
            .tooltip_text("Pinned")
            .visible(false)
            .css_classes(["agent-pin"])
            .build();
        let stale = gtk4::Label::builder()
            .label("stale")
            .visible(false)
            .css_classes(["agent-stale"])
            .build();
        let inline_title = line_label("agent-inline-title");
        inline_title.set_hexpand(true);
        let push = gtk4::Box::builder().hexpand(true).build();
        let elapsed_icon = gtk4::Image::builder()
            .pixel_size(ELAPSED_ICON_PX)
            .valign(gtk4::Align::Center)
            .visible(false)
            .css_classes(["agent-elapsed-icon"])
            .build();
        let elapsed = gtk4::Label::builder()
            .ellipsize(gtk4::pango::EllipsizeMode::End)
            .css_classes(["agent-elapsed"])
            .build();
        let elapsed_pill = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(4)
            .valign(gtk4::Align::Center)
            .css_classes(["agent-elapsed-pill"])
            .build();
        elapsed_pill.append(&elapsed_icon);
        elapsed_pill.append(&elapsed);
        let close = gtk4::Button::builder()
            .child(
                &gtk4::Image::builder()
                    .icon_name("object-select-symbolic")
                    .pixel_size(CLOSE_ICON_PX)
                    .build(),
            )
            .valign(gtk4::Align::Center)
            .tooltip_text("Close")
            .visible(false)
            .css_classes(["flat", "agent-close"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        root.append(&session);
        root.append(&host);
        root.append(&maker);
        let trail = SubagentTrail::new();
        root.append(&trail.root);
        root.append(&pin);
        root.append(&stale);
        root.append(&inline_title);
        root.append(&push);
        root.append(&elapsed_pill);
        root.append(&close);
        Self {
            root,
            session,
            host,
            maker,
            maker_shown: Cell::default(),
            trail,
            pin,
            stale,
            inline_title,
            push,
            elapsed_pill,
            elapsed_icon,
            elapsed,
            close,
        }
    }

    fn show(&self, view: &AgentRowView, lines: &AgentRowLines<'_>) {
        self.session.set_label(view.session.name().as_ref());
        self.session.set_tooltip_text(Some(&view.title));
        let host = view.session.host();
        self.host.set_label(host.map_or_default(AsRef::as_ref));
        self.host.set_visible(host.is_some());
        self.show_maker(view);
        self.pin.set_visible(view.pinned);
        self.stale
            .set_visible(view.freshness == AgentRowFreshness::Stale);
        self.stale.set_tooltip_text(
            host.map(|host| format!("{host} isn't connected, so this is the last it reported"))
                .as_deref(),
        );
        self.elapsed.set_label(&view.elapsed);
        self.show_elapsed_tone(view.elapsed_tone());
        self.inline_title.set_label(&view.title);
        self.inline_title.set_tooltip_text(Some(&view.title));
        let inline = lines.title == AgentRowTitle::Inline;
        self.inline_title.set_visible(inline);
        self.push.set_visible(!inline);
        self.close.set_visible(lines.close_button);
        self.close.set_sensitive(!view.reviewing);
    }

    fn show_elapsed_tone(&self, tone: AgentElapsedTone) {
        let tone_class = elapsed_tone_class(tone);
        for class in ELAPSED_TONE_CLASSES {
            set_class(&self.elapsed_pill, class, class == tone_class);
        }
        let icon = match tone {
            AgentElapsedTone::Working => Some("media-playback-start-symbolic"),
            AgentElapsedTone::Done => Some("object-select-symbolic"),
            AgentElapsedTone::Waiting | AgentElapsedTone::Errored | AgentElapsedTone::Plain => None,
        };
        self.elapsed_icon.set_icon_name(icon);
        self.elapsed_icon.set_visible(icon.is_some());
    }

    /// Shows the agent's maker's mark.
    fn show_maker(&self, view: &AgentRowView) {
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

/// One of a row's lines below its first: its text, cut short where the sidebar ends, which the
/// row's task can end.
struct RowLine {
    root: gtk4::Box,
    label: gtk4::Label,
}

impl RowLine {
    fn new(class: &str) -> Self {
        let label = line_label(class);
        label.set_hexpand(true);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .visible(false)
            .build();
        root.append(&label);
        Self { root, label }
    }

    /// Shows `text` on the line, or hides the line without it.
    fn show(&self, text: Option<&str>) {
        self.label.set_label(text.unwrap_or_default());
        self.label.set_tooltip_text(text);
        self.root.set_visible(text.is_some());
    }
}

/// The questions a finished turn asks, lit amber below a row's other lines, one label each:
/// its kind's tag, its text, and a choice's options.
struct RowQuestions {
    root: gtk4::Box,
}

/// Lines of one question the row shows; its tooltip holds the rest.
const ROW_QUESTION_LINES_MAX: i32 = 4;

impl RowQuestions {
    fn new() -> Self {
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(4)
            .visible(false)
            .css_classes(["agent-turn-questions"])
            .build();
        Self { root }
    }

    fn show(&self, questions: &[AgentRowQuestion]) {
        while let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }
        for question in questions {
            self.root.append(&question_label(question));
        }
        self.root.set_visible(!questions.is_empty());
    }
}

fn question_label(question: &AgentRowQuestion) -> gtk4::Label {
    let mut markup = format!(
        "<span foreground=\"#ffcf85\" weight=\"bold\">{}</span>  {}",
        question.kind.label(),
        gtk4::glib::markup_escape_text(&question.text)
    );
    let mut tooltip = question.text.clone();
    if !question.options.is_empty() {
        let options = question.options.join(" · ");
        let _ = write!(
            markup,
            "\n<span alpha=\"75%\">{}</span>",
            gtk4::glib::markup_escape_text(&options)
        );
        tooltip.push('\n');
        tooltip.push_str(&question.options.join("\n"));
    }
    gtk4::Label::builder()
        .use_markup(true)
        .label(markup)
        .tooltip_text(tooltip)
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(ROW_QUESTION_LINES_MAX)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .xalign(0.0)
        .css_classes(["agent-turn-question"])
        .build()
}

/// A Detailed row's first task at the end of one of its lines, as context the row's click passes
/// through.
struct RowTask {
    label: gtk4::Label,
}

impl RowTask {
    fn new() -> Self {
        // At the line's foot, where its text sits within a pixel of the line's own: baseline
        // alignment would also tighten the line's margin above.
        let label = gtk4::Label::builder()
            .valign(gtk4::Align::End)
            .visible(false)
            .css_classes(["agent-task"])
            .build();
        Self { label }
    }

    /// Ends `line` with `task`, or hides the task's label without a task.
    fn show(&self, task: Option<(&AgentLinkedTask, &gtk4::Box)>) {
        let Some((task, line)) = task else {
            self.label.set_visible(false);
            return;
        };
        if self.label.parent().as_ref() != Some(line.upcast_ref()) {
            if let Some(parent) = self.label.parent().and_downcast::<gtk4::Box>() {
                parent.remove(&self.label);
            }
            line.append(&self.label);
        }
        self.label.set_label(task.id.as_ref());
        self.label.set_tooltip_text(Some(&match &task.title {
            Some(title) => format!("{} {title}", task.id),
            None => task.id.to_string(),
        }));
        self.label.set_visible(true);
    }
}

/// What a waiting or failed agent asks, with its answers.
struct RowAsk {
    root: gtk4::Box,
    detail: gtk4::Label,
    notice: gtk4::Label,
    typed: gtk4::Label,
    answers: gtk4::Box,
}

impl RowAsk {
    fn new() -> Self {
        let detail = ask_detail_label(ASK_LINES_MAX);
        let notice = notice_label();
        let typed = gtk4::Label::builder()
            .label(format!(
                "{ANSWER_TYPED_NOTE}; finish it in the agent's terminal"
            ))
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .css_classes(["agent-typed"])
            .build();
        let answers = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .css_classes(["agent-answers"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .build();
        root.append(&detail);
        root.append(&notice);
        root.append(&typed);
        root.append(&answers);
        Self {
            root,
            detail,
            notice,
            typed,
            answers,
        }
    }

    /// Shows what `view` asks. Its answers redraw only when they change from `drawn`'s, so the
    /// pointer keeps its button.
    fn show(
        &self,
        view: &AgentRowView,
        drawn: Option<&AgentRowView>,
        handler: &AgentsPanelHandler,
        options: &Rc<AnswerMenu>,
    ) {
        self.root.set_visible(view.ask.is_some());
        let Some(ask) = &view.ask else {
            return;
        };
        self.detail.set_label(&ask.detail);
        self.detail.set_tooltip_text(Some(&ask.detail));
        self.detail.set_visible(!ask.detail.is_empty());
        set_class(&self.detail, "command", ask.detail_is_command);
        show_text(&self.notice, ask.notice.as_deref());
        self.typed.set_visible(ask.answer_typed);
        self.answers
            .set_visible(!ask.answers.is_empty() || ask.answer_typed);
        set_class(&self.answers, "answering", ask.answering);
        let unchanged = drawn.is_some_and(|drawn| {
            drawn.revision == view.revision
                && drawn.ask.as_ref().is_some_and(|drawn| {
                    drawn.answers == ask.answers && drawn.answer_typed == ask.answer_typed
                })
        });
        if unchanged {
            return;
        }
        while let Some(child) = self.answers.first_child() {
            self.answers.remove(&child);
        }
        append_answers(&self.answers, view, ask, handler, options);
    }
}

/// A row's content, for agents' and apps' items' rows alike. A row moves at once: it leaves its
/// zone as soon as it goes and shows at its new place as soon as it comes, fading in there, while
/// the rows around it close up without motion, so the zones' layout never waits on an animation.
struct RowFrame {
    root: gtk4::Box,
    /// The fade in that marks where the row came to.
    settling: Rc<RowMark>,
    /// The light that marks the row the owner asked to find.
    revealing: Rc<RowMark>,
}

impl RowFrame {
    /// A row of `mark` beside its `lines`, one below another, carrying `classes` after the row's
    /// own. It takes the pointer cursor, since clicking a row acts on it.
    fn new(mark: &gtk4::Widget, lines: &[&gtk4::Widget], classes: &[&str]) -> Self {
        mark.add_css_class("agent-mark");
        mark.set_valign(gtk4::Align::Start);
        let column = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .hexpand(true)
            .build();
        for line in lines {
            column.append(*line);
        }
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(10)
            .css_classes(["agent-row"])
            .build();
        for class in classes {
            root.add_css_class(class);
        }
        root.append(mark);
        root.append(&column);
        root.set_cursor_from_name(Some("pointer"));
        Self {
            settling: RowMark::new(&root, "moved", ROW_MOTION_DURATION),
            revealing: RowMark::new(&root, "revealed", ROW_REVEALED_DURATION),
            root,
        }
    }

    /// Puts the row after `previous` in `container`; a row that arrives fades in when `animate`.
    fn place(&self, container: &RowColumn, previous: Option<&gtk4::Widget>, animate: bool) {
        let arrives = self.root.parent().as_ref() != Some(container.upcast_ref());
        container.place(&self.root, previous);
        if arrives && animate {
            self.settle();
        }
    }

    /// Fades the row in where it stands, as it does after it arrives or a pin moves it. The fade
    /// is a CSS animation, which ends fully shown even when the row is not drawn meanwhile.
    fn settle(&self) {
        self.settling.mark();
    }

    /// Lights the row for a moment, so the owner finds it among the rest; lighting it again
    /// starts the moment over.
    fn reveal(&self) {
        self.revealing.mark();
    }

    /// Takes the row out of its zone.
    fn leave(&self) {
        self.root.unparent();
    }
}

/// One agent's row, which keeps its widgets while the agent stays in the list.
struct AgentRow {
    frame: RowFrame,
    mark: ContextRing,
    top: RowTop,
    title: RowLine,
    activity: RowLine,
    task: RowTask,
    questions: RowQuestions,
    ask: RowAsk,
    notice: gtk4::Label,
    view: RefCell<Option<AgentRowView>>,
    look: Cell<Option<RowLook>>,
}

/// How the settings picker asked rows to show: how much they say, and how they mark their running
/// subagents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct RowLook {
    rows: SidebarAgentRows,
    subagent_mark: SidebarSubagentMark,
}

impl AgentRow {
    fn new(handler: &AgentsPanelHandler, panel: Weak<AgentsPanel>) -> Rc<Self> {
        let mark = ContextRing::new();
        let top = RowTop::new();
        let title = RowLine::new("agent-title");
        let activity = RowLine::new("agent-activity");
        let task = RowTask::new();
        let questions = RowQuestions::new();
        let ask = RowAsk::new();
        let notice = notice_label();
        let frame = RowFrame::new(
            mark.widget(),
            &[
                top.root.upcast_ref(),
                title.root.upcast_ref(),
                activity.root.upcast_ref(),
                questions.root.upcast_ref(),
                ask.root.upcast_ref(),
                notice.upcast_ref(),
            ],
            &[],
        );
        let row = Rc::new(Self {
            frame,
            mark,
            top,
            title,
            activity,
            task,
            questions,
            ask,
            notice,
            view: RefCell::default(),
            look: Cell::default(),
        });
        row.connect(handler, panel);
        row
    }

    fn widget(&self) -> &gtk4::Box {
        &self.frame.root
    }

    fn place(&self, container: &RowColumn, previous: Option<&gtk4::Widget>, animate: bool) {
        self.frame.place(container, previous, animate);
    }

    fn leave(&self) {
        self.frame.leave();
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
        context.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let (Some(row), Some(panel)) = (row.upgrade(), panel.upgrade()) else {
                return;
            };
            if let Some(view) = row.view.borrow().as_ref() {
                panel.row_menu.open(view, row.widget(), x, y);
            }
        });
        self.frame.root.add_controller(context);
        let row = Rc::downgrade(self);
        let close_handler = handler.clone();
        self.top.close.connect_clicked(move |_| {
            let command = row.upgrade().and_then(|row| {
                row.view
                    .borrow()
                    .as_ref()
                    .map(|view| AgentsPanelCommand::Close {
                        key: view.key.clone(),
                        revision: view.revision,
                    })
            });
            if let Some(command) = command {
                close_handler(command);
            }
        });
    }

    fn session(&self) -> Option<HostSession> {
        self.view.borrow().as_ref().map(|view| view.session.clone())
    }

    /// Draws `view` as `look` shows rows; a question's options open in `answers`.
    fn show(
        &self,
        view: &AgentRowView,
        look: RowLook,
        handler: &AgentsPanelHandler,
        answers: &Rc<AnswerMenu>,
    ) {
        if self.look.get() == Some(look)
            && let Some(drawn) = self.view.borrow_mut().as_mut()
        {
            if drawn.elapsed != view.elapsed {
                self.top.elapsed.set_label(&view.elapsed);
                drawn.elapsed.clone_from(&view.elapsed);
            }
            if drawn == view {
                return;
            }
        }
        let root = &self.frame.root;
        let state = state_class(view.state);
        for class in STATE_CLASSES {
            set_class(root, class, class == state);
        }
        let zone = zone_class(view.zone);
        for class in ZONE_CLASSES {
            set_class(root, class, class == zone);
        }
        set_class(root, "stale", view.freshness == AgentRowFreshness::Stale);
        set_class(
            root,
            "stopped",
            view.state == AgentState::Done(Some(AgentTurnEnding::Aborted)),
        );
        let lines = view.lines(look.rows);
        let marked = |chosen| {
            view.subagents
                .as_ref()
                .filter(|_| look.subagent_mark == chosen)
        };
        self.mark.show_with_orbit(
            view.project.icon(),
            view.project.color(),
            view.context_percent,
            marked(SidebarSubagentMark::Orbit).map(|subagents| {
                (
                    OrbitMarks::new(view.harness, subagents.count),
                    subagents.summary.as_str(),
                )
            }),
        );
        self.top
            .trail
            .show(view.harness, marked(SidebarSubagentMark::Trail));
        self.mark
            .widget()
            .set_valign(if lines.title == AgentRowTitle::Inline {
                gtk4::Align::Center
            } else {
                gtk4::Align::Start
            });
        self.top.show(view, &lines);
        self.title
            .show((lines.title == AgentRowTitle::Below).then_some(view.title.as_str()));
        self.activity.show(lines.activity);
        self.task.show(lines.task.map(|task| {
            let line = match task.line {
                AgentTaskLine::Title => &self.title.root,
                AgentTaskLine::Activity => &self.activity.root,
            };
            (task.task, line)
        }));
        if self
            .view
            .borrow()
            .as_ref()
            .map(|drawn| drawn.lines(look.rows).questions)
            != Some(lines.questions)
        {
            self.questions.show(lines.questions);
        }
        self.ask
            .show(view, self.view.borrow().as_ref(), handler, answers);
        show_text(
            &self.notice,
            view.notice.as_deref().filter(|_| view.ask.is_none()),
        );
        let moved = self
            .view
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.pinned != view.pinned);
        if moved {
            self.frame.settle();
        }
        self.view.replace(Some(view.clone()));
        self.look.set(Some(look));
    }
}

/// What a card asks, wrapped over at most `lines` lines; its tooltip holds the rest.
fn ask_detail_label(lines: i32) -> gtk4::Label {
    gtk4::Label::builder()
        .wrap(true)
        .wrap_mode(gtk4::pango::WrapMode::WordChar)
        .lines(lines)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .xalign(0.0)
        .css_classes(["agent-ask-detail"])
        .build()
}

/// Says on a row why the last thing asked of it failed, while it shows a reason.
fn notice_label() -> gtk4::Label {
    gtk4::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .visible(false)
        .css_classes(["agent-notice"])
        .build()
}

/// Shows `text` on `label`, or hides the label without it.
fn show_text(label: &gtk4::Label, text: Option<&str>) {
    label.set_label(text.unwrap_or_default());
    label.set_visible(text.is_some());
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

/// Draws a waiting or failed agent's answers into `answers`: short ones side by side, a
/// question's options, which read as sentences, behind one Answer button that opens them in
/// `options`, and for a question whose answer was typed, Open terminal, which opens its session.
fn append_answers(
    answers: &gtk4::Box,
    row: &AgentRowView,
    ask: &AgentAskView,
    handler: &AgentsPanelHandler,
    options: &Rc<AnswerMenu>,
) {
    let command = |answer: &AgentAnswer| AgentsPanelCommand::Answer {
        key: row.key.clone(),
        revision: row.revision,
        answer: answer.clone(),
    };
    if ask.answer_typed {
        let button = gtk4::Button::builder()
            .label("Open terminal")
            .css_classes(["agent-answer", "primary"])
            .build();
        let command = AgentsPanelCommand::Open(row.session.clone());
        let handler = handler.clone();
        button.connect_clicked(move |_| handler(command.clone()));
        answers.append(&button);
        return;
    }
    let has_options = ask
        .answers
        .iter()
        .any(|choice| matches!(choice.answer, AgentAnswer::Option(_)));
    if has_options {
        let question = AnsweredQuestion {
            key: row.key.clone(),
            revision: row.revision,
        };
        let choices: Vec<(String, AgentsPanelCommand)> = ask
            .answers
            .iter()
            .map(|choice| (choice.label.clone(), command(&choice.answer)))
            .collect();
        let button = gtk4::Button::builder()
            .label("Answer")
            .css_classes(["agent-answer", "primary"])
            .build();
        let options = Rc::downgrade(options);
        button.connect_clicked(move |button| {
            if let Some(options) = options.upgrade() {
                options.open(button, &question, &choices);
            }
        });
        answers.append(&button);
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

/// The question a row asked at a revision, which its options answer.
#[derive(Clone, PartialEq)]
struct AnsweredQuestion {
    key: AgentKey,
    revision: AgentActivityRevision,
}

/// A question's options beside the Answer button that opened them, sentences stacked to wrap;
/// choosing one answers and closes them. They close once their row leaves or asks something else,
/// since the button they lie beside is gone by then.
struct AnswerMenu {
    menu: ContextMenu,
    handler: AgentsPanelHandler,
    opened: RefCell<Option<AnsweredQuestion>>,
}

impl AnswerMenu {
    fn new(layer: &OverlayLayer, handler: AgentsPanelHandler) -> Self {
        let menu = ContextMenu::new(layer, &["agent-answer-options"]);
        menu.panel()
            .widget()
            .set_width_request(ANSWERS_PANEL_WIDTH_PX);
        Self {
            menu,
            handler,
            opened: RefCell::default(),
        }
    }

    /// Opens `choices`, each an option's label and its answer to `question`, beside `button`.
    fn open(
        &self,
        button: &gtk4::Button,
        question: &AnsweredQuestion,
        choices: &[(String, AgentsPanelCommand)],
    ) {
        self.opened.replace(Some(question.clone()));
        self.menu.clear();
        for (label, command) in choices {
            let label = gtk4::Label::builder()
                .label(label)
                .wrap(true)
                .wrap_mode(gtk4::pango::WrapMode::WordChar)
                .max_width_chars(ANSWER_WIDTH_CHARS_MAX)
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["menu-label"])
                .build();
            let option = gtk4::Button::builder()
                .child(&label)
                .css_classes(["flat", "menu-item", "agent-answer-option"])
                .build();
            let handler = self.handler.clone();
            let menu = self.menu.panel().downgrade();
            let command = command.clone();
            option.connect_clicked(move |_| {
                menu.close();
                handler(command.clone());
            });
            self.menu.append_item(&option);
        }
        if let Some(anchor) = beside_sidebar(button) {
            self.menu.open(anchor.toggled_by(button));
        }
    }

    /// Closes the options when they answer what `view`'s row asked before.
    fn follow(&self, view: &AgentRowView) {
        let outdated = self.opened.borrow().as_ref().is_some_and(|question| {
            question.key == view.key && (question.revision != view.revision || view.ask.is_none())
        });
        if outdated {
            self.close();
        }
    }

    /// Closes the options when they opened on `key`'s row, which leaves the sidebar.
    fn close_for(&self, key: &AgentKey) {
        let opened_on = self
            .opened
            .borrow()
            .as_ref()
            .is_some_and(|question| question.key == *key);
        if opened_on {
            self.close();
        }
    }

    fn close(&self) {
        self.menu.close();
        self.opened.replace(None);
    }
}

/// The menu a right click on a row opens: pin or unpin its session, close, reopen, or resume
/// its thread, and open a shell in its working directory. One menu serves every row, filled for the
/// row it opens on.
struct RowMenu {
    menu: ContextMenu,
    handler: AgentsPanelHandler,
    /// The row the menu opened on.
    opened: RefCell<Option<AgentKey>>,
    review: RefCell<Option<MenuReview>>,
}

struct MenuReview {
    action: AgentReviewAction,
    revision: AgentActivityRevision,
    button: gtk4::Button,
}

impl RowMenu {
    fn new(layer: &OverlayLayer, handler: AgentsPanelHandler) -> Self {
        Self {
            menu: ContextMenu::new(layer, &["agent-row-menu"]),
            handler,
            opened: RefCell::default(),
            review: RefCell::default(),
        }
    }

    /// Opens at `(x, y)` in `row`, its row's widget, with the choices `view` offers.
    fn open(&self, view: &AgentRowView, row: &impl IsA<gtk4::Widget>, x: f64, y: f64) {
        self.menu.clear();
        self.review.replace(None);
        self.opened.replace(Some(view.key.clone()));
        self.item(
            "view-pin-symbolic",
            if view.pinned { "Unpin" } else { "Pin to top" },
            AgentsPanelCommand::TogglePin(view.session.clone()),
        );
        if let Some(action) = view.review_action() {
            let (icon, label, command) = match action {
                AgentReviewAction::Close => (
                    "object-select-symbolic",
                    "Close",
                    AgentsPanelCommand::Close {
                        key: view.key.clone(),
                        revision: view.revision,
                    },
                ),
                AgentReviewAction::Reopen => (
                    "edit-undo-symbolic",
                    "Reopen",
                    AgentsPanelCommand::Reopen(view.key.clone()),
                ),
            };
            self.review.replace(Some(MenuReview {
                action,
                revision: view.revision,
                button: self.item(icon, label, command),
            }));
        }
        self.follow(view);
        if view.resumable {
            self.item(
                "media-playback-start-symbolic",
                "Resume…",
                AgentsPanelCommand::AskResume(view.key.clone()),
            );
        }
        if let Some(directory) = &view.working_directory {
            self.item(
                "utilities-terminal-symbolic",
                "Open shell in working directory",
                AgentsPanelCommand::OpenShell {
                    session: view.session.clone(),
                    directory: directory.clone(),
                },
            );
        }
        self.menu
            .open(PanelAnchor::at_point(row, x, y, PanelSide::Below));
    }

    /// Follows `view`'s row while the menu is open on it: its review item waits while a review
    /// saves, and the menu closes once the review it offered no longer applies.
    fn follow(&self, view: &AgentRowView) {
        let opened_on = self
            .opened
            .borrow()
            .as_ref()
            .is_some_and(|key| key == &view.key);
        if !opened_on {
            return;
        }
        if let Some(review) = self.review.borrow().as_ref() {
            if view.review_action() == Some(review.action) && view.revision == review.revision {
                review.button.set_sensitive(!view.reviewing);
            } else {
                self.menu.close();
            }
        }
    }

    /// Closes the menu when it is open on `key`'s row, which leaves the sidebar.
    fn close_for(&self, key: &AgentKey) {
        let opened_on = self
            .opened
            .borrow()
            .as_ref()
            .is_some_and(|opened| opened == key);
        if opened_on {
            self.menu.close();
            self.opened.replace(None);
        }
    }

    fn item(&self, icon: &str, label: &str, command: AgentsPanelCommand) -> gtk4::Button {
        let button = menu_item(icon, label, None);
        let handler = self.handler.clone();
        let menu = self.menu.panel().downgrade();
        button.connect_clicked(move |_| {
            menu.close();
            handler(command.clone());
        });
        self.menu.append_item(&button);
        button
    }
}

const fn state_class(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Waiting => "waiting",
        AgentState::Done(_) => "done",
        AgentState::Errored => "errored",
        AgentState::Ended(_) => "ended",
    }
}

const fn elapsed_tone_class(tone: AgentElapsedTone) -> &'static str {
    match tone {
        AgentElapsedTone::Working => "tone-working",
        AgentElapsedTone::Waiting => "tone-waiting",
        AgentElapsedTone::Errored => "tone-errored",
        AgentElapsedTone::Done => "tone-done",
        AgentElapsedTone::Plain => "tone-plain",
    }
}

const fn zone_class(zone: AgentZone) -> &'static str {
    match zone {
        AgentZone::NeedsYou => "zone-needs",
        AgentZone::ToReview => "zone-review",
        AgentZone::Working => "zone-working",
        AgentZone::Closed => "zone-closed",
    }
}
