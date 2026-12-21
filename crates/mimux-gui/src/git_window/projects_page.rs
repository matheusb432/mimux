//! The projects dashboard: the git module's managed projects with their branch and changes, a
//! status filter, sorting, paging, favorites, and each row's actions.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap},
    rc::{Rc, Weak},
};

use gtl_client::ViewerClientError;
use gtl_models::{
    projects::{
        catalogue::{ProjectId, ProjectStatus, ProjectStatusFilter},
        scope::ProjectScopeFilter,
    },
    settings::{ProjectsPageSize, ProjectsSort},
    viewer::ViewerTabId,
};
use gtl_wire::viewer::{
    EditSettingsRequest, FieldUpdate,
    projects::{
        GetViewerProjectStatus, ListViewerProjects, OpenViewerProject, SetViewerProjectStatus,
        UpdateProjectFavorite, ViewerProject, ViewerProjectPage, ViewerProjectSelection,
        ViewerProjectStatus, ViewerProjectStatusUpdate, ViewerProjectsCursor,
        ViewerProjectsPageSize,
    },
};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::{
    labels::{error_text, plural},
    project_rows::{ProjectReview, ProjectRow, ProjectStatusRecord},
};

use super::{commit_search, controller::Controller, edit_project, on, push, segmented::Segmented};

const STATUS_FILTERS: [(&str, ProjectStatusFilter); 3] = [
    ("Active", ProjectStatusFilter::Active),
    ("Paused", ProjectStatusFilter::Paused),
    ("All", ProjectStatusFilter::All),
];
const PAGE_SIZES: [u32; 3] = [10, 15, 30];

/// A sortable column: its heading, and its ascending and descending orders. A first click sorts
/// by the first of the pair.
struct SortColumn {
    heading: &'static str,
    first: ProjectsSort,
    second: ProjectsSort,
}

const SORT_COLUMNS: [SortColumn; 3] = [
    SortColumn {
        heading: "Project",
        first: ProjectsSort::Name,
        second: ProjectsSort::NameDescending,
    },
    SortColumn {
        heading: "Branch",
        first: ProjectsSort::Branch,
        second: ProjectsSort::BranchDescending,
    },
    SortColumn {
        heading: "Changes",
        first: ProjectsSort::Changes,
        second: ProjectsSort::ChangesAscending,
    },
];

type CursorFromState = fn(&State) -> Option<ViewerProjectsCursor>;

#[derive(Default)]
struct State {
    page: Option<ViewerProjectPage>,
    cursor: ViewerProjectsCursor,
    filter: ProjectStatusFilter,
    statuses: BTreeMap<ProjectId, ProjectStatusRecord>,
    /// Bumps with each list load, so an older page or its statuses are dropped.
    generation: u64,
    busy: bool,
    error: Option<String>,
    /// Projects whose open, pause, or favorite is in flight.
    pending: BTreeSet<ProjectId>,
    /// The tab each project opened, to show again instead of opening another.
    tabs: HashMap<String, ViewerTabId>,
}

impl State {
    fn shows_project(&self, id: &ProjectId) -> bool {
        self.page
            .as_ref()
            .is_some_and(|page| page.projects().iter().any(|project| project.id == *id))
    }

    /// Records each project's status, marking those whose status did not arrive stale.
    fn record_statuses(
        &mut self,
        statuses: Vec<(ProjectId, Result<ViewerProjectStatus, ViewerClientError>)>,
    ) {
        for (id, status) in statuses {
            let record = self.statuses.entry(id).or_default();
            match status {
                Ok(status) => {
                    record.value = Some(status);
                    record.stale = false;
                }
                Err(_) => record.stale = true,
            }
        }
    }
}

pub(super) struct ProjectsPage {
    root: gtk4::Box,
    filter: Segmented,
    sort_buttons: Vec<gtk4::Button>,
    count: gtk4::Label,
    content: gtk4::Stack,
    list: gtk4::ListBox,
    empty: libadwaita::StatusPage,
    error: gtk4::Label,
    position: gtk4::Label,
    first: gtk4::Button,
    previous: gtk4::Button,
    next: gtk4::Button,
    last: gtk4::Button,
    page_size: Segmented,
    unpushed: gtk4::Button,
    state: RefCell<State>,
    controller: RefCell<Weak<Controller>>,
    /// Whether a change of the dropdowns comes from the page rather than the user.
    syncing: Cell<bool>,
}

