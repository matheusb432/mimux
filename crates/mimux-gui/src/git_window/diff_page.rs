//! The diff page: the git module's tabs, and the active tab's diff between the Files and Commits
//! sidebars, with its toolbar and find bar.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk4::{gdk, glib};
use gtl_client::ViewerClientError;
use gtl_models::{diffs::ExtensionFilter, settings::DiffFilesSort, viewer::ViewerTabId};
use gtl_wire::{
    diff_review::SetDiffFileReviewed,
    viewer::{
        EditSettingsRequest, FieldUpdate, FindViewerDiff, ListViewerCommits,
        SetViewerModifiedFiles, SetViewerPreference, SetViewerTabLive, SetViewerTabPinned,
        ViewerActiveState, ViewerActiveView, ViewerCommitCursor, ViewerCommitPage,
        ViewerCommitSummary, ViewerDiffDensity, ViewerDiffFileId, ViewerDiffLayout,
        ViewerDiffSearchDirection, ViewerDiffSearchMatch, ViewerDiffSearchResult, ViewerLiveCheck,
        ViewerRowSourceState, ViewerShell, ViewerTab, ViewerTabRequest, ViewerTabState,
        ViewerViewIdentity, ViewerViewSource, file_filters::SetViewerFileFilters,
    },
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::{
    copy_text::{CopyRequest, CopySelectionError, clipboard_text, read_selection, selected_text},
    document::{DiffDocument, WindowDemand},
    file_filter::FileFilters,
    labels::{error_text, plural, tab_label, view_title},
    row_window::{LoadedWindow, WindowFailure, load_window},
};

use super::{
    commits_sidebar::CommitsSidebar,
    controller::{Controller, Page},
    diff_canvas::{CanvasEvents, DiffCanvas},
    files_sidebar::FilesSidebar,
    on, push, rename_tab,
    segmented::Segmented,
};

const FIND_DEBOUNCE: Duration = Duration::from_millis(150);
/// Bounds reading a copied selection's text, which may take many requests.
const COPY_TIMEOUT: Duration = Duration::from_secs(60);
const FIND_QUERY_BYTES_MAX: usize = 256;

#[derive(Default)]
struct FindState {
    query: String,
    active: Option<ViewerDiffSearchMatch>,
    status: String,
    /// The files the query matched in the shown view, which the Files filter keeps.
    matched: Option<Vec<ViewerDiffFileId>>,
    generation: u64,
}

#[derive(Default)]
struct CommitPages {
    /// The view the pages belong to.
    tab: Option<ViewerTabId>,
    commits: Vec<ViewerCommitSummary>,
    loading: bool,
    error: Option<String>,
}

impl CommitPages {
    /// Ends a load, adding the commits it found for `identity` that the pages do not hold yet.
    fn add_loaded(
        &mut self,
        identity: &ViewerViewIdentity,
        result: Result<ViewerCommitPage, ViewerClientError>,
    ) {
        self.loading = false;
        match result {
            Ok(more) if more.identity == *identity => {
                let known: HashSet<_> = self
                    .commits
                    .iter()
                    .map(|commit| commit.id.clone())
                    .collect();
                self.commits.extend(
                    more.commits
                        .into_iter()
                        .filter(|commit| !known.contains(&commit.id)),
                );
            }
            Ok(_) => {}
            Err(error) => self.error = Some(error_text(&error)),
        }
    }
}

pub(super) struct DiffPage {
    root: gtk4::Box,
    tab_strip: gtk4::Box,
    states: gtk4::Stack,
    notice: libadwaita::StatusPage,
    notice_retry: gtk4::Button,
    notice_modified: gtk4::Button,
    title: gtk4::Label,
    layout: Segmented,
    density: Segmented,
    fold_all: gtk4::Button,
    live: gtk4::ToggleButton,
    pin: gtk4::ToggleButton,
    close_others: gtk4::Button,
    refresh: gtk4::Button,
    push: gtk4::Button,
    find_bar: gtk4::Revealer,
    find_entry: gtk4::SearchEntry,
    find_status: gtk4::Label,
    canvas: Rc<DiffCanvas>,
    files: Rc<FilesSidebar>,
    commits: Rc<CommitsSidebar>,
    controller: RefCell<Weak<Controller>>,
    shell: RefCell<Option<Rc<ViewerShell>>>,
    filters: RefCell<HashMap<ViewerTabId, FileFilters>>,
    find: RefCell<FindState>,
    commit_pages: RefCell<CommitPages>,
    pending_reviews: RefCell<HashSet<String>>,
    live_failures: RefCell<HashMap<ViewerTabId, String>>,
    rows_loading: Cell<bool>,
    /// Counts connections the row loads ran on, so a load the last disconnection already
    /// forgot cannot cancel or duplicate the loads of the next connection.
    rows_generation: Cell<u64>,
    /// Counts copies, so only the latest one reaches the clipboard.
    copy_generation: Cell<u64>,
    retry_scheduled: Cell<bool>,
    syncing: Cell<bool>,
    all_expanded: Cell<bool>,
}

impl DiffPage {
    pub(super) fn new() -> Rc<Self> {
        Rc::new_cyclic(|page: &Weak<Self>| {
            let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            root.add_css_class("git-diff");
            let tab_strip = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
            tab_strip.add_css_class("git-tab-strip");
            let tab_scroll = gtk4::ScrolledWindow::builder()
                .child(&tab_strip)
                .vscrollbar_policy(gtk4::PolicyType::Never)
                .hscrollbar_policy(gtk4::PolicyType::Automatic)
                .build();
            tab_scroll.add_css_class("git-tab-row");

            let notice = Notice::new();
            let toolbar = Toolbar::new();
            let find = FindBar::new();
            let canvas = DiffCanvas::new();
            let diff = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
            diff.append(&toolbar.root);
            diff.append(&find.bar);
            diff.append(canvas.widget());

            let files = FilesSidebar::new(page.clone());
            let commits = CommitsSidebar::new(page.clone());
            let commits_pane = gtk4::Paned::new(gtk4::Orientation::Horizontal);
            commits_pane.set_start_child(Some(&diff));
            commits_pane.set_end_child(Some(commits.widget()));
            commits_pane.set_resize_end_child(false);
            commits_pane.set_shrink_end_child(false);
            let files_pane = gtk4::Paned::new(gtk4::Orientation::Horizontal);
            files_pane.set_start_child(Some(files.widget()));
            files_pane.set_end_child(Some(&commits_pane));
            files_pane.set_resize_start_child(false);
            files_pane.set_shrink_start_child(false);
            files_pane.set_position(300);

            let states = gtk4::Stack::new();
            states.set_vexpand(true);
            states.add_named(&notice.page, Some("notice"));
            states.add_named(&pending_view(), Some("pending"));
            states.add_named(&files_pane, Some("ready"));
            root.append(&tab_scroll);
            root.append(&states);

            let this = Self {
                root,
                tab_strip,
                states,
                notice: notice.page,
                notice_retry: notice.retry,
                notice_modified: notice.modified,
                title: toolbar.title,
                layout: toolbar.layout,
                density: toolbar.density,
                fold_all: toolbar.fold_all,
                live: toolbar.live,
                pin: toolbar.pin,
                close_others: toolbar.close_others,
                refresh: toolbar.refresh,
                push: toolbar.push,
                find_bar: find.bar,
                find_entry: find.entry,
                find_status: find.status,
                canvas,
                files,
                commits,
                controller: RefCell::default(),
                shell: RefCell::default(),
                filters: RefCell::default(),
                find: RefCell::default(),
                commit_pages: RefCell::default(),
                pending_reviews: RefCell::default(),
                live_failures: RefCell::default(),
                rows_loading: Cell::new(false),
                rows_generation: Cell::new(0),
                copy_generation: Cell::new(0),
                retry_scheduled: Cell::new(false),
                syncing: Cell::new(false),
                all_expanded: Cell::new(true),
            };
            this.connect(
                page,
                &toolbar.find_toggle,
                &find.previous,
                &find.next,
                &find.close,
            );
            this
        })
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn controller(&self) -> Option<Rc<Controller>> {
        self.controller.borrow().upgrade()
    }

    #[expect(clippy::too_many_lines, reason = "one handler per control")]
    fn connect(
        &self,
        page: &Weak<Self>,
        find_toggle: &gtk4::Button,
        find_previous: &gtk4::Button,
        find_next: &gtk4::Button,
        find_close: &gtk4::Button,
    ) {
        let on =
            |action: fn(&Rc<Self>, &Rc<Controller>)| with_page_controller(page.clone(), action);
        let retry = on(Self::refresh_active);
        self.notice_retry.connect_clicked(move |_| retry());
        let refresh = on(Self::refresh_active);
        self.refresh.connect_clicked(move |_| refresh());
        let modified = on(|page, controller| page.show_modified_files(controller, true));
        self.notice_modified.connect_clicked(move |_| modified());
        let live = on(|page, controller| {
            if page.syncing.get() {
                return;
            }
            let Some(tab) = page.active_tab() else {
                return;
            };
            let live = page.live.is_active();
            controller.request_shell(move |mut client| async move {
                client
                    .set_tab_live(SetViewerTabLive {
                        tab_id: tab.id,
                        live,
                    })
                    .await
            });
        });
        self.live.connect_toggled(move |_| live());
        let pin = on(|page, controller| {
            if page.syncing.get() {
                return;
            }
            if let Some(tab) = page.active_tab() {
                set_tab_pinned(controller, &tab, page.pin.is_active());
            }
        });
        self.pin.connect_toggled(move |_| pin());
        let close_others = on(|page, controller| {
            if let Some(tab) = page.active_tab() {
                close_other_tabs(controller, &tab);
            }
        });
        self.close_others.connect_clicked(move |_| close_others());
        let layout = on(|page, controller| {
            if page.syncing.get() {
                return;
            }
            let layout = if page.layout.selected() == 1 {
                ViewerDiffLayout::Split
            } else {
                ViewerDiffLayout::Unified
            };
            controller.request_shell(move |mut client| async move {
                client
                    .set_preference(SetViewerPreference::Layout(layout))
                    .await
            });
        });
        self.layout.connect_selected_notify(move |_| layout());
        let density = on(|page, controller| {
            if page.syncing.get() {
                return;
            }
            let density = if page.density.selected() == 1 {
                ViewerDiffDensity::Full
            } else {
                ViewerDiffDensity::Compact
            };
            controller.request_shell(move |mut client| async move {
                client
                    .set_preference(SetViewerPreference::Density(density))
                    .await
            });
        });
        self.density.connect_selected_notify(move |_| density());
        let fold_all = on(|page, _| {
            let expanded = !page.all_expanded.get();
            page.all_expanded.set(expanded);
            page.canvas.document_mut().set_all_expanded(expanded);
            page.canvas.refresh();
            page.canvas.scroll_to_row(0, 0);
            page.fold_all.set_tooltip_text(Some(if expanded {
                "Collapse all diffs"
            } else {
                "Expand all diffs"
            }));
        });
        self.fold_all.connect_clicked(move |_| fold_all());
        let open_find = on(|page, _| page.open_find());
        find_toggle.connect_clicked(move |_| open_find());
        let close_find = on(|page, _| page.close_find());
        find_close.connect_clicked(move |_| close_find());
        let next =
            on(|page, controller| page.find_step(controller, ViewerDiffSearchDirection::Forward));
        find_next.connect_clicked(move |_| next());
        let previous =
            on(|page, controller| page.find_step(controller, ViewerDiffSearchDirection::Backward));
        find_previous.connect_clicked(move |_| previous());
        let activate =
            on(|page, controller| page.find_step(controller, ViewerDiffSearchDirection::Forward));
        self.find_entry.connect_activate(move |_| activate());
        let changed = on(|page, controller| {
            let query = page.find_entry.text().to_string();
            page.files.set_text_filter(&query);
            page.search_text(controller, &query);
        });
        self.find_entry.connect_search_changed(move |_| changed());
        let stop = on(|page, _| page.close_find());
        self.find_entry.connect_stop_search(move |_| stop());
        let push_clicked = on(|page, controller| {
            if let Some(view) = page.ready_view() {
                push::start(controller, &push::PushSource::View(view.identity));
            }
        });
        self.push.connect_clicked(move |_| push_clicked());

        let rows_page = page.clone();
        let review_page = page.clone();
        let top_page = page.clone();
        let copy_page = page.clone();
        self.canvas.set_events(CanvasEvents {
            rows_needed: Box::new(move || {
                if let Some(page) = rows_page.upgrade() {
                    page.request_rows();
                }
            }),
            review_clicked: Box::new(move |file| {
                if let Some(page) = review_page.upgrade()
                    && let Some(controller) = page.controller()
                {
                    page.toggle_reviewed(&controller, file);
                }
            }),
            top_file_changed: Box::new(move |file| {
                if let Some(page) = top_page.upgrade() {
                    page.files.highlight(file);
                }
            }),
            copy_requested: Box::new(move |request| {
                if let Some(page) = copy_page.upgrade() {
                    page.copy(request);
                }
            }),
        });

        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let key_page = page.clone();
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            key_page
                .upgrade()
                .map_or(glib::Propagation::Proceed, |page| page.key(key, modifiers))
        });
        self.root.add_controller(keys);
    }

    fn key(self: &Rc<Self>, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        let Some(controller) = self.controller() else {
            return glib::Propagation::Proceed;
        };
        let control = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        let alt = modifiers.contains(gdk::ModifierType::ALT_MASK);
        match key {
            gdk::Key::f if control => self.open_find(),
            gdk::Key::Escape if self.find_bar.reveals_child() => self.close_find(),
            gdk::Key::Return | gdk::Key::KP_Enter if self.find_bar.reveals_child() && shift => {
                self.find_step(&controller, ViewerDiffSearchDirection::Backward);
            }
            gdk::Key::Return | gdk::Key::KP_Enter if control => {
                if let Some(view) = self.ready_view() {
                    push::start(&controller, &push::PushSource::View(view.identity));
                }
            }
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab if control => {
                self.step_tab(
                    &controller,
                    if shift || key == gdk::Key::ISO_Left_Tab {
                        -1
                    } else {
                        1
                    },
                );
            }
            gdk::Key::w if control => {
                if let Some(tab) = self.active_tab() {
                    close_tab(&controller, &tab);
                }
            }
            gdk::Key::F2 => {
                if let Some(tab) = self.active_tab() {
                    rename_tab::open(&controller, &tab);
                }
            }
            gdk::Key::b if control && alt => {
                let visible = !self.commits.widget().is_visible();
                self.commits.widget().set_visible(visible);
            }
            gdk::Key::b if control => {
                let visible = !self.files.widget().is_visible();
                self.files.widget().set_visible(visible);
            }
            gdk::Key::r if alt => {
                if let Some(file) = self.canvas.top_file() {
                    self.toggle_reviewed(&controller, file);
                }
            }
            gdk::Key::p if alt => {
                if let Some(tab) = self.active_tab() {
                    set_tab_pinned(&controller, &tab, !tab.pinned);
                }
            }
            gdk::Key::o if alt => {
                if let Some(tab) = self.active_tab() {
                    close_other_tabs(&controller, &tab);
                }
            }
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    }

    // Connection

    pub(super) fn disconnected(&self) {
        self.rows_generation.set(self.rows_generation.get() + 1);
        self.rows_loading.set(false);
        self.canvas.document_mut().cancel_loading();
        self.pending_reviews.borrow_mut().clear();
        self.commit_pages.borrow_mut().loading = false;
    }

    pub(super) fn live_check(self: &Rc<Self>, check: ViewerLiveCheck) {
        let mut failures = self.live_failures.borrow_mut();
        let changed = match check.result {
            Ok(()) => failures.remove(&check.tab_id).is_some(),
            Err(failure) => {
                let text = failure.to_string();
                failures.insert(check.tab_id, text.clone()) != Some(text)
            }
        };
        drop(failures);
        if changed && let Some(shell) = self.shell.borrow().clone() {
            self.show_tabs(&shell);
        }
    }

    // Shell

    pub(super) fn show_shell(
        self: &Rc<Self>,
        controller: &Rc<Controller>,
        shell: &Rc<ViewerShell>,
    ) {
        self.controller.replace(Rc::downgrade(controller));
        self.shell.replace(Some(Rc::clone(shell)));
        self.filters
            .borrow_mut()
            .retain(|tab, _| shell.tabs.iter().any(|open| open.id == *tab));
        self.live_failures
            .borrow_mut()
            .retain(|tab, _| shell.tabs.iter().any(|open| open.id == *tab));
        self.show_tabs(shell);
        self.syncing.set(true);
        self.layout.set_selected(u32::from(
            shell.preferences.render_options.layout == ViewerDiffLayout::Split,
        ));
        self.density.set_selected(u32::from(
            shell.preferences.render_options.density == ViewerDiffDensity::Full,
        ));
        let active = self.active_tab();
        self.live
            .set_active(active.as_ref().is_some_and(|tab| tab.live));
        self.pin
            .set_active(active.as_ref().is_some_and(|tab| tab.pinned));
        self.close_others.set_sensitive(shell.tabs.len() > 1);
        self.live.set_sensitive(active.as_ref().is_some_and(|tab| {
            tab.details
                .as_ref()
                .is_none_or(|details| details.repository.is_some())
        }));
        self.syncing.set(false);
        match &shell.active {
            ViewerActiveState::Empty => {
                self.notice
                    .set_icon_name(Some("document-open-recent-symbolic"));
                self.notice.set_title("No diff is open");
                self.notice.set_description(Some(
                    "Run gtl diff in a repository, or open a project from Projects.",
                ));
                self.notice_retry.set_visible(false);
                self.notice_modified.set_visible(false);
                self.states.set_visible_child_name("notice");
                self.canvas.document_mut().clear();
            }
            ViewerActiveState::Pending { .. } => {
                self.states.set_visible_child_name("pending");
            }
            ViewerActiveState::Broken { failure, .. }
            | ViewerActiveState::Error { failure, .. } => {
                let broken = matches!(shell.active, ViewerActiveState::Broken { .. });
                self.notice.set_icon_name(Some("dialog-warning-symbolic"));
                self.notice.set_title(if broken {
                    "Repository unavailable"
                } else {
                    "Render failed"
                });
                self.notice.set_description(Some(&failure.to_string()));
                self.notice_retry.set_visible(true);
                self.notice_modified.set_visible(broken);
                self.states.set_visible_child_name("notice");
                self.canvas.document_mut().clear();
            }
            ViewerActiveState::Ready { view } => self.show_view(controller, view),
        }
    }

    fn show_tabs(self: &Rc<Self>, shell: &ViewerShell) {
        while let Some(child) = self.tab_strip.first_child() {
            self.tab_strip.remove(&child);
        }
        let active = active_tab_id(shell);
        let failures = self.live_failures.borrow();
        for tab in &shell.tabs {
            let button = self.tab_button(tab, Some(tab.id) == active, failures.get(&tab.id));
            self.tab_strip.append(&button);
        }
    }

    fn tab_button(
        self: &Rc<Self>,
        tab: &ViewerTab,
        active: bool,
        live_failure: Option<&String>,
    ) -> gtk4::Box {
        let container = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        container.add_css_class("git-tab");
        if active {
            container.add_css_class("active");
        }
        let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        match tab.state {
            ViewerTabState::Pending => {
                let spinner = gtk4::Spinner::new();
                spinner.start();
                content.append(&spinner);
            }
            ViewerTabState::Broken | ViewerTabState::Error => {
                let icon = gtk4::Image::from_icon_name("dialog-error-symbolic");
                icon.add_css_class("error");
                content.append(&icon);
            }
            ViewerTabState::Ready => {}
        }
        if tab.live {
            let icon = gtk4::Image::from_icon_name(if live_failure.is_some() {
                "dialog-warning-symbolic"
            } else {
                "media-record-symbolic"
            });
            icon.add_css_class(if live_failure.is_some() {
                "warning"
            } else {
                "git-live"
            });
            icon.set_tooltip_text(Some(live_failure.map_or("Live", String::as_str)));
            content.append(&icon);
        }
        let label = gtk4::Label::new(Some(&tab_label(tab)));
        label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        label.set_max_width_chars(32);
        content.append(&label);
        let select = gtk4::Button::new();
        select.add_css_class("flat");
        select.set_child(Some(&content));
        select.set_tooltip_text(Some(&tab_tooltip(tab)));
        let trailing = if tab.pinned {
            let pin = gtk4::Button::from_icon_name("view-pin-symbolic");
            pin.set_tooltip_text(Some("Unpin tab"));
            pin
        } else {
            let close = gtk4::Button::from_icon_name("window-close-symbolic");
            close.set_tooltip_text(Some("Close tab"));
            close
        };
        trailing.add_css_class("flat");
        trailing.add_css_class("circular");
        container.append(&select);
        container.append(&trailing);

        let weak = Rc::downgrade(self);
        let id = tab.id;
        select.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(controller) = page.controller()
            {
                controller.open_tab(id);
            }
        });
        let weak = Rc::downgrade(self);
        let owned = tab.clone();
        trailing.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(controller) = page.controller()
            {
                unpin_or_close_tab(&controller, &owned);
            }
        });
        container
    }

    pub(super) fn active_tab(&self) -> Option<ViewerTab> {
        let shell = self.shell.borrow().clone()?;
        let active = active_tab_id(&shell)?;
        shell.tabs.iter().find(|tab| tab.id == active).cloned()
    }

    fn ready_view(&self) -> Option<Box<ViewerActiveView>> {
        match &self.shell.borrow().as_ref()?.active {
            ViewerActiveState::Ready { view } => Some(view.clone()),
            _ => None,
        }
    }

    fn show_view(self: &Rc<Self>, controller: &Rc<Controller>, view: &ViewerActiveView) {
        self.states.set_visible_child_name("ready");
        self.title.set_text(&view_title(&view.title));
        self.title.set_tooltip_text(Some(&format!(
            "{}{}{}",
            view.command.lead, view.command.range, view.command.trail
        )));
        let repository = view.source == ViewerViewSource::Repository;
        self.commits.widget().set_visible(repository);
        self.push.set_visible(repository);
        self.update_commit_pages(view);
        self.commits.show(self, view);
        let first_page_missing = {
            let pages = self.commit_pages.borrow();
            pages.commits.is_empty()
                && view.commit_count > 0
                && !pages.loading
                && pages.error.is_none()
        };
        if first_page_missing && repository && view.row_source == ViewerRowSourceState::Ready {
            self.load_more_commits();
        }
        if view.row_source == ViewerRowSourceState::Ready {
            self.show_files(controller, view);
        } else {
            self.canvas.document_mut().clear();
            self.canvas.refresh();
        }
        if let Some(text) = match view.row_source {
            ViewerRowSourceState::Pending => Some("Preparing diff rows…"),
            ViewerRowSourceState::Failed => {
                Some("The diff source is unavailable. Refresh to load it again.")
            }
            ViewerRowSourceState::Ready => None,
        } {
            self.title.set_text(text);
        }
        push::check_availability(controller, self, view);
    }

    /// Shows the view's files the filters keep, in the sidebar and the diff.
    fn show_files(self: &Rc<Self>, controller: &Rc<Controller>, view: &ViewerActiveView) {
        let filters = self.filters_for(view.identity.tab_id);
        let find = self.find.borrow();
        let matched = find.matched.as_deref();
        let sort = controller.shell().map_or(DiffFilesSort::Path, |shell| {
            shell.preferences.diff_files_sort
        });
        let shown = filters.apply(&view.files, matched, sort);
        drop(find);
        let same_view = {
            let document = self.canvas.document();
            document.identity() == Some(&view.identity)
        };
        self.files.show(
            &view.files,
            &shown,
            &filters,
            sort,
            view.extension_filter.as_ref(),
        );
        self.canvas
            .document_mut()
            .set_view(view.identity, view.content_id, shown);
        self.canvas
            .view_changed(view.identity.render_options.layout, same_view);
        self.request_rows();
    }

    fn filters_for(&self, tab: ViewerTabId) -> FileFilters {
        self.filters.borrow().get(&tab).cloned().unwrap_or_default()
    }

    /// Applies the sidebar's local filters to the shown tab.
    pub(super) fn set_filters(self: &Rc<Self>, filters: FileFilters) {
        let (Some(controller), Some(view)) = (self.controller(), self.ready_view()) else {
            return;
        };
        self.filters
            .borrow_mut()
            .insert(view.identity.tab_id, filters);
        self.show_files(&controller, &view);
    }

    pub(super) fn set_files_sort(self: &Rc<Self>, sort: DiffFilesSort) {
        let Some(controller) = self.controller() else {
            return;
        };
        controller.edit_settings(
            EditSettingsRequest {
                diff_files_sort: FieldUpdate::Update(sort),
                ..EditSettingsRequest::default()
            },
            |controller, result| match result {
                Ok(_) => controller.reload_shell(),
                Err(error) => controller.error(&error),
            },
        );
    }

    pub(super) fn set_extension_filter(self: &Rc<Self>, filter: ExtensionFilter) {
        let (Some(controller), Some(tab)) = (self.controller(), self.active_tab()) else {
            return;
        };
        let request = SetViewerFileFilters {
            tab_id: tab.id,
            filter,
        };
        controller.request_then_reload(move |mut client| async move {
            client.set_file_filters(request).await
        });
    }

    pub(super) fn show_file(&self, file: usize) {
        self.canvas.show_file(file);
        self.canvas.focus();
    }

    pub(super) fn show_modified_files(self: &Rc<Self>, controller: &Rc<Controller>, visible: bool) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        let request = SetViewerModifiedFiles {
            tab_id: tab.id,
            visible,
        };
        controller.request_then_reload(move |mut client| async move {
            client.set_modified_files(request).await
        });
    }

    /// Shows the page again after another page was shown.
    pub(super) fn visible_again(self: &Rc<Self>, _controller: &Rc<Controller>) {
        self.request_rows();
    }

    // Tabs

    fn refresh_active(self: &Rc<Self>, controller: &Rc<Controller>) {
        if let Some(tab) = self.active_tab() {
            refresh_tab(controller, tab.id);
        }
    }

    fn step_tab(self: &Rc<Self>, controller: &Rc<Controller>, step: isize) {
        let Some(shell) = self.shell.borrow().clone() else {
            return;
        };
        let count = shell.tabs.len();
        if count == 0 {
            return;
        }
        let current = active_tab_id(&shell)
            .and_then(|active| shell.tabs.iter().position(|tab| tab.id == active))
            .unwrap_or(0);
        let next = (current.cast_signed() + step)
            .rem_euclid(count.cast_signed())
            .cast_unsigned();
        controller.open_tab(shell.tabs[next].id);
    }

    // Rows

    /// Loads the windows the visible rows need, one demand after another, and again while
    /// failed windows wait to retry.
    fn request_rows(self: &Rc<Self>) {
        let Some(controller) = self.controller() else {
            return;
        };
        if self.rows_loading.get() || controller.page() != Page::Diff || !controller.connected() {
            return;
        }
        let demands = self.canvas.take_demands();
        if demands.is_empty() {
            self.schedule_retry();
            return;
        }
        self.rows_loading.set(true);
        let generation = self.rows_generation.get();
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move {
                let mut loaded = Vec::with_capacity(demands.len());
                for demand in demands {
                    let result = load_window(&mut client, &demand).await;
                    loaded.push((demand, result));
                }
                Ok(loaded)
            },
            move |_, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.rows_generation.get() != generation {
                    return;
                }
                page.rows_loading.set(false);
                match result {
                    Ok(loaded) => apply_loaded_windows(&mut page.canvas.document_mut(), loaded),
                    Err(_) => page.canvas.document_mut().cancel_loading(),
                }
                page.canvas.refresh();
                page.request_rows();
            },
        );
    }

    fn schedule_retry(self: &Rc<Self>) {
        let Some(at) = self.canvas.document().next_retry() else {
            return;
        };
        if self.retry_scheduled.replace(true) {
            return;
        }
        let delay = at.saturating_duration_since(Instant::now());
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(delay, move || {
            if let Some(page) = weak.upgrade() {
                page.retry_scheduled.set(false);
                page.request_rows();
            }
        });
    }

    // Review marks

    fn toggle_reviewed(self: &Rc<Self>, controller: &Rc<Controller>, file: usize) {
        let Some(review) = self
            .canvas
            .document()
            .files()
            .get(file)
            .and_then(|summary| summary.review.clone())
        else {
            return;
        };
        let key = format!("{:?}", review.reference);
        if !self.pending_reviews.borrow_mut().insert(key.clone()) {
            return;
        }
        let request = SetDiffFileReviewed {
            file: review.reference,
            reviewed: !review.reviewed,
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.set_diff_file_reviewed(request).await },
            move |controller, result| {
                if let Some(page) = weak.upgrade() {
                    page.pending_reviews.borrow_mut().remove(&key);
                }
                match result {
                    Ok(()) => controller.reload_shell(),
                    Err(error) => controller.error(&error),
                }
            },
        );
    }

    /// Development only: selects every row and copies it, as Ctrl+A and Ctrl+C do.
    pub(super) fn copy_all_rows(self: &Rc<Self>) {
        let rows = self.canvas.document().row_count();
        let selected = self
            .canvas
            .document()
            .selected_rows(0, rows.saturating_sub(1));
        self.copy(CopyRequest {
            rows: selected,
            characters: None,
        });
    }

    /// Development only: the canvas, for the scene to select through.
    pub(super) fn canvas(&self) -> &DiffCanvas {
        &self.canvas
    }

    /// Copies the full source of the requested rows, or of their selected characters, which the
    /// git module reads, so lines longer than the rows it streams copy whole.
    fn copy(self: &Rc<Self>, request: CopyRequest) {
        let Some(controller) = self.controller() else {
            return;
        };
        let Some(identity) = self.canvas.document().identity().copied() else {
            return;
        };
        let with_line_context = controller
            .shell()
            .is_some_and(|shell| shell.preferences.copy_with_line_context);
        let generation = self.copy_generation.get() + 1;
        self.copy_generation.set(generation);
        let weak = Rc::downgrade(self);
        controller.request_for(
            COPY_TIMEOUT,
            move |mut client| async move {
                Ok(
                    read_selection(&mut client, identity, &request.rows, request.sides())
                        .await
                        .map(|files| match &request.characters {
                            Some(characters) => selected_text(&files, characters),
                            None => clipboard_text(&files, with_line_context),
                        }),
                )
            },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.copy_generation.get() != generation {
                    return;
                }
                match result
                    .map_err(CopySelectionError::from)
                    .and_then(|read| read)
                {
                    Ok(text) => page.canvas.widget().clipboard().set_text(&text),
                    Err(CopySelectionError::Client(error)) => controller.error(&error),
                    Err(error) => controller.toast(&error.to_string()),
                }
            },
        );
    }

    // Find

    /// Whether the visible rows arrived, or failed, rather than still loading.
    pub(super) fn rows_settled(&self) -> bool {
        !self.rows_loading.get() && !self.canvas.document().has_loading()
    }

    /// Whether the find bar's search answered.
    pub(super) fn find_settled(&self) -> bool {
        let find = self.find.borrow();
        !find.query.is_empty() && !find.status.is_empty()
    }

    pub(super) fn open_find(&self) {
        self.find_bar.set_reveal_child(true);
        self.find_entry.grab_focus();
    }

    fn close_find(&self) {
        self.find_bar.set_reveal_child(false);
        self.canvas.clear_match();
        self.canvas.focus();
    }

    /// Searches the shown files' rows for `query` after a pause in typing; the Files filter keeps
    /// the files it matched.
    pub(super) fn search_text(self: &Rc<Self>, controller: &Rc<Controller>, query: &str) {
        let generation = {
            let mut find = self.find.borrow_mut();
            find.generation += 1;
            query.clone_into(&mut find.query);
            find.active = None;
            if query.trim().is_empty() {
                find.matched = None;
                find.status.clear();
            }
            find.generation
        };
        if self.find_entry.text() != query {
            self.find_entry.set_text(query);
        }
        if query.trim().is_empty() {
            self.find_status.set_text("");
            self.canvas.clear_match();
            if let Some(view) = self.ready_view() {
                self.show_files(controller, &view);
            }
            return;
        }
        if query.len() > FIND_QUERY_BYTES_MAX {
            self.find_status
                .set_text("Search is limited to 256 UTF-8 bytes.");
            return;
        }
        self.find_status.set_text("Searching…");
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(FIND_DEBOUNCE, move || {
            if let Some(page) = weak.upgrade()
                && page.find.borrow().generation == generation
                && let Some(controller) = page.controller()
            {
                page.run_find(&controller, ViewerDiffSearchDirection::Forward, None);
            }
        });
    }

    fn find_step(
        self: &Rc<Self>,
        controller: &Rc<Controller>,
        direction: ViewerDiffSearchDirection,
    ) {
        if self.find.borrow().query.trim().is_empty() {
            return;
        }
        let anchor = self.find.borrow().active.clone();
        self.run_find(controller, direction, anchor);
    }

    fn run_find(
        self: &Rc<Self>,
        controller: &Rc<Controller>,
        direction: ViewerDiffSearchDirection,
        anchor: Option<ViewerDiffSearchMatch>,
    ) {
        let Some(view) = self.ready_view() else {
            return;
        };
        let filters = FileFilters {
            text: String::new(),
            ..self.filters_for(view.identity.tab_id)
        };
        let sort = controller.shell().map_or(DiffFilesSort::Path, |shell| {
            shell.preferences.diff_files_sort
        });
        let files: Vec<ViewerDiffFileId> = filters
            .apply(&view.files, None, sort)
            .into_iter()
            .map(|file| file.id)
            .collect();
        let (query, generation) = {
            let find = self.find.borrow();
            (find.query.clone(), find.generation)
        };
        let request = FindViewerDiff {
            identity: view.identity,
            files,
            query,
            direction,
            anchor,
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.find_diff(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.find.borrow().generation != generation {
                    return;
                }
                match result {
                    Ok(found) => page.show_found(controller, found),
                    Err(error) => page.find_status.set_text(&error_text(&error)),
                }
            },
        );
    }

    fn show_found(self: &Rc<Self>, controller: &Rc<Controller>, found: ViewerDiffSearchResult) {
        let status = match found.total_matches {
            0 => "No matches".to_owned(),
            total if found.wrapped => {
                format!("{} · wrapped", plural(total, "match", "matches"))
            }
            total => plural(total, "match", "matches"),
        };
        self.find_status.set_text(&status);
        {
            let mut find = self.find.borrow_mut();
            find.matched = Some(found.matched_files);
            find.active.clone_from(&found.active_match);
            find.status = status;
        }
        if let Some(view) = self.ready_view() {
            self.show_files(controller, &view);
        }
        let Some(active) = found.active_match else {
            self.canvas.clear_match();
            return;
        };
        let file = self
            .canvas
            .document()
            .files()
            .iter()
            .position(|file| file.id == active.file);
        if let Some(file) = file {
            self.canvas.show_match(file, active.row_index);
        }
    }

    // Commits

    fn update_commit_pages(&self, view: &ViewerActiveView) {
        let mut pages = self.commit_pages.borrow_mut();
        let same = pages.tab == Some(view.identity.tab_id)
            && pages.commits.len() >= view.commits.len()
            && pages.commits[..view.commits.len()]
                .iter()
                .zip(&view.commits)
                .all(|(held, shown)| held.id == shown.id);
        if !same {
            pages.tab = Some(view.identity.tab_id);
            pages.commits.clone_from(&view.commits);
            pages.error = None;
            pages.loading = false;
        }
        pages.commits.truncate(view.commit_count);
    }

    pub(super) fn commits(&self) -> Vec<ViewerCommitSummary> {
        self.commit_pages.borrow().commits.clone()
    }

    pub(super) fn commit_paging(&self) -> (bool, bool, Option<String>) {
        let pages = self.commit_pages.borrow();
        let more = self
            .ready_view()
            .is_some_and(|view| pages.commits.len() < view.commit_count);
        (more, pages.loading, pages.error.clone())
    }

    pub(super) fn load_more_commits(self: &Rc<Self>) {
        let (Some(controller), Some(view)) = (self.controller(), self.ready_view()) else {
            return;
        };
        let cursor = {
            let mut pages = self.commit_pages.borrow_mut();
            if pages.loading || pages.commits.len() >= view.commit_count {
                return;
            }
            pages.loading = true;
            pages.error = None;
            u32::try_from(pages.commits.len())
                .ok()
                .map(ViewerCommitCursor::new)
        };
        self.commits.show(self, &view);
        let request = ListViewerCommits {
            identity: view.identity,
            cursor,
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.list_commits(request).await },
            move |_, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                page.commit_pages
                    .borrow_mut()
                    .add_loaded(&view.identity, result);
                if let Some(view) = page.ready_view() {
                    page.commits.show(&page, &view);
                }
            },
        );
    }

    pub(super) fn page_controller(&self) -> Option<Rc<Controller>> {
        self.controller()
    }

    pub(super) fn set_push_state(&self, available: bool, tooltip: &str) {
        self.push.set_sensitive(available);
        self.push.set_tooltip_text(Some(tooltip));
    }
}

