//! The Commits sidebar: the shown tab's commits, newest first, which select the diff of one
//! commit, with more loaded on demand, the Modified files toggle, and a commit search within the
//! snapshot or across the active branch.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::glib;
use gtl_models::diffs::{CommitId, CommitTimeRange};
use gtl_wire::viewer::{
    CommitSelectionAction, ViewerActiveView, ViewerCommitSelection, ViewerCommitSummary,
    ViewerTabRequest, ViewerViewSource,
    commit_search::{OpenViewerCommit, SearchViewerCommits, ViewerCommitSearchScope},
    make_commit_selection_action,
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::labels::{error_text, relative_date, short_commit};

use super::{diff_page::DiffPage, on, segmented::Segmented};

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(180);

pub(super) struct CommitsSidebar {
    root: gtk4::Box,
    modified: gtk4::ToggleButton,
    search_toggle: gtk4::ToggleButton,
    search_box: gtk4::Box,
    query: gtk4::SearchEntry,
    scope: Segmented,
    status: gtk4::Label,
    list: gtk4::ListBox,
    more: gtk4::Button,
    page: Weak<DiffPage>,
    view: RefCell<Option<Box<ViewerActiveView>>>,
    results: RefCell<Option<Vec<ViewerCommitSummary>>>,
    generation: Cell<u64>,
    syncing: Cell<bool>,
}

impl CommitsSidebar {
    pub(super) fn new(page: Weak<DiffPage>) -> Rc<Self> {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.add_css_class("git-sidebar");
        root.set_size_request(240, -1);
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
        let title = gtk4::Label::new(Some("Commits"));
        title.add_css_class("heading");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let search_toggle = gtk4::ToggleButton::new();
        search_toggle.set_icon_name("system-search-symbolic");
        search_toggle.set_tooltip_text(Some("Find commits"));
        search_toggle.add_css_class("flat");
        let modified = gtk4::ToggleButton::new();
        modified.set_icon_name("document-edit-symbolic");
        modified.set_tooltip_text(Some("Modified files: show uncommitted changes"));
        modified.add_css_class("flat");
        header.append(&title);
        header.append(&search_toggle);
        header.append(&modified);
        let search_box = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        search_box.set_visible(false);
        let query = gtk4::SearchEntry::new();
        query.set_placeholder_text(Some("Message or hash"));
        let scope = Segmented::from_labels(&["This snapshot", "Active branch"]);
        scope.set_tooltip_text(Some("Search scope"));
        search_box.append(&query);
        search_box.append(scope.widget());
        let status = gtk4::Label::new(None);
        status.add_css_class("dim-label");
        status.set_xalign(0.0);
        status.set_wrap(true);
        let list = gtk4::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk4::SelectionMode::None);
        let more = gtk4::Button::with_label("Load more");
        more.add_css_class("flat");
        let content = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        content.append(&list);
        content.append(&more);
        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&content)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        root.append(&header);
        root.append(&search_box);
        root.append(&status);
        root.append(&scrolled);
        let sidebar = Rc::new(Self {
            root,
            modified,
            search_toggle,
            search_box,
            query,
            scope,
            status,
            list,
            more,
            page,
            view: RefCell::default(),
            results: RefCell::default(),
            generation: Cell::new(0),
            syncing: Cell::new(false),
        });
        sidebar.connect();
        sidebar
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.more.connect_clicked(move |_| {
            if let Some(sidebar) = weak.upgrade()
                && let Some(page) = sidebar.page.upgrade()
            {
                page.load_more_commits();
            }
        });
        let weak = Rc::downgrade(self);
        self.modified.connect_toggled(move |toggle| {
            if let Some(sidebar) = weak.upgrade()
                && !sidebar.syncing.get()
                && let Some(page) = sidebar.page.upgrade()
                && let Some(controller) = page.page_controller()
            {
                page.show_modified_files(&controller, toggle.is_active());
            }
        });
        let search_toggled = on(Rc::downgrade(self), Self::search_toggled);
        self.search_toggle
            .connect_toggled(move |_| search_toggled());
        let weak = Rc::downgrade(self);
        self.query.connect_search_changed(move |_| {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.search_soon();
            }
        });
        let weak = Rc::downgrade(self);
        self.scope.connect_selected_notify(move |_| {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.search();
            }
        });
        let weak = Rc::downgrade(self);
        self.query.connect_stop_search(move |_| {
            if let Some(sidebar) = weak.upgrade() {
                sidebar.search_toggle.set_active(false);
            }
        });
    }

    fn search_toggled(self: &Rc<Self>) {
        let searching = self.search_toggle.is_active();
        self.search_box.set_visible(searching);
        if searching {
            self.query.grab_focus();
            self.search_soon();
        } else {
            self.close_search();
        }
    }

    /// Shows the view's commits, or the search's results while it searches.
    pub(super) fn show(&self, page: &DiffPage, view: &ViewerActiveView) {
        let same_tab = self
            .view
            .borrow()
            .as_ref()
            .is_some_and(|shown| shown.identity.tab_id == view.identity.tab_id);
        self.view.replace(Some(Box::new(view.clone())));
        if !same_tab && self.search_toggle.is_active() {
            self.search_toggle.set_active(false);
        }
        self.syncing.set(true);
        self.modified.set_active(view.modified_files);
        self.modified
            .set_sensitive(view.source == ViewerViewSource::Repository);
        self.syncing.set(false);
        if self.results.borrow().is_some() {
            self.render_results();
            return;
        }
        let commits = page.commits();
        let (more, loading, error) = page.commit_paging();
        self.render_commits(&commits, &view.commit_selection);
        self.more.set_visible(more || error.is_some());
        self.more.set_sensitive(!loading);
        self.more.set_label(if error.is_some() {
            "Retry"
        } else if loading {
            "Loading commits…"
        } else {
            "Load more"
        });
        self.status
            .set_visible(error.is_some() || commits.is_empty());
        self.status
            .set_text(error.as_deref().unwrap_or(if commits.is_empty() {
                "No commits"
            } else {
                ""
            }));
    }

    fn render_commits(&self, commits: &[ViewerCommitSummary], selection: &ViewerCommitSelection) {
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        let now = jiff::Timestamp::now();
        for commit in commits {
            let selected =
                matches!(selection, ViewerCommitSelection::Ready { id } if *id == commit.id);
            let pending =
                matches!(selection, ViewerCommitSelection::Pending { id } if *id == commit.id);
            self.list
                .append(&self.commit_row(commit, selected, pending, now, false));
        }
    }

    fn commit_row(
        &self,
        commit: &ViewerCommitSummary,
        selected: bool,
        pending: bool,
        now: jiff::Timestamp,
        from_branch: bool,
    ) -> gtk4::ListBoxRow {
        let body = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
        let subject = gtk4::Label::new(Some(&commit.subject));
        subject.set_xalign(0.0);
        subject.set_wrap(true);
        subject.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
        subject.set_lines(2);
        subject.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        let id = commit.id.to_string();
        let meta = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let short = gtk4::Label::new(Some(short_commit(&id)));
        short.add_css_class("accent");
        short.add_css_class("monospace");
        let date = gtk4::Label::new(Some(&relative_date(&commit.committed_at, now)));
        date.add_css_class("dim-label");
        date.set_tooltip_text(Some(&commit.committed_at.display_minute()));
        meta.append(&short);
        meta.append(&date);
        if commit.is_merge {
            let merge = gtk4::Label::new(Some("merge"));
            merge.add_css_class("git-pill");
            meta.append(&merge);
        }
        body.append(&subject);
        body.append(&meta);
        let row = gtk4::ListBoxRow::new();
        row.set_child(Some(&body));
        row.set_tooltip_text(Some(&format!(
            "{}\n{id}",
            commit
                .body
                .trim_end()
                .lines()
                .next()
                .map_or(commit.subject.as_str(), |_| commit.body.trim_end())
        )));
        if selected {
            row.add_css_class("git-selected");
        }
        row.set_sensitive(!pending);
        let gesture = gtk4::GestureClick::new();
        let page = self.page.clone();
        let commit_id = commit.id.clone();
        gesture.connect_released(move |_, _, _, _| {
            if let Some(page) = page.upgrade() {
                choose_commit(&page, commit_id.clone(), from_branch);
            }
        });
        row.add_controller(gesture);
        row
    }

    fn search_soon(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(SEARCH_DEBOUNCE, move || {
            if let Some(sidebar) = weak.upgrade()
                && sidebar.generation.get() == generation
            {
                sidebar.search();
            }
        });
    }

    fn search(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let Some(view) = self.view.borrow().clone() else {
            return;
        };
        let Some(controller) = self.page.upgrade().and_then(|page| page.page_controller()) else {
            return;
        };
        let branch = self.scope.selected() == 1;
        let query = self.query.text().to_string();
        if !branch && query.trim().is_empty() {
            self.results.replace(None);
            if let Some(page) = self.page.upgrade() {
                self.show(&page, &view);
            }
            return;
        }
        let request = SearchViewerCommits {
            scope: if branch {
                ViewerCommitSearchScope::ActiveBranchSnapshot(view.identity)
            } else {
                ViewerCommitSearchScope::Snapshot(view.identity)
            },
            query: truncate_bytes(&query, 256),
            time_range: CommitTimeRange::default(),
        };
        self.status.set_visible(true);
        self.status.set_text("Searching commits…");
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.search_commits(request).await },
            move |_, result| {
                let Some(sidebar) = weak.upgrade() else {
                    return;
                };
                if sidebar.generation.get() != generation {
                    return;
                }
                match result {
                    Ok(found) => {
                        let shown = found.commits.len() as u64;
                        sidebar.status.set_text(&match found.total_matches {
                            0 => "No matching commits".to_owned(),
                            total if total > shown => format!("{shown} of {total} matches"),
                            1 => "1 match".to_owned(),
                            total => format!("{total} matches"),
                        });
                        sidebar.results.replace(Some(found.commits));
                        sidebar.render_results();
                    }
                    Err(error) => sidebar.status.set_text(&error_text(&error)),
                }
            },
        );
    }

    fn render_results(&self) {
        let Some(results) = self.results.borrow().clone() else {
            return;
        };
        let selection = self
            .view
            .borrow()
            .as_ref()
            .map_or(ViewerCommitSelection::None, |view| {
                view.commit_selection.clone()
            });
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        let from_branch = self.scope.selected() == 1;
        let now = jiff::Timestamp::now();
        for commit in &results {
            let selected = !from_branch
                && matches!(&selection, ViewerCommitSelection::Ready { id } if *id == commit.id);
            self.list
                .append(&self.commit_row(commit, selected, false, now, from_branch));
        }
        self.more.set_visible(false);
    }

    fn close_search(&self) {
        self.generation.set(self.generation.get() + 1);
        self.results.replace(None);
        self.query.set_text("");
        self.scope.set_selected(0);
        if let (Some(page), Some(view)) = (self.page.upgrade(), self.view.borrow().clone()) {
            self.show(&page, &view);
        }
    }
}