impl ProjectsPage {
    pub(super) fn new() -> Rc<Self> {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        root.add_css_class("git-projects");
        let toolbar = ProjectsToolbar::new();
        let (header, sort_buttons) = sort_header();
        let content = ProjectsContent::new();
        let footer = PagingFooter::new();
        root.append(&toolbar.root);
        root.append(&header);
        root.append(&content.stack);
        root.append(&footer.root);

        let page = Rc::new(Self {
            root,
            filter: toolbar.filter,
            sort_buttons,
            count: toolbar.count,
            content: content.stack,
            list: content.list,
            empty: content.empty,
            error: content.error,
            position: footer.position,
            first: footer.first,
            previous: footer.previous,
            next: footer.next,
            last: footer.last,
            page_size: footer.page_size,
            unpushed: toolbar.unpushed,
            state: RefCell::default(),
            controller: RefCell::default(),
            syncing: Cell::new(false),
        });
        page.connect(&content.retry);
        page
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn connect(self: &Rc<Self>, retry: &gtk4::Button) {
        let with = |action: fn(&Rc<Self>, &Rc<Controller>)| {
            with_page_controller(Rc::downgrade(self), action)
        };
        let reload = with(Self::load);
        retry.connect_clicked(move |_| reload());
        let filter_changed = with(Self::filter_changed);
        self.filter
            .connect_selected_notify(move |_| filter_changed());
        let unpushed = with(|_, controller| open_unpushed_diffs(controller));
        self.unpushed.connect_clicked(move |_| unpushed());
        for (index, button) in self.sort_buttons.iter().enumerate() {
            let sort = with_page_controller(Rc::downgrade(self), move |page, controller| {
                page.sort_by(controller, index);
            });
            button.connect_clicked(move |_| sort());
        }
        let navigations: [(&gtk4::Button, CursorFromState); 4] = [
            (&self.first, |_| Some(ViewerProjectsCursor::First)),
            (&self.previous, |state| {
                state
                    .page
                    .as_ref()
                    .and_then(|page| page.projects().first())
                    .map(|project| ViewerProjectsCursor::Before(project.id.clone()))
            }),
            (&self.next, |state| {
                state
                    .page
                    .as_ref()
                    .and_then(|page| page.projects().last())
                    .map(|project| ViewerProjectsCursor::After(project.id.clone()))
            }),
            (&self.last, |_| Some(ViewerProjectsCursor::Last)),
        ];
        for (button, cursor) in navigations {
            let navigate = with_page_controller(Rc::downgrade(self), move |page, controller| {
                page.navigate(controller, cursor);
            });
            button.connect_clicked(move |_| navigate());
        }
        let page_size_changed = with(Self::page_size_changed);
        self.page_size
            .connect_selected_notify(move |_| page_size_changed());
    }

    fn filter_changed(self: &Rc<Self>, controller: &Rc<Controller>) {
        if self.syncing.get() {
            return;
        }
        let selected = self.filter.selected() as usize;
        {
            let mut state = self.state.borrow_mut();
            state.filter = STATUS_FILTERS
                .get(selected)
                .map_or_default(|(_, filter)| *filter);
            state.cursor = ViewerProjectsCursor::First;
        }
        self.load(controller);
    }

    fn navigate(self: &Rc<Self>, controller: &Rc<Controller>, cursor: CursorFromState) {
        let cursor = cursor(&self.state.borrow());
        if let Some(cursor) = cursor {
            self.state.borrow_mut().cursor = cursor;
            self.load(controller);
        }
    }

    fn page_size_changed(self: &Rc<Self>, controller: &Rc<Controller>) {
        if self.syncing.get() {
            return;
        }
        let Some(size) = PAGE_SIZES
            .get(self.page_size.selected() as usize)
            .and_then(|size| ProjectsPageSize::try_new(*size).ok())
        else {
            return;
        };
        self.state.borrow_mut().cursor = ViewerProjectsCursor::First;
        let weak = Rc::downgrade(self);
        controller.edit_settings(
            EditSettingsRequest {
                projects_page_size: FieldUpdate::Update(size),
                ..EditSettingsRequest::default()
            },
            move |controller, result| {
                if let Err(error) = result {
                    controller.error(&error);
                }
                if let Some(page) = weak.upgrade() {
                    page.load(controller);
                }
            },
        );
    }

    // Connection

    pub(super) fn connected(self: &Rc<Self>, controller: &Rc<Controller>) {
        self.controller.replace(Rc::downgrade(controller));
        let mut state = self.state.borrow_mut();
        state.pending.clear();
        state.busy = false;
        for record in state.statuses.values_mut() {
            record.stale = true;
        }
        drop(state);
        if controller.page() == super::controller::Page::Projects {
            self.load(controller);
        }
    }

    pub(super) fn disconnected(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        state.busy = false;
        state.pending.clear();
        drop(state);
        self.render();
    }

    pub(super) fn settings_loaded(self: &Rc<Self>, controller: &Rc<Controller>) {
        let Some(settings) = controller.settings() else {
            return;
        };
        self.syncing.set(true);
        if let Some(index) = PAGE_SIZES
            .iter()
            .position(|size| *size == settings.projects_page_size.into_inner())
            .and_then(|index| u32::try_from(index).ok())
        {
            self.page_size.set_selected(index);
        }
        self.syncing.set(false);
        self.render();
    }

    // Loading

    pub(super) fn load(self: &Rc<Self>, controller: &Rc<Controller>) {
        self.controller.replace(Rc::downgrade(controller));
        let settings = controller.settings();
        let request = {
            let mut state = self.state.borrow_mut();
            state.generation += 1;
            state.busy = true;
            state.error = None;
            ListViewerProjects {
                cursor: state.cursor.clone(),
                page_size: settings
                    .as_ref()
                    .and_then(|settings| {
                        ViewerProjectsPageSize::try_new(settings.projects_page_size.into_inner())
                            .ok()
                    })
                    .unwrap_or_default(),
                sort: settings.as_ref().map(|settings| settings.projects_sort),
                status: state.filter,
                scope: ProjectScopeFilter::All,
            }
        };
        let generation = self.state.borrow().generation;
        self.render();
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.list_projects(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.state.borrow().generation != generation {
                    return;
                }
                page.state.borrow_mut().busy = false;
                match result {
                    Ok(projects) => page.loaded(controller, projects),
                    Err(error) => {
                        page.state.borrow_mut().error = Some(error_text(&error));
                        controller.error(&error);
                        page.render();
                    }
                }
            },
        );
    }