/// The status page shown instead of a diff, with its buttons.
struct Notice {
    page: libadwaita::StatusPage,
    retry: gtk4::Button,
    modified: gtk4::Button,
}

impl Notice {
    fn new() -> Self {
        let page = libadwaita::StatusPage::new();
        let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        buttons.set_halign(gtk4::Align::Center);
        let retry = gtk4::Button::with_label("Try again");
        retry.add_css_class("pill");
        let modified = gtk4::Button::with_label("Modified files");
        modified.add_css_class("pill");
        buttons.append(&modified);
        buttons.append(&retry);
        page.set_child(Some(&buttons));
        Self {
            page,
            retry,
            modified,
        }
    }
}

fn pending_view() -> gtk4::Box {
    let pending = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    pending.set_valign(gtk4::Align::Center);
    let spinner = gtk4::Spinner::new();
    spinner.set_size_request(32, 32);
    spinner.start();
    pending.append(&spinner);
    pending.append(&gtk4::Label::new(Some("Preparing diff…")));
    pending
}

/// The bar above the diff: its title and view controls.
struct Toolbar {
    root: gtk4::Box,
    title: gtk4::Label,
    layout: Segmented,
    density: Segmented,
    fold_all: gtk4::Button,
    find_toggle: gtk4::Button,
    live: gtk4::ToggleButton,
    pin: gtk4::ToggleButton,
    close_others: gtk4::Button,
    refresh: gtk4::Button,
    push: gtk4::Button,
}

