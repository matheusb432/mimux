use std::{fmt, str::FromStr};

use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_query_map},
};
use mimux_models::{
    GatewayMachine, HostSession, ProjectId,
    apps::{AppId, AppLink},
};

use super::{
    application_router::AppRoute,
    workspace_route::{
        DIRECTORY_QUERY, ENABLED_QUERY_VALUE, SECTION_QUERY, TERMINAL_QUERY, UPLOADS_QUERY,
        WorkspaceRoute,
    },
};
use crate::{
    shared::{
        browser_storage::BrowserStorageKey,
        ui::app_bar::{AppBar, RoutedAppBarController},
        unsaved_changes::{use_guarded_navigate, use_switching_navigate},
        view_transition::SwitchAnimation,
    },
    views::{
        apps::{
            api::list_apps::{use_listed_apps, use_listed_apps_loaded},
            app_frame::AppFrame,
            app_frame_status::{AppFrameNotice, AppFrameStatus},
            app_frames::{AppFrameKey, AppFrames},
        },
        connections::{device_lock::passcode_marker::workspace_storage, gateway::Gateway},
        files::{
            files_route::{FilesDirectory, FilesRoute, FilesRouteContext},
            files_view::FilesView,
        },
        projects::{
            api::query::use_list_projects,
            project_settings_view::project_detail_view::ProjectDetail,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
        },
        tasks::tasks_sheet::{TasksSheet, TasksSheetRoute, TasksSheetState},
        terminal::api::use_session_project,
    },
};

const CONTEXTS_STORAGE_KEY: BrowserStorageKey<SavedWorkspaceContexts> =
    BrowserStorageKey::new("mimux.workspace.contexts.v1");
const CONTEXTS_MAX: usize = 64;

struct SavedWorkspaceContexts(Vec<WorkspaceRoute>);

impl SavedWorkspaceContexts {
    fn from_routes(routes: &[WorkspaceRoute]) -> Self {
        Self(routes.iter().take(CONTEXTS_MAX).cloned().collect())
    }
}

impl FromStr for SavedWorkspaceContexts {
    type Err = !;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self(
            value
                .lines()
                .take(CONTEXTS_MAX)
                .filter_map(|url| {
                    let (path, query) = url.split_once('?').unwrap_or((url, ""));
                    WorkspaceRoute::parse(path, query)
                })
                .collect(),
        ))
    }
}

impl fmt::Display for SavedWorkspaceContexts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, route) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str("\n")?;
            }
            formatter.write_str(&route.url())?;
        }
        Ok(())
    }
}

/// How leaving a context's project settings returns.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SettingsExit {
    /// The gear pushed the settings shown, so going back in history returns to the route it left.
    History,
    Navigate(WorkspaceRoute),
}

/// The route each context showed before its project settings opened, kept for this page only.
#[derive(Clone, Debug, Default)]
struct SettingsReturns {
    before: Vec<WorkspaceRoute>,
    /// The settings route the gear pushed, while it is the route shown.
    pushed: Option<WorkspaceRoute>,
}

impl SettingsReturns {
    /// Remembers `from` and returns its context's settings route for the gear to push.
    fn open(&mut self, from: &WorkspaceRoute) -> WorkspaceRoute {
        self.before.retain(|before| !before.same_context(from));
        self.before.insert(0, from.clone());
        self.before.truncate(CONTEXTS_MAX);
        let mut settings = from.clone();
        settings.section = ProjectSection::Settings;
        // Settings URLs carry no app link, so the pushed route must not either to match the route
        // shown.
        settings.link = AppLink::default();
        self.pushed = Some(settings.clone());
        settings
    }

    /// Notes the workspace route now shown, if any: once it is not the pushed settings, history
    /// no longer leads back from them to the route they opened from.
    fn observe(&mut self, current: Option<&WorkspaceRoute>) {
        if self.pushed.as_ref() != current {
            self.pushed = None;
        }
    }

    fn leave(&self, settings: &WorkspaceRoute) -> SettingsExit {
        if self.pushed.as_ref() == Some(settings) {
            return SettingsExit::History;
        }
        let route = self
            .before
            .iter()
            .find(|before| before.same_context(settings))
            .cloned()
            .unwrap_or_else(|| {
                let mut terminal = settings.clone();
                terminal.section = ProjectSection::Terminal;
                terminal
            });
        SettingsExit::Navigate(route)
    }
}

/// Where opening an app's item leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AppItemDestination {
    /// The item's project's workspace, on the app's section at the item's link.
    Workspace(WorkspaceRoute),
    /// The app's standalone screen at the item's link, for an item no project holds.
    Screen { app: AppId, link: AppLink },
}