    fn loaded(self: &Rc<Self>, controller: &Rc<Controller>, projects: ViewerProjectPage) {
        let ids: Vec<ProjectId> = projects
            .projects()
            .iter()
            .map(|project| project.id.clone())
            .collect();
        {
            let mut state = self.state.borrow_mut();
            state.statuses.retain(|id, _| ids.contains(id));
            state.page = Some(projects);
        }
        self.render();
        controller.update_watch();
        self.query_statuses(controller, ids);
    }

    /// The projects whose statuses the module streams while the page shows: the page's, sorted,
    /// as the module requires.
    pub(super) fn watched_projects(&self) -> ViewerProjectSelection {
        let state = self.state.borrow();
        let mut ids: Vec<ProjectId> = state
            .page
            .iter()
            .flat_map(|page| page.projects().iter().map(|project| project.id.clone()))
            .collect();
        ids.sort();
        ids.dedup();
        ids.truncate(100);
        ViewerProjectSelection::try_from(ids).unwrap_or_default()
    }

    fn query_statuses(self: &Rc<Self>, controller: &Rc<Controller>, ids: Vec<ProjectId>) {
        let generation = self.state.borrow().generation;
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move {
                let mut statuses = Vec::with_capacity(ids.len());
                for id in ids {
                    let status = client
                        .get_project_status(GetViewerProjectStatus {
                            project_id: id.clone(),
                        })
                        .await;
                    statuses.push((id, status));
                }
                Ok(statuses)
            },
            move |_, result: Result<_, ViewerClientError>| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.state.borrow().generation != generation {
                    return;
                }
                let Ok(statuses) = result else {
                    return;
                };
                page.state.borrow_mut().record_statuses(statuses);
                page.render();
            },
        );
    }

    pub(super) fn status_update(self: &Rc<Self>, update: ViewerProjectStatusUpdate) {
        {
            let mut state = self.state.borrow_mut();
            let id = match &update {
                ViewerProjectStatusUpdate::Status(status) => &status.project_id,
                ViewerProjectStatusUpdate::Unavailable(id) => id,
            };
            if !state.shows_project(id) {
                return;
            }
            match update {
                ViewerProjectStatusUpdate::Status(status) => {
                    state.statuses.insert(
                        status.project_id.clone(),
                        ProjectStatusRecord {
                            value: Some(status),
                            stale: false,
                        },
                    );
                }
                ViewerProjectStatusUpdate::Unavailable(id) => {
                    state.statuses.entry(id).or_default().stale = true;
                }
            }
        }
        self.render();
    }

    // Actions

    fn sort_by(self: &Rc<Self>, controller: &Rc<Controller>, column: usize) {
        let Some(column) = SORT_COLUMNS.get(column) else {
            return;
        };
        let current = controller.settings().map(|settings| settings.projects_sort);
        let sort = if current == Some(column.first) {
            column.second
        } else {
            column.first
        };
        self.state.borrow_mut().cursor = ViewerProjectsCursor::First;
        let weak = Rc::downgrade(self);
        controller.edit_settings(
            EditSettingsRequest {
                projects_sort: FieldUpdate::Update(sort),
                ..EditSettingsRequest::default()
            },
            move |controller, result| {
                if let Err(error) = result {
                    controller.error(&error);
                }
                if let Some(page) = weak.upgrade() {
                    page.load(controller);
                }
            },
        );
    }

    pub(super) fn open_project(
        self: &Rc<Self>,
        controller: &Rc<Controller>,
        project: &ViewerProject,
    ) {
        let path = project.path.to_string();
        let open_tab = self.state.borrow().tabs.get(&path).copied().filter(|tab| {
            controller
                .shell()
                .is_some_and(|shell| shell.tabs.iter().any(|open| open.id == *tab))
        });
        if let Some(tab) = open_tab {
            controller.open_tab(tab);
            return;
        }
        if !self.state.borrow_mut().pending.insert(project.id.clone()) {
            return;
        }
        self.render();
        let id = project.id.clone();
        let request = OpenViewerProject {
            path: project.path.clone(),
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.open_project(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                page.state.borrow_mut().pending.remove(&id);
                match result {
                    Ok(opened) => {
                        page.state.borrow_mut().tabs.insert(path, opened.tab_id);
                        controller.open_tab(opened.tab_id);
                    }
                    Err(error) => controller.error(&error),
                }
                page.render();
            },
        );
    }

    fn toggle_favorite(self: &Rc<Self>, controller: &Rc<Controller>, project: &ViewerProject) {
        if !self.state.borrow_mut().pending.insert(project.id.clone()) {
            return;
        }
        self.render();
        let id = project.id.clone();
        let request = UpdateProjectFavorite {
            project_id: project.id.clone(),
            favorite: FieldUpdate::Update(!project.favorite),
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.update_project_favorite(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                page.state.borrow_mut().pending.remove(&id);
                match result {
                    Ok(()) => {
                        page.state.borrow_mut().cursor = ViewerProjectsCursor::First;
                        page.load(controller);
                    }
                    Err(error) => {
                        controller.error(&error);
                        page.render();
                    }
                }
            },
        );
    }

    fn toggle_paused(self: &Rc<Self>, controller: &Rc<Controller>, project: &ViewerProject) {
        if !self.state.borrow_mut().pending.insert(project.id.clone()) {
            return;
        }
        self.render();
        let id = project.id.clone();
        let request = SetViewerProjectStatus {
            project_id: project.id.clone(),
            status: if project.status == ProjectStatus::Paused {
                ProjectStatus::Active
            } else {
                ProjectStatus::Paused
            },
        };
        let weak = Rc::downgrade(self);
        controller.request(
            move |mut client| async move { client.set_project_status(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                page.state.borrow_mut().pending.remove(&id);
                match result {
                    Ok(()) => page.load(controller),
                    Err(error) => {
                        controller.error(&error);
                        page.render();
                    }
                }
            },
        );
    }

    fn retry_status(self: &Rc<Self>, controller: &Rc<Controller>, id: ProjectId) {
        let weak = Rc::downgrade(self);
        let generation = self.state.borrow().generation;
        let request = GetViewerProjectStatus {
            project_id: id.clone(),
        };
        controller.request(
            move |mut client| async move { client.get_project_status(request).await },
            move |controller, result| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if page.state.borrow().generation != generation {
                    return;
                }
                match result {
                    Ok(status) => {
                        page.state.borrow_mut().statuses.insert(
                            id,
                            ProjectStatusRecord {
                                value: Some(status),
                                stale: false,
                            },
                        );
                    }
                    Err(error) => controller.error(&error),
                }
                page.render();
            },
        );
    }

    // Rendering

    fn render(self: &Rc<Self>) {
        let controller = self.controller.borrow().upgrade();
        let connected = controller
            .as_ref()
            .is_some_and(|controller| controller.connected());
        let sort = controller
            .as_ref()
            .and_then(|controller| controller.settings())
            .map(|settings| settings.projects_sort);
        for (button, column) in self.sort_buttons.iter().zip(&SORT_COLUMNS) {
            let arrow = sort.map_or("", |sort| sort_arrow(column, sort));
            button.set_label(&format!("{}{arrow}", column.heading));
            if arrow.is_empty() {
                button.remove_css_class("accent");
            } else {
                button.add_css_class("accent");
            }
        }
        let state = self.state.borrow();
        self.unpushed.set_sensitive(connected && !state.busy);
        let projects = state.page.as_ref().map_or(&[][..], |page| page.projects());
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        for project in projects {
            let row = ProjectRow::new(project, state.statuses.get(&project.id));
            let busy = state.pending.contains(&project.id);
            self.list
                .append(&self.project_row(project, &row, busy, connected));
        }
        let child = if !projects.is_empty() {
            "list"
        } else if let Some(error) = &state.error {
            self.error.set_text(error);
            "error"
        } else if state.busy || !connected {
            "loading"
        } else {
            let (title, message) = match state.filter {
                ProjectStatusFilter::Active => (
                    "No active Git projects",
                    "Register one with `gtl project add`; see `gtl project add --help`. Paused projects are under Paused.",
                ),
                ProjectStatusFilter::Paused => {
                    ("No paused projects", "Paused projects appear here.")
                }
                ProjectStatusFilter::All => (
                    "No Git projects yet",
                    "Register one with `gtl project add`; see `gtl project add --help`.",
                ),
            };
            self.empty.set_title(title);
            self.empty.set_description(Some(message));
            "empty"
        };
        self.content.set_visible_child_name(child);
        let Some(page) = &state.page else {
            self.count.set_text("");
            self.position.set_text("");
            for button in [&self.first, &self.previous, &self.next, &self.last] {
                button.set_sensitive(false);
            }
            return;
        };
        let page_size_setting = controller
            .as_ref()
            .and_then(|controller| controller.settings())
            .map(|settings| settings.projects_page_size.into_inner());
        self.render_paging(page, page_size_setting, state.busy || !connected);
    }

    fn render_paging(
        &self,
        page: &ViewerProjectPage,
        page_size_setting: Option<u32>,
        paging_blocked: bool,
    ) {
        let total = page.total();
        self.count
            .set_text(&plural(u64::from(total), "project", "projects"));
        let shown = u32::try_from(page.projects().len()).unwrap_or(u32::MAX);
        let page_size = page_size_setting.unwrap_or(15).max(shown.max(1));
        let number = page.count_before() / page_size + 1;
        let pages = total.div_ceil(page_size).max(1);
        self.position.set_text(&format!("{number:02} / {pages:02}"));
        let has_previous = page.count_before() > 0;
        let has_next = page.count_before().saturating_add(shown) < total;
        for (button, enabled) in [
            (&self.first, has_previous),
            (&self.previous, has_previous),
            (&self.next, has_next),
            (&self.last, has_next),
        ] {
            button.set_sensitive(enabled && !paging_blocked);
        }
    }

    fn project_row(
        self: &Rc<Self>,
        project: &ViewerProject,
        row: &ProjectRow,
        busy: bool,
        connected: bool,
    ) -> gtk4::ListBoxRow {
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        line.add_css_class("git-project-row");
        line.append(&status_dot(row));
        line.append(&name_cell(row));
        line.append(&branch_cell(row));
        line.append(&changes_cell(row));
        let enabled = connected && !busy;
        line.append(&self.actions_cell(project, row, enabled, connected));

        let list_row = gtk4::ListBoxRow::new();
        list_row.set_child(Some(&line));
        list_row.set_activatable(row.can_open && enabled);
        if busy {
            list_row.add_css_class("dim-label");
        }
        let weak = Rc::downgrade(self);
        let project = project.clone();
        list_row.connect_activate(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(controller) = page.controller.borrow().upgrade()
            {
                page.open_project(&controller, &project);
            }
        });
        list_row
    }

    fn actions_cell(
        self: &Rc<Self>,
        project: &ViewerProject,
        row: &ProjectRow,
        enabled: bool,
        connected: bool,
    ) -> gtk4::Box {
        let actions = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        actions.set_hexpand(true);
        actions.set_halign(gtk4::Align::End);
        let favorite = self.action_button(
            if project.favorite {
                "starred-symbolic"
            } else {
                "non-starred-symbolic"
            },
            if project.favorite {
                "Remove from favorites"
            } else {
                "Add to favorites"
            },
            enabled,
            project,
            Self::toggle_favorite,
        );
        if project.favorite {
            favorite.add_css_class("git-favorite");
        }
        actions.append(&favorite);
        actions.append(&self.action_button(
            "system-search-symbolic",
            "Find commits",
            enabled,
            project,
            |_, controller, project| {
                commit_search::open_for_project(controller, project);
            },
        ));
        let paused = row.paused;
        actions.append(&self.action_button(
            if paused {
                "media-playback-start-symbolic"
            } else {
                "media-playback-pause-symbolic"
            },
            if paused { "Resume" } else { "Pause" },
            enabled,
            project,
            Self::toggle_paused,
        ));
        actions.append(&self.action_button(
            "document-edit-symbolic",
            "Edit",
            enabled,
            project,
            |page, controller, project| edit_project::open(controller, page, project),
        ));
        if row.review == ProjectReview::Stale {
            actions.append(&self.action_button(
                "view-refresh-symbolic",
                "Retry Git status",
                connected,
                project,
                |page, controller, project| page.retry_status(controller, project.id.clone()),
            ));
        }
        let can_push = row.can_push;
        let push_button = push::button_for_project(
            self.controller.borrow().clone(),
            project,
            enabled && can_push,
        );
        actions.append(&push_button);
        actions
    }

    fn action_button(
        self: &Rc<Self>,
        icon: &str,
        tooltip: &str,
        enabled: bool,
        project: &ViewerProject,
        action: impl Fn(&Rc<Self>, &Rc<Controller>, &ViewerProject) + 'static,
    ) -> gtk4::Button {
        let button = gtk4::Button::from_icon_name(icon);
        button.add_css_class("flat");
        button.set_tooltip_text(Some(tooltip));
        button.set_sensitive(enabled);
        let weak = Rc::downgrade(self);
        let project = project.clone();
        button.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some(controller) = page.controller.borrow().upgrade()
            {
                action(&page, &controller, &project);
            }
        });
        button
    }

    /// Whether the page shows projects whose statuses all arrived.
    pub(super) fn statuses_loaded(&self) -> bool {
        let state = self.state.borrow();
        state.page.as_ref().is_some_and(|page| {
            !page.projects().is_empty()
                && page.projects().iter().all(|project| {
                    state
                        .statuses
                        .get(&project.id)
                        .is_some_and(|record| record.value.is_some())
                })
        })
    }

    /// The first project the page shows with commits to push.
    pub(super) fn first_pushable(&self) -> Option<ViewerProject> {
        let state = self.state.borrow();
        state
            .page
            .as_ref()?
            .projects()
            .iter()
            .find(|project| ProjectRow::new(project, state.statuses.get(&project.id)).can_push)
            .cloned()
    }

    /// Reloads the list after a project changed elsewhere, such as an edit or a push.
    pub(super) fn reload(self: &Rc<Self>) {
        if let Some(controller) = self.controller.borrow().upgrade() {
            self.load(&controller);
        }
    }
}