impl Toolbar {
    fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        root.add_css_class("git-toolbar");
        let title = gtk4::Label::new(None);
        title.add_css_class("heading");
        title.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
        title.set_hexpand(true);
        title.set_xalign(0.0);
        let layout = Segmented::from_labels(&["Unified", "Side by side"]);
        layout.set_tooltip_text(Some("Layout"));
        let density = Segmented::from_labels(&["Changes only", "Full file"]);
        density.set_tooltip_text(Some("Rows"));
        let fold_all = gtk4::Button::from_icon_name("view-list-symbolic");
        fold_all.set_tooltip_text(Some("Collapse all diffs"));
        let find_toggle = gtk4::Button::from_icon_name("edit-find-symbolic");
        find_toggle.set_tooltip_text(Some("Find in diff (Ctrl+F)"));
        let live = gtk4::ToggleButton::new();
        live.set_icon_name("media-record-symbolic");
        live.set_tooltip_text(Some("Live: follow changes while you work"));
        let pin = gtk4::ToggleButton::new();
        pin.set_icon_name("view-pin-symbolic");
        pin.set_tooltip_text(Some("Pin the tab, so it stays open (Alt+P)"));
        let close_others = gtk4::Button::from_icon_name("edit-clear-all-symbolic");
        close_others.set_tooltip_text(Some("Close the other tabs (Alt+O)"));
        let refresh = gtk4::Button::from_icon_name("view-refresh-symbolic");
        refresh.set_tooltip_text(Some("Refresh: compare again"));
        let push = gtk4::Button::with_label("Push");
        push.add_css_class("suggested-action");
        push.set_tooltip_text(Some(
            "Push the selected commit, or the newest shown (Ctrl+Enter)",
        ));
        for widget in [
            title.upcast_ref::<gtk4::Widget>(),
            layout.widget().upcast_ref(),
            density.widget().upcast_ref(),
            fold_all.upcast_ref(),
            find_toggle.upcast_ref(),
            live.upcast_ref(),
            pin.upcast_ref(),
            close_others.upcast_ref(),
            refresh.upcast_ref(),
            push.upcast_ref(),
        ] {
            root.append(widget);
        }
        Self {
            root,
            title,
            layout,
            density,
            fold_all,
            find_toggle,
            live,
            pin,
            close_others,
            refresh,
            push,
        }
    }
}