/// Opens an item matched to `project` in that project's most recently shown context, `saved`
/// being the most recent first, or else in its first session, and an unmatched item on the app's
/// screen.
fn app_item_destination(
    project: Option<&ProjectId>,
    saved: &[WorkspaceRoute],
    app: AppId,
    link: AppLink,
    gateway: &GatewayMachine,
) -> AppItemDestination {
    let Some(project) = project else {
        return AppItemDestination::Screen { app, link };
    };
    let mut route = saved
        .iter()
        .find(|saved| &saved.project == project)
        .cloned()
        .unwrap_or_else(|| {
            WorkspaceRoute::first_session(project.clone(), ProjectSection::Terminal)
                .named_from(gateway)
        });
    route.section = ProjectSection::App(app);
    route.link = link;
    AppItemDestination::Workspace(route)
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceRoutes {
    current: Memo<Option<(HostSession, WorkspaceRoute)>>,
    saved: RwSignal<Vec<WorkspaceRoute>>,
    projects: crate::views::projects::api::query::ProjectCatalog,
}

impl WorkspaceRoutes {
    pub(super) fn leaving_settings(self, target: &HostSession) -> bool {
        self.current.with_untracked(|current| {
            current.as_ref().is_some_and(|(name, route)| {
                name != target && route.section == ProjectSection::Settings
            })
        })
    }

    fn for_session(self, name: &HostSession) -> Option<WorkspaceRoute> {
        if let Some(route) = self.current.with(|current| {
            current
                .as_ref()
                .filter(|(active, _)| active == name)
                .map(|(_, route)| route.clone())
        }) {
            return Some(route);
        }
        let route = self.projects.with(|projects| {
            let projects = projects.as_ref()?.as_ref().ok()?;
            let project =
                crate::views::terminal::terminal_model::project_sessions::project_for_session(
                    projects, name,
                )?;
            WorkspaceRoute::for_session(project, name)
        })?;
        self.saved
            .with(|saved| {
                saved
                    .iter()
                    .find(|saved| saved.same_context(&route))
                    .cloned()
            })
            .or(Some(route))
    }

    pub(super) fn app_item_destination(
        self,
        project: Option<&ProjectId>,
        app: AppId,
        link: AppLink,
    ) -> AppItemDestination {
        let gateway = expect_context::<Gateway>().machine_untracked();
        self.saved
            .with_untracked(|saved| app_item_destination(project, saved, app, link, &gateway))
    }

    /// Makes `route` its context's remembered route, which opening the context shows, and returns
    /// its session and whether that context shows now.
    pub(super) fn remember(self, route: WorkspaceRoute) -> Option<(HostSession, bool)> {
        let session = self
            .projects
            .with_untracked(|projects| route.session(projects.as_ref()?.as_ref().ok()?))?;
        let shown = self.current.with_untracked(|current| {
            current
                .as_ref()
                .is_some_and(|(_, current)| current.same_context(&route))
        });
        self.saved.update(|saved| {
            saved.retain(|saved| !saved.same_context(&route));
            saved.insert(0, route);
            saved.truncate(CONTEXTS_MAX);
        });
        Some((session, shown))
    }

    /// Keeps where `context`'s frame of `app` reported it is: returns the route to show when that
    /// frame shows now, and otherwise updates the context's remembered route, so opening the
    /// context again leaves the frame where it is.
    fn note_app_link(
        self,
        context: &HostSession,
        app: &AppId,
        link: AppLink,
    ) -> Option<WorkspaceRoute> {
        let shown = self.current.with_untracked(|current| {
            current
                .as_ref()
                .filter(|(name, route)| name == context && route.section.app() == Some(app))
                .map(|(_, route)| route.clone())
        });
        if let Some(mut route) = shown {
            return (route.link != link).then(|| {
                route.link = link;
                route
            });
        }
        let remembered = self.for_session(context)?;
        self.saved.update(|saved| {
            if let Some(route) = saved
                .iter_mut()
                .find(|saved| saved.same_context(&remembered) && saved.section.app() == Some(app))
            {
                route.link = link;
            }
        });
        None
    }

    pub(crate) fn url(self, name: &HostSession) -> String {
        self.for_session(name).map_or_else(
            || super::application_router::AppRoute::terminal_url(name),
            |route| route.url(),
        )
    }
}

pub(super) fn provide_project_workspace() -> ProjectWorkspaceNavigation {
    let query = use_query_map();
    let location = use_location();
    let projects = use_list_projects();
    let gateway = expect_context::<Gateway>();
    let current = Memo::new(move |_| {
        let projects = projects.get()?.ok()?;
        let path = location.pathname.get();
        let gateway = gateway.machine();
        if let Some(route) = WorkspaceRoute::parse(&path, &location.search.get()) {
            if route.awaits_gateway_name(&gateway) {
                return None;
            }
            let route = route.named_from(&gateway);
            return Some((route.session(&projects)?, route));
        }
        if path != AppRoute::TerminalSession.path() {
            return None;
        }
        let name = HostSession::from_key(&query.with(|query| query.get(TERMINAL_QUERY))?)
            .map(|name| gateway.absolute_session(name))?;
        let project =
            crate::views::terminal::terminal_model::project_sessions::project_for_session(
                &projects, &name,
            )?;
        let mut route = WorkspaceRoute::for_session(project, &name)?;
        route.section = query
            .with(|query| query.get(SECTION_QUERY))
            .as_deref()
            .and_then(ProjectSection::parse)
            .unwrap_or_default();
        route.directory = query.with(|query| query.get(DIRECTORY_QUERY));
        route.uploads =
            query.with(|query| query.get(UPLOADS_QUERY)).as_deref() == Some(ENABLED_QUERY_VALUE);
        Some((name, route))
    });
    let routes = WorkspaceRoutes {
        current,
        saved: RwSignal::new(restore_contexts(&gateway.machine_untracked())),
        projects,
    };
    provide_context(routes);
    Effect::new(move |_| {
        let Some((_, route)) = current.get() else {
            return;
        };
        routes.saved.update(|saved| {
            saved.retain(|saved| !saved.same_context(&route));
            saved.insert(0, route);
            saved.truncate(CONTEXTS_MAX);
        });
        if let Some(storage) = workspace_storage() {
            routes.saved.with_untracked(|saved| {
                let _ = CONTEXTS_STORAGE_KEY
                    .write(&storage, &SavedWorkspaceContexts::from_routes(saved));
            });
        }
    });
    let route_location = use_location();
    let target = Memo::new(move |_| {
        if let Some((name, _)) = current.get() {
            return Some(name);
        }
        (route_location.pathname.get() == AppRoute::TerminalSession.path())
            .then(|| query.with(|query| query.get(TERMINAL_QUERY)))
            .flatten()
            .and_then(|name| HostSession::from_key(&name))
            .map(|name| gateway.machine().absolute_session(name))
    });
    let project = use_session_project(target.into());
    let section = Memo::new(move |_| {
        current.with(|current| {
            current
                .as_ref()
                .map_or(ProjectSection::Terminal, |(_, route)| route.section.clone())
        })
    });
    let select = section_selection(current);
    let (open_settings, leave_settings) = settings_navigation(current);
    let (tasks_open, toggle_tasks) = tasks_sheet_controls(current);
    let context = ProjectWorkspaceNavigation {
        section,
        project,
        select,
        open_settings,
        leave_settings,
        target,
        tasks_open,
        toggle_tasks,
        section_for: Callback::new(move |name: HostSession| {
            routes
                .for_session(&name)
                .map_or(ProjectSection::Terminal, |route| route.section)
        }),
    };
    provide_context(context);
    context
}

/// Whether the current context shows its tasks sheet and the toggle that shows or hides it, and
/// shows a URL of the retired Tasks section as the Terminal section's URL it opens.
fn tasks_sheet_controls(
    current: Memo<Option<(HostSession, WorkspaceRoute)>>,
) -> (Memo<bool>, Callback<()>) {
    let sheet = TasksSheetNavigation::provide(current);
    let legacy_navigate = use_guarded_navigate();
    let legacy_location = use_location();
    Effect::new(move |_| {
        if !WorkspaceRoute::names_retired_tasks_section(&legacy_location.pathname.get()) {
            return;
        }
        if let Some((_, route)) = current.get() {
            legacy_navigate(
                &route.url(),
                NavigateOptions {
                    replace: true,
                    ..NavigateOptions::default()
                },
            );
        }
    });
    let tasks_open = Memo::new(move |_| {
        current.with(|current| {
            current
                .as_ref()
                .is_some_and(|(_, route)| route.tasks.is_open())
        })
    });
    let toggle_tasks = Callback::new(move |()| {
        let Some((_, route)) = current.get_untracked() else {
            return;
        };
        let tasks = if route.tasks.is_open() {
            TasksSheetState::Closed
        } else {
            TasksSheetState::List
        };
        sheet.show(route, tasks);
    });
    (tasks_open, toggle_tasks)
}

/// Shows a section of the current context, an app's at the link its frame last reported.
fn section_selection(
    current: Memo<Option<(HostSession, WorkspaceRoute)>>,
) -> Callback<ProjectSection> {
    let navigate = use_switching_navigate();
    let frames = AppFrames::expect();
    Callback::new(move |section: ProjectSection| {
        let Some((name, mut route)) = current.get_untracked() else {
            return;
        };
        route.link = section
            .app()
            .and_then(|app| {
                frames.link(&AppFrameKey::Workspace {
                    context: name,
                    app: app.clone(),
                })
            })
            .unwrap_or_default();
        route.section = section;
        navigate(
            &route.url(),
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
            Some(SwitchAnimation::Crossfade),
        );
    })
}

/// Opens the current context's project settings from the gear, and leaves them.
fn settings_navigation(
    current: Memo<Option<(HostSession, WorkspaceRoute)>>,
) -> (Callback<()>, Callback<()>) {
    let navigate = use_switching_navigate();
    let settings_returns = StoredValue::new(SettingsReturns::default());
    Effect::new(move |_| {
        current.with(|current| {
            let route = current.as_ref().map(|(_, route)| route);
            settings_returns.update_value(|returns| returns.observe(route));
        });
    });
    let open_settings = Callback::new({
        let navigate = navigate.clone();
        move |()| {
            let Some((_, route)) = current
                .get_untracked()
                .filter(|(_, route)| route.section != ProjectSection::Settings)
            else {
                return;
            };
            let mut settings = None;
            settings_returns.update_value(|returns| settings = Some(returns.open(&route)));
            if let Some(settings) = settings {
                navigate(
                    &settings.url(),
                    NavigateOptions::default(),
                    Some(SwitchAnimation::Push),
                );
            }
        }
    });
    let leave_settings = Callback::new(move |()| {
        let Some((_, route)) = current
            .get_untracked()
            .filter(|(_, route)| route.section == ProjectSection::Settings)
        else {
            return;
        };
        match settings_returns.with_value(|returns| returns.leave(&route)) {
            SettingsExit::History => {
                let _ = window().history().and_then(|history| history.back());
            }
            SettingsExit::Navigate(route) => navigate(
                &route.url(),
                NavigateOptions {
                    replace: true,
                    ..NavigateOptions::default()
                },
                Some(SwitchAnimation::Pop),
            ),
        }
    });
    (open_settings, leave_settings)
}

#[component]
pub(super) fn ProjectWorkspaceContent(name: HostSession) -> impl IntoView {
    let routes = expect_context::<WorkspaceRoutes>();
    let shown =
        expect_context::<crate::views::projects::workspace_navigation::WorkspacePanelVisible>().0;
    let context = name.clone();
    let route = Memo::new(move |_| routes.for_session(&name));
    let projects = use_list_projects();
    let project = Memo::new(move |_| {
        let id = route.get()?.project;
        projects
            .get()?
            .ok()?
            .into_iter()
            .find(|project| project.id() == &id)
    });
    let project_id = Memo::new(move |_| {
        project.with(|project| project.as_ref().map(|project| project.id().clone()))
    });
    let section = Memo::new(move |_| {
        route.with(|route| {
            route
                .as_ref()
                .map_or(ProjectSection::Terminal, |route| route.section.clone())
        })
    });
    let files_visited = RwSignal::new(false);
    Effect::new(move |_| {
        if section.get() == ProjectSection::Files {
            files_visited.set(true);
        }
    });
    let current = Memo::new(move |_| {
        let project = project.get()?;
        let route = route.get()?;
        let root = project.path().to_string();
        let path = route.directory.unwrap_or_else(|| root.clone());
        let context = (project.id().clone(), root);
        let directory = if route.uploads {
            FilesDirectory::try_uploads(path, context)
        } else {
            FilesDirectory::try_new(path, Some(context))
        };
        directory.ok().map(FilesRoute::Directory)
    });
    let navigate = use_switching_navigate();
    let files = FilesRouteContext {
        current: current.into(),
        navigate: Callback::new(move |destination: FilesRoute| {
            let Some(mut workspace) = route.get_untracked() else {
                return;
            };
            let (url, animation) = if let FilesRoute::Directory(directory) = &destination
                && directory.project().map(|(id, _)| id) == Some(&workspace.project)
            {
                workspace.section = ProjectSection::Files;
                workspace.directory = Some(directory.path().to_owned());
                workspace.uploads = directory.is_uploads();
                (workspace.url(), SwitchAnimation::Crossfade)
            } else {
                (
                    super::files_route_view::files_url(&destination),
                    SwitchAnimation::Push,
                )
            };
            navigate(&url, NavigateOptions::default(), Some(animation));
        }),
    };
    view! {
        <Show when=move || files_visited.get()>
            <div
                class="project-workspace-files"
                data-inactive=move || (section.get() != ProjectSection::Files).to_string()
            >
                <ProjectFiles navigation=files />
            </div>
        </Show>
        <Show when=move || {
            shown.get() && section.get() == ProjectSection::Settings
        }>
            {move || {
                project_id.get().map(|project_id| view! { <ProjectSettings project_id /> })
            }}
        </Show>
        {move || {
            project_id
                .get()
                .map(|project_id| {
                    view! {
                        <WorkspaceAppFrames
                            context=context.clone()
                            project_id
                            route
                            section
                            panel_shown=shown
                        />
                    }
                })
        }}
    }
}

/// What a context shows over its terminal: its project's tasks, while its route opens them.
#[component]
pub(super) fn ProjectWorkspaceOverlay(name: HostSession) -> impl IntoView {
    let routes = expect_context::<WorkspaceRoutes>();
    let sheet = expect_context::<TasksSheetNavigation>();
    let shown =
        expect_context::<crate::views::projects::workspace_navigation::WorkspacePanelVisible>().0;
    let navigation = super::application_navigation::use_app_navigation();
    let context = name.clone();
    let route = Memo::new(move |_| routes.for_session(&name));
    let projects = use_list_projects();
    let project_id = Memo::new(move |_| {
        let id = route.with(|route| route.as_ref().map(|route| route.project.clone()))?;
        projects
            .get()?
            .ok()?
            .into_iter()
            .any(|project| project.id() == &id)
            .then_some(id)
    });
    let tasks = TasksSheetRoute {
        state: Signal::derive(move || {
            route.with(|route| route.as_ref().map_or_default(|route| route.tasks.clone()))
        }),
        select: Callback::new(move |task: Option<pwf_models::task::TaskId>| {
            if let Some(route) = route.get_untracked() {
                sheet.show(
                    route,
                    task.map_or(TasksSheetState::List, TasksSheetState::Task),
                );
            }
        }),
        close: Callback::new(move |()| {
            if let Some(route) = route.get_untracked() {
                sheet.show(route, TasksSheetState::Closed);
            }
        }),
    };
    let on_started = Callback::new(move |session| navigation.terminal.created(session));
    move || {
        project_id.get().map(|project| {
            view! { <TasksSheet project context=context.clone() route=tasks shown on_started /> }
        })
    }
}

/// How the tasks sheet moves through history.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TasksSheetStep {
    Stay,
    Push,
    Replace,
    /// Goes back this many entries, to where the sheet showed what is asked.
    Back(u8),
}