fn with_page_controller(
    page: Weak<ProjectsPage>,
    action: impl Fn(&Rc<ProjectsPage>, &Rc<Controller>) + 'static,
) -> impl Fn() + 'static {
    on(page, move |page| {
        let controller = page.controller.borrow().upgrade();
        if let Some(controller) = controller {
            action(page, &controller);
        }
    })
}

fn open_unpushed_diffs(controller: &Rc<Controller>) {
    controller.request(
        |mut client| async move { client.open_unpushed_project_diffs().await },
        |controller, result| match result {
            Ok(opened) => {
                controller.toast(&match opened.opened_count {
                    0 => "No projects have unpushed commits.".to_owned(),
                    1 => "Opened a diff snapshot for 1 project.".to_owned(),
                    count => format!("Opened diff snapshots for {count} projects."),
                });
                if !opened.warnings.is_empty() {
                    controller.toast(&format!(
                        "{} could not be compared: {}.",
                        plural(opened.warnings.len() as u64, "project", "projects"),
                        opened.warnings.join(", ")
                    ));
                }
                if opened.opened_count > 0 {
                    controller.show_page(super::controller::Page::Diff);
                }
                controller.reload_shell();
            }
            Err(error) => controller.error(&error),
        },
    );
}

/// The arrow a column's heading shows while the list sorts by `sort`, which points the way
/// its values run down the list.
fn sort_arrow(column: &SortColumn, sort: ProjectsSort) -> &'static str {
    if sort == column.first {
        if column.first == ProjectsSort::Changes {
            " ↓"
        } else {
            " ↑"
        }
    } else if sort == column.second {
        if column.second == ProjectsSort::ChangesAscending {
            " ↑"
        } else {
            " ↓"
        }
    } else {
        ""
    }
}