/// The find bar that reveals under the toolbar.
struct FindBar {
    bar: gtk4::Revealer,
    entry: gtk4::SearchEntry,
    status: gtk4::Label,
    previous: gtk4::Button,
    next: gtk4::Button,
    close: gtk4::Button,
}

impl FindBar {
    fn new() -> Self {
        let content = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        content.add_css_class("git-toolbar");
        let entry = gtk4::SearchEntry::new();
        entry.set_placeholder_text(Some("Find in source text"));
        entry.set_hexpand(true);
        let previous = gtk4::Button::from_icon_name("go-up-symbolic");
        previous.set_tooltip_text(Some("Previous match (Shift+Enter)"));
        let next = gtk4::Button::from_icon_name("go-down-symbolic");
        next.set_tooltip_text(Some("Next match (Enter)"));
        let status = gtk4::Label::new(None);
        status.add_css_class("dim-label");
        let close = gtk4::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.set_tooltip_text(Some("Close find (Escape)"));
        for widget in [
            entry.upcast_ref::<gtk4::Widget>(),
            status.upcast_ref(),
            previous.upcast_ref(),
            next.upcast_ref(),
            close.upcast_ref(),
        ] {
            content.append(widget);
        }
        let bar = gtk4::Revealer::new();
        bar.set_child(Some(&content));
        Self {
            bar,
            entry,
            status,
            previous,
            next,
            close,
        }
    }
}