/// The history entries the tasks sheet pushed in one context, so closing the sheet, or a task it
/// opened, goes back to where it opened and the browser's back closes them too.
#[derive(Clone, Debug, Default)]
struct TasksSheetHistory {
    context: Option<WorkspaceRoute>,
    /// Entries above the context's route without the sheet, when known.
    depth: Option<u8>,
    /// The task shown was pushed above the list.
    task_from_list: bool,
}

impl TasksSheetHistory {
    fn same_context(&self, route: &WorkspaceRoute) -> bool {
        self.context
            .as_ref()
            .is_some_and(|context| context.same_context(route))
    }

    /// Notes the workspace route now shown: leaving the context or closing the sheet forgets its
    /// entries, and going back from a task it pushed drops that entry.
    fn observe(&mut self, current: Option<&WorkspaceRoute>) {
        match current
            .filter(|route| self.same_context(route))
            .map(|route| &route.tasks)
        {
            None | Some(TasksSheetState::Closed) => *self = Self::default(),
            Some(TasksSheetState::List) if self.task_from_list => {
                self.task_from_list = false;
                self.depth = self.depth.and_then(|depth| depth.checked_sub(1));
            }
            Some(TasksSheetState::List | TasksSheetState::Task(_)) => {}
        }
    }

    fn step(&mut self, route: &WorkspaceRoute, to: &TasksSheetState) -> TasksSheetStep {
        if !self.same_context(route) {
            *self = Self {
                context: Some(route.clone()),
                ..Self::default()
            };
        }
        match (&route.tasks, to) {
            (from, to) if from == to => TasksSheetStep::Stay,
            (TasksSheetState::Closed, _) => {
                self.depth = Some(1);
                self.task_from_list = false;
                TasksSheetStep::Push
            }
            (TasksSheetState::List, TasksSheetState::Task(_)) => {
                self.depth = self.depth.map(|depth| depth.saturating_add(1));
                self.task_from_list = true;
                TasksSheetStep::Push
            }
            (TasksSheetState::Task(_), TasksSheetState::List) if self.task_from_list => {
                self.task_from_list = false;
                self.depth = self.depth.and_then(|depth| depth.checked_sub(1));
                TasksSheetStep::Back(1)
            }
            (_, TasksSheetState::Closed) => {
                self.task_from_list = false;
                match self.depth.take() {
                    Some(depth) if depth > 0 => TasksSheetStep::Back(depth),
                    Some(_) | None => TasksSheetStep::Replace,
                }
            }
            (TasksSheetState::Task(_), TasksSheetState::List | TasksSheetState::Task(_))
            | (TasksSheetState::List, TasksSheetState::List) => TasksSheetStep::Replace,
        }
    }
}