fn status_dot(row: &ProjectRow) -> gtk4::Label {
    let dot = gtk4::Label::new(Some("●"));
    dot.add_css_class("git-status-dot");
    dot.add_css_class(match row.review {
        ProjectReview::Loading => "loading",
        ProjectReview::Pending => "pending",
        ProjectReview::Clean => "clean",
        ProjectReview::Warning | ProjectReview::Absent | ProjectReview::Stale => "warning",
    });
    dot.set_tooltip_text(Some(&row.review_text));
    dot.set_size_request(28, -1);
    dot
}

fn name_cell(row: &ProjectRow) -> gtk4::Box {
    let name = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    name.add_css_class("git-col-name");
    let name_label = gtk4::Label::new(Some(&row.name));
    name_label.add_css_class(if row.paused { "dim-label" } else { "heading" });
    name_label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    name_label.set_tooltip_text(Some(&row.path));
    name.append(&name_label);
    if row.paused {
        let paused = gtk4::Image::from_icon_name("media-playback-pause-symbolic");
        paused.set_tooltip_text(Some("Paused"));
        name.append(&paused);
    }
    name
}

fn branch_cell(row: &ProjectRow) -> gtk4::Label {
    let branch = gtk4::Label::new(Some(row.branch.as_deref().unwrap_or("—")));
    branch.add_css_class("git-col-branch");
    branch.set_xalign(0.0);
    branch.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    branch.set_tooltip_text(row.branch.as_deref());
    branch
}