fn with_page_controller(
    page: Weak<DiffPage>,
    action: fn(&Rc<DiffPage>, &Rc<Controller>),
) -> impl Fn() + 'static {
    on(page, move |page| {
        if let Some(controller) = page.controller() {
            action(page, &controller);
        }
    })
}

fn apply_loaded_windows(
    document: &mut DiffDocument,
    loaded: Vec<(WindowDemand, Result<LoadedWindow, WindowFailure>)>,
) {
    let now = Instant::now();
    for (demand, result) in loaded {
        match result {
            Ok(window) => document.apply_rows(&demand, window.rows, window.line_number_digits),
            Err(failure) => {
                document.fail_rows(&demand, failure.message, failure.retryable, now);
            }
        }
    }
}

fn refresh_tab(controller: &Rc<Controller>, tab: ViewerTabId) {
    controller.request_shell(move |mut client| async move {
        client.refresh_tab(ViewerTabRequest { tab_id: tab }).await
    });
}

fn close_tab(controller: &Rc<Controller>, tab: &ViewerTab) {
    if tab.pinned {
        controller.toast("Unpin the tab to close it.");
        return;
    }
    let id = tab.id;
    controller.request_shell(move |mut client| async move {
        client.close_tab(ViewerTabRequest { tab_id: id }).await
    });
}

