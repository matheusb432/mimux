use mimux_gui::window_shell::agents::{
    AgentAnswerChoice,
    usage::{UsageAccountState, UsageAccountView, UsageWindowView},
};
use mimux_models::{
    ProjectAppearance, RemoteHost, SessionName,
    agents::{AgentConversationId, AgentTaskId, AgentThreadKey},
};

use super::*;
use crate::overlay_layer::OverlayLayer;

fn row(index: usize, zone: AgentZone) -> AgentRowView {
    let name = format!("fixture-{index}");
    AgentRowView {
        key: AgentKey {
            host: None,
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(name.clone()).unwrap(),
            },
        },
        session: HostSession::local(SessionName::try_new(name).unwrap()),
        zone,
        state: match zone {
            AgentZone::NeedsYou => AgentState::Waiting,
            AgentZone::Working => AgentState::Working,
            AgentZone::ToReview | AgentZone::Closed => AgentState::Done(None),
        },
        revision: AgentActivityRevision::new(1),
        elapsed: "4m".to_owned(),
        context_percent: Some(42),
        activity: "Checking invented fixture data".to_owned(),
        task: None,
        harness: AgentHarness::ClaudeCode,
        title: format!("Synthetic sidebar thread {index}"),
        pinned: false,
        reviewing: false,
        ask: None,
        resumable: false,
        working_directory: None,
        freshness: AgentRowFreshness::Current,
        notice: None,
        subagents: None,
        project: ProjectAppearance::default(),
        questions: Vec::new(),
    }
}

fn view(count: usize) -> AgentsPanelView {
    let mut view = AgentsPanelView {
        unreachable: vec![(
            RemoteHost::try_new("fixture-offline".to_owned()).unwrap(),
            "not connected".to_owned(),
        )],
        agent_rows: SidebarAgentRows::Detailed,
        ..AgentsPanelView::default()
    };
    for index in 0..count {
        let (zone, rows) = match index % 3 {
            0 => (AgentZone::ToReview, &mut view.to_review),
            1 => (AgentZone::Working, &mut view.working),
            _ => (AgentZone::Closed, &mut view.closed),
        };
        rows.push(row(index, zone));
    }
    let window = UsageWindowView {
        kind: "5h",
        percent: 42,
        resets_in: Some("1h 32m".to_owned()),
    };
    view.usage.accounts = (0..4)
        .map(|index| UsageAccountView {
            name: Some(format!("fixture-{index}")),
            harness: AgentHarness::ClaudeCode,
            usage: UsageAccountState::Sampled {
                lead: Some(window.clone()),
                beside: None,
                five_hour: Some(window.clone()),
                seven_day: None,
            },
        })
        .collect();
    view
}