fn changes_cell(row: &ProjectRow) -> gtk4::Box {
    let changes = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    changes.add_css_class("git-col-changes");
    changes.set_tooltip_text(Some(&row.changes_tooltip()));
    if row.review == ProjectReview::Loading {
        let spinner = gtk4::Spinner::new();
        spinner.start();
        changes.append(&spinner);
    } else {
        if row.review == ProjectReview::Clean {
            let clean = gtk4::Label::new(Some("✓"));
            clean.add_css_class("git-add");
            changes.append(&clean);
        }
        for (count, text, class) in [
            (row.ahead_count, format!("↑{}", row.ahead_count), "accent"),
            (
                row.tracked_count,
                format!("!{}", row.tracked_count),
                "git-changed",
            ),
            (
                row.untracked_count,
                format!("?{}", row.untracked_count),
                "dim-label",
            ),
        ] {
            if count > 0 {
                let label = gtk4::Label::new(Some(&text));
                label.add_css_class(class);
                changes.append(&label);
            }
        }
        if row.warning.is_some() {
            let warning = gtk4::Image::from_icon_name("dialog-warning-symbolic");
            warning.add_css_class("warning");
            changes.append(&warning);
        }
    }
    changes
}

/// The bar above the list: the title, status filter, and count.
struct ProjectsToolbar {
    root: gtk4::Box,
    filter: Segmented,
    unpushed: gtk4::Button,
    count: gtk4::Label,
}