fn close_other_tabs(controller: &Rc<Controller>, tab: &ViewerTab) {
    let id = tab.id;
    controller.request_then_reload(move |mut client| async move {
        client
            .close_other_tabs(ViewerTabRequest { tab_id: id })
            .await
    });
}

fn set_tab_pinned(controller: &Rc<Controller>, tab: &ViewerTab, pinned: bool) {
    let request = SetViewerTabPinned {
        tab_id: tab.id,
        pinned,
    };
    controller
        .request_then_reload(move |mut client| async move { client.set_tab_pinned(request).await });
}

/// The trailing button of a tab: unpins a pinned tab, else closes it.
fn unpin_or_close_tab(controller: &Rc<Controller>, tab: &ViewerTab) {
    if tab.pinned {
        set_tab_pinned(controller, tab, false);
    } else {
        close_tab(controller, tab);
    }
}

fn active_tab_id(shell: &ViewerShell) -> Option<ViewerTabId> {
    match &shell.active {
        ViewerActiveState::Empty => None,
        ViewerActiveState::Pending { tab_id }
        | ViewerActiveState::Broken { tab_id, .. }
        | ViewerActiveState::Error { tab_id, .. } => Some(*tab_id),
        ViewerActiveState::Ready { view } => Some(view.identity.tab_id),
    }
}

fn tab_tooltip(tab: &ViewerTab) -> String {
    let mut lines = vec![tab_label(tab)];
    if let Some(details) = &tab.details {
        if let Some(repository) = &details.repository {
            lines.push(repository.to_string());
        }
        if let Some(range) = &details.range {
            lines.push(format!(
                "Base {}",
                mimux_gui::git_viewer::labels::short_commit(range.base.as_ref())
            ));
            lines.push(format!(
                "Head {}",
                mimux_gui::git_viewer::labels::short_commit(range.head.as_ref())
            ));
        }
    }
    if tab.live {
        lines.push("Live".to_owned());
    }
    lines.join("\n")
}