#[test]
#[ignore = "requires GTK on a private display"]
fn updating_rows_preserves_controls_and_moves_the_same_row_between_zones() {
    gtk4::init().unwrap();
    let commands = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&commands);
    let panel = AgentsPanel::new(
        &OverlayLayer::new(),
        Rc::new(move |command| recorded.borrow_mut().push(command)),
    );
    let mut view = view(3);
    let mut waiting = row(3, AgentZone::NeedsYou);
    waiting.ask = Some(AgentAskView {
        detail: "Read synthetic fixture?".to_owned(),
        detail_is_command: false,
        answers: vec![AgentAnswerChoice {
            label: "Allow once".to_owned(),
            answer: AgentAnswer::AllowOnce,
            suggested: true,
        }],
        answer_typed: false,
        notice: None,
        answering: false,
    });
    view.needing_owner.push(NeedsYouRow::Agent(waiting.clone()));
    panel.show(&view);
    let waiting_row = Rc::clone(&panel.rows.borrow()[&waiting.key]);
    let button = waiting_row.ask.answers.first_child().unwrap();
    let unreachable = panel.unreachable.first_child().unwrap();
    let review_key = view.to_review[0].key.clone();
    let review_row = Rc::clone(&panel.rows.borrow()[&review_key]);
    view.rows_mut()
        .for_each(|row| row.elapsed = "5m".to_owned());
    panel.show(&view);
    assert_eq!(waiting_row.ask.answers.first_child(), Some(button.clone()));
    assert_eq!(panel.unreachable.first_child(), Some(unreachable));
    assert_eq!(waiting_row.top.elapsed.label(), "5m");
    review_row.top.close.emit_clicked();
    assert!(matches!(
        commands.borrow().last(),
        Some(AgentsPanelCommand::Close { key, .. }) if key == &review_key
    ));
    let mut closed = view.to_review.remove(0);
    closed.zone = AgentZone::Closed;
    view.closed.insert(0, closed);
    panel.show(&view);
    assert!(Rc::ptr_eq(&panel.rows.borrow()[&review_key], &review_row));
    assert_eq!(
        review_row.widget().parent(),
        Some(panel.closed.rows.clone().upcast())
    );
    assert!(!review_row.top.close.is_visible());
    view.agent_rows = SidebarAgentRows::Compact;
    panel.show(&view);
    assert!(!review_row.title.root.is_visible());
    assert!(review_row.top.inline_title.is_visible());
    view.working.clear();
    panel.show(&view);
    assert_eq!(panel.rows.borrow().len(), view.rows().count());
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_task_ends_the_last_line_and_the_ring_tells_the_context_share() {
    gtk4::init().unwrap();
    let panel = AgentsPanel::new(&OverlayLayer::new(), Rc::new(|_| {}));
    let mut view = view(3);
    view.working[0].task = Some(AgentLinkedTask {
        id: AgentTaskId::try_new("FIX-0001".to_owned()).unwrap(),
        title: None,
    });
    panel.show(&view);
    let row = Rc::clone(&panel.rows.borrow()[&view.working[0].key]);
    let task = row.task.label.clone();
    assert_eq!(task.parent(), Some(row.activity.root.clone().upcast()));
    assert!(task.is_visible());
    let ring_tooltip = || row.mark.widget().tooltip_text();
    assert_eq!(ring_tooltip().as_deref(), Some("42% of context"));
    view.working[0].activity = String::new();
    panel.show(&view);
    assert_eq!(task.parent(), Some(row.title.root.clone().upcast()));
    view.working[0].context_percent = None;
    view.agent_rows = SidebarAgentRows::Compact;
    panel.show(&view);
    assert!(!task.is_visible());
    assert_eq!(ring_tooltip(), None);
}

#[test]
#[ignore = "requires GTK on a private display"]
fn usage_wraps_accounts_when_both_windows_do_not_fit_side_by_side() {
    gtk4::init().unwrap();
    crate::style::load(
        &gdk::Display::default().unwrap(),
        crate::style::ChromeColors::from_config(
            &mimux_models::ghostty::config::GhosttyConfig::default(),
        ),
    );
    let panel = AgentsPanel::new(&OverlayLayer::new(), Rc::new(|_| {}));
    let mut view = view(0);
    view.usage.accounts.truncate(2);
    view.usage.accounts[1].harness = AgentHarness::Codex;
    let window = |kind| {
        Some(UsageWindowView {
            kind,
            percent: 100,
            resets_in: None,
        })
    };
    for account in &mut view.usage.accounts {
        account.usage = UsageAccountState::Sampled {
            lead: window("wk"),
            beside: window("5h"),
            five_hour: window("5h"),
            seven_day: window("wk"),
        };
    }
    panel.show(&view);
    let footer = panel.usage.widget();
    let (minimum, ..) = footer.measure(gtk4::Orientation::Horizontal, -1);
    assert!(minimum <= PANEL_WIDTH_MIN_PX, "usage needs {minimum}px");
    let layout = |width| {
        let height = footer.measure(gtk4::Orientation::Vertical, width).0;
        footer.allocate(width, height, -1, None);
        descendants(footer.upcast_ref())
            .into_iter()
            .filter(|widget| widget.has_css_class("usage-item"))
            .map(|widget| widget.compute_bounds(footer).unwrap())
            .collect::<Vec<_>>()
    };
    for width in [252, 540, PANEL_WIDTH_MIN_PX] {
        let [first, second] = layout(width).try_into().unwrap();
        if width == 540 {
            assert!(first.x() + first.width() <= second.x());
        } else {
            assert!(first.y() + first.height() <= second.y());
        }
    }
    view.usage.accounts.truncate(1);
    panel.show(&view);
    let items = layout(540);
    assert_eq!(items.len(), 1);
    assert!(
        items[0].width() > 270.0,
        "a lone account spans both columns"
    );
}