impl ProjectsToolbar {
    fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        root.add_css_class("git-toolbar");
        let title = gtk4::Label::new(Some("Projects"));
        title.add_css_class("title-2");
        let filter = Segmented::from_labels(&STATUS_FILTERS.map(|(label, _)| label));
        filter.set_tooltip_text(Some("Project status"));
        let unpushed = gtk4::Button::with_label("Diff unpushed projects");
        unpushed.set_tooltip_text(Some("Open a diff of each project with commits to push"));
        let count = gtk4::Label::new(None);
        count.add_css_class("dim-label");
        count.set_hexpand(true);
        count.set_halign(gtk4::Align::End);
        root.append(&title);
        root.append(filter.widget());
        root.append(&unpushed);
        root.append(&count);
        Self {
            root,
            filter,
            unpushed,
            count,
        }
    }
}

/// The column headings, with a sort button for each of `SORT_COLUMNS`.
fn sort_header() -> (gtk4::Box, Vec<gtk4::Button>) {
    let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    header.add_css_class("git-projects-header");
    let dot_spacer = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    dot_spacer.set_size_request(28, -1);
    header.append(&dot_spacer);
    let sort_buttons: Vec<gtk4::Button> = SORT_COLUMNS
        .iter()
        .map(|column| {
            let button = gtk4::Button::with_label(column.heading);
            button.add_css_class("flat");
            button.add_css_class("git-sort-heading");
            button
        })
        .collect();
    for (button, class) in
        sort_buttons
            .iter()
            .zip(["git-col-name", "git-col-branch", "git-col-changes"])
    {
        button.add_css_class(class);
        header.append(button);
    }
    let actions_heading = gtk4::Label::new(Some("Actions"));
    actions_heading.add_css_class("dim-label");
    actions_heading.set_hexpand(true);
    actions_heading.set_halign(gtk4::Align::End);
    actions_heading.set_margin_end(12);
    header.append(&actions_heading);
    (header, sort_buttons)
}