/// Shows what a context's route asks of its tasks sheet, through history as
/// [`TasksSheetHistory`] decides.
#[derive(Clone, Copy)]
struct TasksSheetNavigation {
    history: StoredValue<TasksSheetHistory>,
    navigate: Callback<(WorkspaceRoute, bool)>,
}

impl TasksSheetNavigation {
    fn provide(current: Memo<Option<(HostSession, WorkspaceRoute)>>) -> Self {
        let navigate = use_guarded_navigate();
        let history = StoredValue::new(TasksSheetHistory::default());
        Effect::new(move |_| {
            current.with(|current| {
                let route = current.as_ref().map(|(_, route)| route);
                history.update_value(|history| history.observe(route));
            });
        });
        let sheet = Self {
            history,
            navigate: Callback::new(move |(route, replace): (WorkspaceRoute, bool)| {
                navigate(
                    &route.url(),
                    NavigateOptions {
                        replace,
                        ..NavigateOptions::default()
                    },
                );
            }),
        };
        provide_context(sheet);
        sheet
    }

    fn show(self, mut route: WorkspaceRoute, tasks: TasksSheetState) {
        if route.section != ProjectSection::Terminal {
            return;
        }
        let mut step = TasksSheetStep::Stay;
        self.history
            .update_value(|history| step = history.step(&route, &tasks));
        route.tasks = tasks;
        match step {
            TasksSheetStep::Stay => {}
            TasksSheetStep::Push => self.navigate.run((route, false)),
            TasksSheetStep::Replace => self.navigate.run((route, true)),
            TasksSheetStep::Back(depth) => {
                if window()
                    .history()
                    .and_then(|history| history.go_with_delta(-i32::from(depth)))
                    .is_err()
                {
                    self.navigate.run((route, true));
                }
            }
        }
    }
}