#[test]
#[ignore = "requires GTK on a private display"]
fn usage_details_follow_each_sample_in_place() {
    gtk4::init().unwrap();
    let layer = OverlayLayer::new();
    let panel = AgentsPanel::new(&layer, Rc::new(|_| {}));
    let mut view = view(3);
    let change_reset = |view: &mut AgentsPanelView, reset: &str| {
        if let UsageAccountState::Sampled {
            lead, five_hour, ..
        } = &mut view.usage.accounts[0].usage
        {
            for window in [lead, five_hour].into_iter().flatten() {
                window.resets_in = Some(reset.to_owned());
            }
        }
    };
    change_reset(&mut view, "1h 31m");
    panel.show(&view);
    layer.set_child(&panel.root);
    let window = gtk4::Window::builder().child(layer.widget()).build();
    window.present();
    panel.usage.root.emit_clicked();
    assert!(panel.usage.details.panel.is_open());
    let first_cell_end = || {
        usage_grid(&panel)
            .unwrap()
            .child_at(1, 1)
            .unwrap()
            .last_child()
            .unwrap()
            .downcast::<gtk4::Label>()
            .unwrap()
    };
    let reset = first_cell_end();
    assert_eq!(reset.label(), "resets in 1h 31m");
    change_reset(&mut view, "1h 30m");
    panel.show(&view);
    assert_eq!(first_cell_end(), reset);
    assert_eq!(reset.label(), "resets in 1h 30m");
    panel.usage.details.panel.close();
    change_reset(&mut view, "1h 29m");
    panel.show(&view);
    panel.usage.root.emit_clicked();
    assert_eq!(reset.label(), "resets in 1h 29m");
    view.usage.accounts[0].usage = UsageAccountState::Unavailable("Usage unavailable");
    panel.show(&view);
    assert_eq!(first_cell_end().label(), "Usage unavailable");
    window.close();
}

#[test]
#[ignore = "requires GTK on a private display"]
fn review_controls_follow_pending_changes_and_dismiss_outdated_actions() {
    gtk4::init().unwrap();
    let layer = OverlayLayer::new();
    let panel = AgentsPanel::new(&layer, Rc::new(|_| {}));
    let mut view = view(3);
    panel.show(&view);
    let row = Rc::clone(&panel.rows.borrow()[&view.to_review[0].key]);
    layer.set_child(&panel.root);
    let window = gtk4::Window::builder().child(layer.widget()).build();
    window.present();
    let menu = Rc::clone(&panel.row_menu);
    menu.open(&view.to_review[0], row.widget(), 0.0, 0.0);
    let close = menu.review.borrow().as_ref().unwrap().button.clone();
    assert!(close.is_sensitive());
    view.to_review[0].reviewing = true;
    panel.show(&view);
    assert!(!row.top.close.is_sensitive());
    assert!(!close.is_sensitive());
    assert!(menu.menu.panel().is_open());
    view.to_review[0].revision = AgentActivityRevision::new(2);
    panel.show(&view);
    assert!(!menu.menu.panel().is_open());
    menu.open(&view.to_review[0], row.widget(), 0.0, 0.0);
    let mut closed = view.to_review.remove(0);
    closed.zone = AgentZone::Closed;
    view.closed.insert(0, closed);
    panel.show(&view);
    assert!(!menu.menu.panel().is_open());
    view.closed_open = true;
    panel.show(&view);
    menu.open(&view.closed[0], row.widget(), 0.0, 0.0);
    let reopen = {
        let review = menu.review.borrow();
        let review = review.as_ref().unwrap();
        assert_eq!(review.action, AgentReviewAction::Reopen);
        review.button.clone()
    };
    assert!(!reopen.is_sensitive());
    view.closed[0].reviewing = false;
    panel.show(&view);
    assert!(reopen.is_sensitive());
    window.close();
}