/// The list, and the empty, error, and loading pages shown instead of it.
struct ProjectsContent {
    stack: gtk4::Stack,
    list: gtk4::ListBox,
    empty: libadwaita::StatusPage,
    error: gtk4::Label,
    retry: gtk4::Button,
}

impl ProjectsContent {
    fn new() -> Self {
        let list = gtk4::ListBox::new();
        list.add_css_class("git-project-list");
        list.set_selection_mode(gtk4::SelectionMode::None);
        list.set_activate_on_single_click(true);
        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        let empty = libadwaita::StatusPage::new();
        empty.set_icon_name(Some("folder-symbolic"));
        let error_box = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        error_box.set_valign(gtk4::Align::Center);
        let error = gtk4::Label::new(None);
        error.set_wrap(true);
        error.add_css_class("error");
        let retry = gtk4::Button::with_label("Try again");
        retry.set_halign(gtk4::Align::Center);
        error_box.append(&error);
        error_box.append(&retry);
        let loading = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
        loading.set_valign(gtk4::Align::Center);
        let spinner = gtk4::Spinner::new();
        spinner.start();
        loading.append(&spinner);
        loading.append(&gtk4::Label::new(Some("Loading projects")));
        let stack = gtk4::Stack::new();
        stack.set_vexpand(true);
        stack.add_named(&scrolled, Some("list"));
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&error_box, Some("error"));
        stack.add_named(&loading, Some("loading"));
        Self {
            stack,
            list,
            empty,
            error,
            retry,
        }
    }
}

/// The bar below the list: paging buttons, the page position, and the page size.
struct PagingFooter {
    root: gtk4::Box,
    first: gtk4::Button,
    previous: gtk4::Button,
    position: gtk4::Label,
    next: gtk4::Button,
    last: gtk4::Button,
    page_size: Segmented,
}

impl PagingFooter {
    fn new() -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        root.add_css_class("git-toolbar");
        let first = gtk4::Button::from_icon_name("go-first-symbolic");
        first.set_tooltip_text(Some("First"));
        let previous = gtk4::Button::from_icon_name("go-previous-symbolic");
        previous.set_tooltip_text(Some("Previous"));
        let position = gtk4::Label::new(None);
        position.add_css_class("numeric");
        let next = gtk4::Button::from_icon_name("go-next-symbolic");
        next.set_tooltip_text(Some("Next"));
        let last = gtk4::Button::from_icon_name("go-last-symbolic");
        last.set_tooltip_text(Some("Last"));
        let per_page = gtk4::Label::new(Some("Per page"));
        per_page.add_css_class("dim-label");
        per_page.set_hexpand(true);
        per_page.set_halign(gtk4::Align::End);
        let page_size = Segmented::from_labels(
            &PAGE_SIZES
                .map(|size| size.to_string())
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        );
        page_size.set_selected(1);
        for widget in [
            first.upcast_ref::<gtk4::Widget>(),
            previous.upcast_ref(),
            position.upcast_ref(),
            next.upcast_ref(),
            last.upcast_ref(),
            per_page.upcast_ref(),
            page_size.widget().upcast_ref(),
        ] {
            root.append(widget);
        }
        Self {
            root,
            first,
            previous,
            position,
            next,
            last,
            page_size,
        }
    }
}