/// Selects `id` in the shown tab, or clears a selection of it; a commit found on the active
/// branch opens in its own tab instead.
pub(super) fn choose_commit(page: &Rc<DiffPage>, id: CommitId, from_branch: bool) {
    let Some(controller) = page.page_controller() else {
        return;
    };
    let Some(shell) = controller.shell() else {
        return;
    };
    let gtl_wire::viewer::ViewerActiveState::Ready { view } = &shell.active else {
        return;
    };
    if from_branch {
        let request = OpenViewerCommit {
            scope: ViewerCommitSearchScope::ActiveBranchSnapshot(view.identity),
            id,
        };
        controller.request(
            move |mut client| async move { client.open_commit(request).await },
            |controller, result| match result {
                Ok(opened) => controller.open_tab(opened.tab_id),
                Err(error) => controller.error(&error),
            },
        );
        return;
    }
    let tab_id = view.identity.tab_id;
    match make_commit_selection_action(&view.commit_selection, tab_id, id) {
        CommitSelectionAction::FetchCommit(request) => {
            controller.request_shell(move |mut client| async move {
                client.select_commit(request).await
            });
        }
        CommitSelectionAction::UnselectCommit => {
            controller.request_shell(move |mut client| async move {
                client
                    .clear_commit_selection(ViewerTabRequest { tab_id })
                    .await
            });
        }
        CommitSelectionAction::NoAction => {}
    }
}

fn truncate_bytes(text: &str, limit: usize) -> String {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