/// The context's frame for each configured app.
#[component]
fn WorkspaceAppFrames(
    context: HostSession,
    project_id: ProjectId,
    route: Memo<Option<WorkspaceRoute>>,
    section: Memo<ProjectSection>,
    panel_shown: Memo<bool>,
) -> impl IntoView {
    let apps = use_listed_apps();
    let loaded = use_listed_apps_loaded();
    // A route can name an app the configuration no longer lists, which has no frame to show.
    let unlisted = Memo::new(move |_| {
        let app = section.with(|section| section.app().cloned())?;
        let listed = apps.with(|apps| apps.iter().any(|listed| listed.id == app));
        (loaded.get() && !listed).then_some(app)
    });
    view! {
        {move || {
            unlisted
                .get()
                .map(|app| {
                    view! {
                        <div class="project-workspace-app">
                            <div class="app-frame">
                                <AppFrameStatus
                                    app_name=app.to_string()
                                    notice=AppFrameNotice::NotConfigured
                                />
                            </div>
                        </div>
                    }
                })
        }}
        <For each=move || apps.get() key=|app| app.id.clone() let:app>
            <WorkspaceAppFrame
                app=app.id
                context=context.clone()
                project_id=project_id.clone()
                route
                section
                panel_shown
            />
        </For>
    }
}

