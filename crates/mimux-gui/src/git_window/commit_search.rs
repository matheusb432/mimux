//! Finds commits on a project's checked-out branch, by message or hash within optional local
//! time bounds, and opens the one chosen in its own tab.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk4::glib;
use gtl_models::diffs::CommitId;
use gtl_wire::viewer::{
    ViewerCommitSummary,
    commit_search::{OpenViewerCommit, SearchViewerCommits, ViewerCommitSearchScope},
    projects::ViewerProject,
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::{
    commit_time::parse_range,
    labels::{error_text, relative_date, short_commit},
};

use super::controller::Controller;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(180);
const QUERY_BYTES_MAX: usize = 256;

pub(super) struct Finder {
    dialog: libadwaita::Dialog,
    query: gtk4::SearchEntry,
    from: gtk4::Entry,
    until: gtk4::Entry,
    status: gtk4::Label,
    results: gtk4::ListBox,
    scope: ViewerCommitSearchScope,
    generation: Cell<u64>,
    found: RefCell<Vec<ViewerCommitSummary>>,
    opening: Cell<bool>,
}

/// Opens the finder on `project`'s active branch, listing its recent commits at once.
pub(super) fn open_for_project(controller: &Rc<Controller>, project: &ViewerProject) -> Rc<Finder> {
    let dialog = libadwaita::Dialog::new();
    dialog.set_title(&format!("Find commits · {}", project.name));
    dialog.set_content_width(560);
    dialog.set_content_height(640);
    let query = gtk4::SearchEntry::new();
    query.set_placeholder_text(Some("Message or hash"));
    let bounds = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let from = gtk4::Entry::new();
    from.set_placeholder_text(Some("From, such as 2026-10-04 09:00"));
    from.set_hexpand(true);
    let until = gtk4::Entry::new();
    until.set_placeholder_text(Some("Until"));
    until.set_hexpand(true);
    bounds.append(&from);
    bounds.append(&until);
    let hint = gtk4::Label::new(Some("Local time; either bound can be empty."));
    hint.add_css_class("dim-label");
    hint.add_css_class("caption");
    hint.set_xalign(0.0);
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.add_css_class("dim-label");
    let results = gtk4::ListBox::new();
    results.add_css_class("boxed-list");
    results.set_selection_mode(gtk4::SelectionMode::None);
    let scrolled = gtk4::ScrolledWindow::builder()
        .child(&results)
        .vexpand(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .build();
    let content = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    for widget in [
        query.upcast_ref::<gtk4::Widget>(),
        bounds.upcast_ref(),
        hint.upcast_ref(),
        status.upcast_ref(),
        scrolled.upcast_ref(),
    ] {
        content.append(widget);
    }
    let view = libadwaita::ToolbarView::new();
    view.add_top_bar(&libadwaita::HeaderBar::new());
    view.set_content(Some(&content));
    dialog.set_child(Some(&view));
    let finder = Rc::new(Finder {
        dialog,
        query,
        from,
        until,
        status,
        results,
        scope: ViewerCommitSearchScope::ActiveBranch(project.path.clone()),
        generation: Cell::new(0),
        found: RefCell::default(),
        opening: Cell::new(false),
    });
    connect(&finder, controller);
    finder.dialog.present(Some(controller.window_widget()));
    finder.query.grab_focus();
    search(&finder, controller);
    finder
}

impl Finder {
    /// Whether the latest search answered.
    pub(super) fn settled(&self) -> bool {
        !self.status.text().starts_with("Searching")
    }
}

fn connect(finder: &Rc<Finder>, controller: &Rc<Controller>) {
    let weak_controller = Rc::downgrade(controller);
    let weak = Rc::downgrade(finder);
    let soon = move || {
        if let (Some(finder), Some(controller)) = (weak.upgrade(), weak_controller.upgrade()) {
            search_soon(&finder, &controller);
        }
    };
    let changed = soon.clone();
    finder.query.connect_search_changed(move |_| changed());
    for entry in [&finder.from, &finder.until] {
        let changed = soon.clone();
        entry.connect_activate(move |_| changed());
    }
    let weak_controller = Rc::downgrade(controller);
    let weak = Rc::downgrade(finder);
    finder.query.connect_activate(move |_| {
        if let (Some(finder), Some(controller)) = (weak.upgrade(), weak_controller.upgrade()) {
            let first = finder
                .found
                .borrow()
                .first()
                .map(|commit| commit.id.clone());
            if let Some(id) = first {
                open(&finder, &controller, id);
            }
        }
    });
}

fn search_soon(finder: &Rc<Finder>, controller: &Rc<Controller>) {
    let generation = finder.generation.get() + 1;
    finder.generation.set(generation);
    finder.status.set_text("Searching commits…");
    let weak = Rc::downgrade(finder);
    let weak_controller = Rc::downgrade(controller);
    glib::timeout_add_local_once(SEARCH_DEBOUNCE, move || {
        if let (Some(finder), Some(controller)) = (weak.upgrade(), weak_controller.upgrade())
            && finder.generation.get() == generation
        {
            search(&finder, &controller);
        }
    });
}

fn search(finder: &Rc<Finder>, controller: &Rc<Controller>) {
    let generation = finder.generation.get() + 1;
    finder.generation.set(generation);
    let time_range = match parse_range(
        &finder.from.text(),
        &finder.until.text(),
        &jiff::tz::TimeZone::system(),
    ) {
        Ok(range) => range,
        Err(error) => {
            finder.status.set_text(&error.to_string());
            show(finder, controller, &[]);
            return;
        }
    };
    let mut query = finder.query.text().to_string();
    while query.len() > QUERY_BYTES_MAX {
        query.pop();
    }
    let request = SearchViewerCommits {
        scope: finder.scope.clone(),
        query,
        time_range,
    };
    finder.status.set_text("Searching commits…");
    let weak = Rc::downgrade(finder);
    controller.request(
        move |mut client| async move { client.search_commits(request).await },
        move |controller, result| {
            let Some(finder) = weak.upgrade() else {
                return;
            };
            if finder.generation.get() != generation {
                return;
            }
            match result {
                Ok(found) => {
                    let shown = found.commits.len() as u64;
                    let count = match found.total_matches {
                        0 => "No matching commits. Try a shorter query, a commit hash, or a wider time range.".to_owned(),
                        total if total > shown => format!("{shown} of {total} matches"),
                        1 => "1 match".to_owned(),
                        total => format!("{total} matches"),
                    };
                    let branch = found
                        .branch
                        .map_or_else(String::new, |branch| format!(" on {branch}"));
                    finder.status.set_text(&format!("{count}{branch}"));
                    show(&finder, controller, &found.commits);
                    finder.found.replace(found.commits);
                }
                Err(error) => finder.status.set_text(&error_text(&error)),
            }
        },
    );
}

fn show(finder: &Rc<Finder>, controller: &Rc<Controller>, commits: &[ViewerCommitSummary]) {
    while let Some(row) = finder.results.first_child() {
        finder.results.remove(&row);
    }
    let now = jiff::Timestamp::now();
    for commit in commits {
        let row = libadwaita::ActionRow::new();
        row.set_title(&glib::markup_escape_text(&commit.subject));
        let id = commit.id.to_string();
        row.set_subtitle(&format!(
            "{} · {}",
            short_commit(&id),
            relative_date(&commit.committed_at, now)
        ));
        row.set_activatable(true);
        row.set_tooltip_text(Some(&format!("{}\n{id}", commit.subject)));
        let weak = Rc::downgrade(finder);
        let weak_controller = Rc::downgrade(controller);
        let commit_id = commit.id.clone();
        row.connect_activated(move |_| {
            if let (Some(finder), Some(controller)) = (weak.upgrade(), weak_controller.upgrade()) {
                open(&finder, &controller, commit_id.clone());
            }
        });
        finder.results.append(&row);
    }
}

fn open(finder: &Rc<Finder>, controller: &Rc<Controller>, id: CommitId) {
    if finder.opening.replace(true) {
        return;
    }
    let request = OpenViewerCommit {
        scope: finder.scope.clone(),
        id,
    };
    let weak = Rc::downgrade(finder);
    controller.request(
        move |mut client| async move { client.open_commit(request).await },
        move |controller, result| {
            let Some(finder) = weak.upgrade() else {
                return;
            };
            finder.opening.set(false);
            match result {
                Ok(opened) => {
                    finder.dialog.close();
                    controller.open_tab(opened.tab_id);
                }
                Err(error) => finder.status.set_text(&error_text(&error)),
            }
        },
    );
}