/// Whether `widget` or one of its descendants is a label reading `text`.
fn holds_label(widget: &gtk4::Widget, text: &str) -> bool {
    if widget
        .downcast_ref::<gtk4::Label>()
        .is_some_and(|label| label.label() == text)
    {
        return true;
    }
    let mut child = widget.first_child();
    while let Some(next) = child {
        if holds_label(&next, text) {
            return true;
        }
        child = next.next_sibling();
    }
    false
}

/// The button among `root`'s descendants whose label reads `text`.
fn button_labeled(root: &gtk4::Widget, text: &str) -> Option<gtk4::Button> {
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(button) = widget.downcast_ref::<gtk4::Button>()
            && holds_label(&widget, text)
        {
            return Some(button.clone());
        }
        if let Some(found) = button_labeled(&widget, text) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_rows_menu_opens_a_shell_in_its_working_directory_when_it_has_one() {
    const SHELL_ITEM: &str = "Open shell in working directory";
    gtk4::init().unwrap();
    let layer = OverlayLayer::new();
    let commands = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&commands);
    let panel = AgentsPanel::new(
        &layer,
        Rc::new(move |command| recorded.borrow_mut().push(command)),
    );
    let mut view = view(3);
    let directory = ProjectPath::try_new("/srv/fixture-0".into()).unwrap();
    view.to_review[0].working_directory = Some(directory.clone());
    panel.show(&view);
    layer.set_child(&panel.root);
    let window = gtk4::Window::builder().child(layer.widget()).build();
    window.present();
    let menu = Rc::clone(&panel.row_menu);
    let row = Rc::clone(&panel.rows.borrow()[&view.to_review[0].key]);
    menu.open(&view.to_review[0], row.widget(), 0.0, 0.0);
    let item = button_labeled(menu.menu.panel().widget().upcast_ref(), SHELL_ITEM).unwrap();
    item.emit_clicked();
    assert!(matches!(
        commands.borrow().last(),
        Some(AgentsPanelCommand::OpenShell { session, directory: opened })
            if session == &view.to_review[0].session && opened == &directory
    ));
    let without = Rc::clone(&panel.rows.borrow()[&view.working[0].key]);
    menu.open(&view.working[0], without.widget(), 0.0, 0.0);
    assert!(button_labeled(menu.menu.panel().widget().upcast_ref(), SHELL_ITEM).is_none());
    window.close();
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_typed_answer_says_its_dialog_is_open_and_opens_the_terminal_to_finish_it() {
    gtk4::init().unwrap();
    let commands = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&commands);
    let panel = AgentsPanel::new(
        &OverlayLayer::new(),
        Rc::new(move |command| recorded.borrow_mut().push(command)),
    );
    let mut view = view(0);
    let mut waiting = row(0, AgentZone::NeedsYou);
    waiting.ask = Some(AgentAskView {
        detail: "Which synthetic fixtures?".to_owned(),
        detail_is_command: false,
        answers: Vec::new(),
        answer_typed: true,
        notice: None,
        answering: false,
    });
    view.needing_owner.push(NeedsYouRow::Agent(waiting.clone()));
    panel.show(&view);
    let row = Rc::clone(&panel.rows.borrow()[&waiting.key]);
    assert!(row.ask.typed.is_visible());
    assert!(row.ask.typed.label().starts_with(ANSWER_TYPED_NOTE));
    let button = row
        .ask
        .answers
        .first_child()
        .and_downcast::<gtk4::Button>()
        .unwrap();
    assert_eq!(button.label().as_deref(), Some("Open terminal"));
    assert!(button.next_sibling().is_none());
    button.emit_clicked();
    assert!(matches!(
        commands.borrow().last(),
        Some(AgentsPanelCommand::Open(session)) if session == &waiting.session
    ));
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_questions_options_close_once_its_row_asks_something_else_or_leaves() {
    gtk4::init().unwrap();
    let layer = OverlayLayer::new();
    let panel = AgentsPanel::new(&layer, Rc::new(|_| {}));
    let mut view = view(3);
    let mut waiting = row(3, AgentZone::NeedsYou);
    waiting.ask = Some(AgentAskView {
        detail: "Which synthetic fixture?".to_owned(),
        detail_is_command: false,
        answers: (0..)
            .zip(["First fixture", "Second fixture"])
            .map(|(index, label)| AgentAnswerChoice {
                label: label.to_owned(),
                answer: AgentAnswer::Option(index),
                suggested: false,
            })
            .collect(),
        answer_typed: false,
        notice: None,
        answering: false,
    });
    let key = waiting.key.clone();
    view.needing_owner.push(NeedsYouRow::Agent(waiting));
    layer.set_child(&panel.root);
    let window = gtk4::Window::builder().child(layer.widget()).build();
    window.present();
    panel.show(&view);
    let options_open = || panel.answers.menu.panel().is_open();
    let press_answer = || {
        let row = Rc::clone(&panel.rows.borrow()[&key]);
        row.ask
            .answers
            .first_child()
            .and_downcast::<gtk4::Button>()
            .unwrap()
            .emit_clicked();
    };
    press_answer();
    assert!(options_open());
    view.rows_mut()
        .for_each(|row| row.elapsed = "5m".to_owned());
    panel.show(&view);
    assert!(options_open());
    for row in view.rows_mut() {
        row.revision = AgentActivityRevision::new(2);
    }
    panel.show(&view);
    assert!(!options_open());
    press_answer();
    assert!(options_open());
    view.needing_owner.clear();
    panel.show(&view);
    assert!(!options_open());
    window.close();
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_row_revealed_again_goes_unlit_for_a_frame_so_its_light_starts_over() {
    gtk4::init().unwrap();
    let layer = OverlayLayer::new();
    let panel = AgentsPanel::new(&layer, Rc::new(|_| {}));
    let view = view(3);
    let key = view.to_review[0].key.clone();
    layer.set_child(&panel.root);
    let window = gtk4::Window::builder().child(layer.widget()).build();
    window.present();
    panel.show(&view);
    let row = panel.rows.borrow()[&key].frame.root.clone();
    run_until(|| row.frame_clock().is_some());
    // GTK restyles a widget in its frame's layout phase, so a class taken off and given back
    // before that phase leaves the running animation as it was.
    let lit_at_layouts: Rc<RefCell<Vec<bool>>> = Rc::default();
    row.frame_clock().unwrap().connect_layout({
        let lit_at_layouts = Rc::clone(&lit_at_layouts);
        let row = row.clone();
        move |_| {
            lit_at_layouts
                .borrow_mut()
                .push(row.has_css_class("revealed"));
        }
    });
    let lit = || lit_at_layouts.borrow().contains(&true);

    lit_at_layouts.borrow_mut().clear();
    panel.reveal(&key);
    run_until(lit);
    assert_eq!(lit_at_layouts.borrow().first(), Some(&true));
    lit_at_layouts.borrow_mut().clear();
    panel.reveal(&key);
    run_until(lit);
    assert_eq!(lit_at_layouts.borrow().first(), Some(&false));
    window.close();
}

/// Runs the main loop until `done`, failing after a few seconds.
fn run_until(done: impl Fn() -> bool) {
    let context = gtk4::glib::MainContext::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "the main loop did not get there in time"
        );
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The grid of the usage details.
fn usage_grid(panel: &AgentsPanel) -> Option<gtk4::Grid> {
    descendants(panel.usage.details.panel.widget().upcast_ref())
        .into_iter()
        .find_map(|widget| widget.downcast::<gtk4::Grid>().ok())
}

fn descendants(widget: &gtk4::Widget) -> Vec<gtk4::Widget> {
    std::iter::successors(widget.first_child(), gtk4::Widget::next_sibling)
        .flat_map(|child| {
            let mut below = descendants(&child);
            below.insert(0, child);
            below
        })
        .collect()
}