/// An app's frame in one context, mounted on its tab's first visit and kept, hidden, while the
/// page-wide bound on mounted frames allows.
#[component]
fn WorkspaceAppFrame(
    app: AppId,
    context: HostSession,
    project_id: ProjectId,
    route: Memo<Option<WorkspaceRoute>>,
    section: Memo<ProjectSection>,
    panel_shown: Memo<bool>,
) -> impl IntoView {
    let frames = AppFrames::expect();
    let key = AppFrameKey::Workspace {
        context: context.clone(),
        app: app.clone(),
    };
    let selected_app = app.clone();
    let selected = Memo::new(move |_| section.with(|section| section.app() == Some(&selected_app)));
    let shown = Memo::new(move |_| panel_shown.get() && selected.get());
    let shown_key = key.clone();
    Effect::new(move |_| {
        if shown.get() {
            frames.show(&shown_key);
        }
    });
    let mounted_key = key.clone();
    let mounted = Memo::new(move |_| frames.is_mounted(&mounted_key));
    let cleanup_key = key.clone();
    on_cleanup(move || frames.unmount(&cleanup_key));
    let link = Signal::derive(move || {
        selected
            .get()
            .then(|| route.with(|route| route.as_ref().map(|route| route.link.clone())))
            .flatten()
    });
    let routes = expect_context::<WorkspaceRoutes>();
    let navigate = use_guarded_navigate();
    let location_app = app.clone();
    let on_location = Callback::new(move |reported: AppLink| {
        let Some(route) = routes.note_app_link(&context, &location_app, reported) else {
            return;
        };
        navigate(
            &route.url(),
            NavigateOptions {
                replace: true,
                scroll: false,
                ..NavigateOptions::default()
            },
        );
    });
    view! {
        <Show when=move || mounted.get()>
            <div class="project-workspace-app" data-inactive=move || (!selected.get()).to_string()>
                <AppFrame
                    app=app.clone()
                    project=Some(project_id.clone())
                    key=key.clone()
                    shown
                    link
                    on_location
                />
            </div>
        </Show>
    }
}

#[component]
fn ProjectFiles(navigation: FilesRouteContext) -> impl IntoView {
    crate::views::files::files_view_state::provide_files_state();
    view! { <FilesView navigation /> }
}

#[component]
fn ProjectSettings(project_id: ProjectId) -> impl IntoView {
    let app_bar = RoutedAppBarController::provide();
    let workspace = expect_context::<ProjectWorkspaceNavigation>();
    let guide = Memo::new(move |_| app_bar.guide());
    view! {
        <div class="project-workspace-settings">
            <AppBar title=app_bar.title() guide on_back=workspace.leave_settings>
                {move || app_bar.action()}
            </AppBar>
            <ProjectDetail project_id />
        </div>
    }
}

/// Reads the contexts this browser remembers, a context saved without its machine as on
/// `gateway`.
fn restore_contexts(gateway: &GatewayMachine) -> Vec<WorkspaceRoute> {
    workspace_storage()
        .and_then(|storage| CONTEXTS_STORAGE_KEY.read(&storage).ok().flatten())
        .map_or_default(|saved| {
            saved
                .0
                .into_iter()
                .map(|route| route.named_from(gateway))
                .collect()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(url: &str) -> WorkspaceRoute {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        WorkspaceRoute::parse(path, query).unwrap()
    }

    /// Takes one step and notes the route it lands on, as the page would.
    fn walk(history: &mut TasksSheetHistory, from: &str, to: &str) -> TasksSheetStep {
        let (from, to) = (route(from), route(to));
        let step = history.step(&from, &to.tasks);
        history.observe(Some(&to));
        step
    }

    #[test]
    fn the_tasks_sheet_goes_back_through_the_entries_it_pushed() {
        let terminal = "/workspaces/projects/MUX/1/terminal";
        let list = "/workspaces/projects/MUX/1/terminal?tasks=1";
        let task = "/workspaces/projects/MUX/1/terminal?task=MUX-0001";
        let mut history = TasksSheetHistory::default();

        assert_eq!(walk(&mut history, terminal, list), TasksSheetStep::Push);
        assert_eq!(walk(&mut history, list, task), TasksSheetStep::Push);
        assert_eq!(walk(&mut history, task, list), TasksSheetStep::Back(1));
        assert_eq!(walk(&mut history, list, task), TasksSheetStep::Push);
        assert_eq!(
            walk(&mut history, task, terminal),
            TasksSheetStep::Back(2),
            "closing from a task leaves both entries"
        );
        assert_eq!(walk(&mut history, terminal, terminal), TasksSheetStep::Stay);
    }

    #[test]
    fn the_browser_back_from_a_task_keeps_the_sheet_s_count() {
        let terminal = "/workspaces/projects/MUX/1/terminal";
        let list = "/workspaces/projects/MUX/1/terminal?tasks=1";
        let task = "/workspaces/projects/MUX/1/terminal?task=MUX-0001";
        let mut history = TasksSheetHistory::default();
        walk(&mut history, terminal, list);
        walk(&mut history, list, task);

        history.observe(Some(&route(list)));

        assert_eq!(walk(&mut history, list, terminal), TasksSheetStep::Back(1));
    }

    #[test]
    fn a_sheet_a_link_opened_closes_in_place() {
        let list = "/workspaces/projects/MUX/1/terminal?tasks=1";
        let task = "/workspaces/projects/MUX/1/terminal?task=MUX-0001";
        let terminal = "/workspaces/projects/MUX/1/terminal";
        let mut history = TasksSheetHistory::default();
        history.observe(Some(&route(task)));

        assert_eq!(walk(&mut history, task, list), TasksSheetStep::Replace);
        assert_eq!(walk(&mut history, list, terminal), TasksSheetStep::Replace);

        let mut history = TasksSheetHistory::default();
        walk(&mut history, terminal, list);
        history.observe(Some(&route("/workspaces/projects/MUX/2/terminal?tasks=1")));
        assert_eq!(
            walk(
                &mut history,
                "/workspaces/projects/MUX/2/terminal?tasks=1",
                "/workspaces/projects/MUX/2/terminal"
            ),
            TasksSheetStep::Replace,
            "another context's sheet did not push the entries"
        );
    }

    #[test]
    fn settings_return_to_the_section_they_opened_from() {
        let files = route("/workspaces/projects/MUX/2/files?directory=%2Fwork");
        let mut returns = SettingsReturns::default();
        let settings = returns.open(&files);
        assert_eq!(settings.section, ProjectSection::Settings);
        assert_eq!(
            route(&settings.url()),
            settings,
            "settings still parse as a route"
        );
        returns.observe(Some(&settings));
        assert_eq!(returns.leave(&settings), SettingsExit::History);

        let other = route("/workspaces/projects/MUX/1/terminal");
        returns.observe(Some(&other));
        returns.observe(Some(&settings));
        assert_eq!(
            returns.leave(&settings),
            SettingsExit::Navigate(files.clone())
        );

        returns.open(&files);
        returns.observe(Some(&settings));
        returns.observe(None);
        returns.observe(Some(&settings));
        assert_eq!(
            returns.leave(&settings),
            SettingsExit::Navigate(files),
            "going Home leaves history no way back to Files"
        );
    }

    #[test]
    fn settings_opened_from_an_app_go_back_in_history_to_its_link() {
        let app = route("/workspaces/projects/MUX/1/apps/heron?link=rounds%2Fa%2F");
        let mut returns = SettingsReturns::default();
        let settings = returns.open(&app);
        let shown = route(&settings.url());
        returns.observe(Some(&shown));
        assert_eq!(returns.leave(&shown), SettingsExit::History);
        returns.observe(Some(&route("/workspaces/projects/MUX/1/terminal")));
        returns.observe(Some(&shown));
        assert_eq!(returns.leave(&shown), SettingsExit::Navigate(app));
    }

    #[test]
    fn settings_reached_without_the_gear_return_to_terminal() {
        let settings = route("/workspaces/projects/MUX/2/settings");
        let mut returns = SettingsReturns::default();
        returns.observe(Some(&settings));
        assert_eq!(
            returns.leave(&settings),
            SettingsExit::Navigate(route("/workspaces/projects/MUX/2/terminal"))
        );
    }

    #[test]
    fn items_open_in_their_projects_latest_context_on_the_apps_section() {
        let heron = AppId::try_new("heron".to_owned()).unwrap();
        let link = AppLink::try_new("rounds/dawn/2/".to_owned()).unwrap();
        let mux = ProjectId::try_new("MUX".to_owned()).unwrap();
        let saved = [
            route("/workspaces/projects/OTH/1/terminal"),
            route("/workspaces/projects/MUX/rig:3/files?directory=%2Fwork"),
            route("/workspaces/projects/MUX/2/terminal"),
        ];
        let destination = |project: Option<&ProjectId>, saved: &[WorkspaceRoute]| {
            app_item_destination(
                project,
                saved,
                heron.clone(),
                link.clone(),
                &GatewayMachine::default(),
            )
        };
        assert_eq!(
            destination(Some(&mux), &saved),
            AppItemDestination::Workspace(route(
                "/workspaces/projects/MUX/rig:3/apps/heron?directory=%2Fwork&link=rounds%2Fdawn%2F2%2F"
            ))
        );
        assert_eq!(
            destination(Some(&mux), &saved[..1]),
            AppItemDestination::Workspace(route(
                "/workspaces/projects/MUX/1/apps/heron?link=rounds%2Fdawn%2F2%2F"
            )),
            "a project without a saved context opens its first session"
        );
        assert_eq!(
            destination(None, &saved),
            AppItemDestination::Screen {
                app: heron.clone(),
                link: link.clone()
            }
        );
    }

    #[test]
    fn a_device_with_a_passcode_forgets_the_saved_contexts() {
        assert!(
            crate::views::connections::device_lock::passcode_marker::reveals_workspace(
                CONTEXTS_STORAGE_KEY.name()
            )
        );
    }

    #[test]
    fn saved_workspace_contexts_preserve_valid_routes_and_bound_recovery() {
        let route = "/workspaces/projects/mux/2/files?directory=%2Fwork";
        let app = "/workspaces/projects/mux/3/apps/heron?link=rounds%2Fdawn%2F2%2F";
        let Ok(decoded) = app.parse::<SavedWorkspaceContexts>();
        assert_eq!(decoded.to_string(), app, "app sections keep their link");
        let stored = std::iter::repeat_n(route, CONTEXTS_MAX + 1)
            .chain(std::iter::once("invalid"))
            .collect::<Vec<_>>()
            .join("\n");
        let Ok(decoded) = stored.parse::<SavedWorkspaceContexts>();
        assert_eq!(decoded.0.len(), CONTEXTS_MAX);
        assert_eq!(decoded.0[0].project.as_ref(), "MUX");
        assert_eq!(decoded.to_string().lines().count(), CONTEXTS_MAX);
    }
}
