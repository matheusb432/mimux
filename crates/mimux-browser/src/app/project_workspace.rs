use std::{convert::Infallible, fmt, str::FromStr};

use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_query_map},
};
use mimux_models::{ProjectId, SessionName};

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
        unsaved_changes::use_guarded_navigate,
    },
    views::{
        files::{
            files_route::{FilesDirectory, FilesRoute, FilesRouteContext},
            files_view::FilesView,
        },
        projects::{
            api::query::use_list_projects,
            project_settings_view::project_detail_view::ProjectDetail,
            workspace_navigation::{ProjectSection, ProjectWorkspaceNavigation},
        },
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
    type Err = Infallible;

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

#[derive(Clone, Copy)]
pub(crate) struct WorkspaceRoutes {
    current: Memo<Option<(SessionName, WorkspaceRoute)>>,
    saved: RwSignal<Vec<WorkspaceRoute>>,
    projects: LocalResource<Result<Vec<mimux_models::Project>, crate::shared::grpc::RequestError>>,
}

impl WorkspaceRoutes {
    pub(super) fn leaving_settings(self, target: &SessionName) -> bool {
        self.current.with_untracked(|current| {
            current.as_ref().is_some_and(|(name, route)| {
                name != target && route.section == ProjectSection::Settings
            })
        })
    }

    fn for_session(self, name: &SessionName) -> Option<WorkspaceRoute> {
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
                    projects,
                    std::slice::from_ref(name),
                    name,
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

    pub(crate) fn url(self, name: &SessionName) -> String {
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
    let current = Memo::new(move |_| {
        let projects = projects.get()?.ok()?;
        let path = location.pathname.get();
        if let Some(route) = WorkspaceRoute::parse(&path, &location.search.get()) {
            return Some((route.session(&projects)?, route));
        }
        if path != AppRoute::TerminalSession.path() {
            return None;
        }
        let name = SessionName::try_new(query.with(|query| query.get(TERMINAL_QUERY))?).ok()?;
        let project =
            crate::views::terminal::terminal_model::project_sessions::project_for_session(
                &projects,
                std::slice::from_ref(&name),
                &name,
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
        saved: RwSignal::new(restore_contexts()),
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
        if let Some(storage) = window().local_storage().ok().flatten() {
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
            .and_then(|name| SessionName::try_new(name).ok())
    });
    let project = use_session_project(target.into());
    let section = Memo::new(move |_| {
        current.with(|current| {
            current
                .as_ref()
                .map_or(ProjectSection::Terminal, |(_, route)| route.section)
        })
    });
    let navigate = use_guarded_navigate();
    let select = Callback::new(move |section| {
        if let Some((_, mut route)) = current.get_untracked() {
            route.section = section;
            navigate(
                &route.url(),
                NavigateOptions {
                    replace: true,
                    ..NavigateOptions::default()
                },
            );
        }
    });
    let context = ProjectWorkspaceNavigation {
        section,
        project,
        select,
        target,
        section_for: Callback::new(move |name: SessionName| {
            routes
                .for_session(&name)
                .map_or(ProjectSection::Terminal, |route| route.section)
        }),
    };
    provide_context(context);
    context
}

#[component]
pub(super) fn ProjectWorkspaceContent(name: SessionName) -> impl IntoView {
    let routes = expect_context::<WorkspaceRoutes>();
    let shown =
        expect_context::<crate::views::projects::workspace_navigation::WorkspacePanelVisible>().0;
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
                .map_or(ProjectSection::Terminal, |route| route.section)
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
    let navigate = use_guarded_navigate();
    let files = FilesRouteContext {
        current: current.into(),
        navigate: Callback::new(move |destination: FilesRoute| {
            let Some(mut workspace) = route.get_untracked() else {
                return;
            };
            if let FilesRoute::Directory(directory) = &destination
                && directory.project().map(|(id, _)| id) == Some(&workspace.project)
            {
                workspace.section = ProjectSection::Files;
                workspace.directory = Some(directory.path().to_owned());
                workspace.uploads = directory.is_uploads();
                navigate(&workspace.url(), NavigateOptions::default());
            } else {
                navigate(
                    &super::files_route_view::files_url(&destination),
                    NavigateOptions::default(),
                );
            }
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
    view! {
        <div class="project-workspace-settings">
            <AppBar title=app_bar.title()>{move || app_bar.action()}</AppBar>
            <ProjectDetail project_id />
        </div>
    }
}

fn restore_contexts() -> Vec<WorkspaceRoute> {
    window()
        .local_storage()
        .ok()
        .flatten()
        .and_then(|storage| CONTEXTS_STORAGE_KEY.read(&storage).ok().flatten())
        .map(|saved| saved.0)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_workspace_contexts_preserve_valid_routes_and_bound_recovery() {
        let route = "/workspaces/projects/mux/2/files?directory=%2Fwork";
        let stored = std::iter::repeat_n(route, CONTEXTS_MAX + 1)
            .chain(std::iter::once("invalid"))
            .collect::<Vec<_>>()
            .join("\n");
        let decoded = stored.parse::<SavedWorkspaceContexts>().unwrap();
        assert_eq!(decoded.0.len(), CONTEXTS_MAX);
        assert_eq!(decoded.0[0].project.as_ref(), "MUX");
        assert_eq!(decoded.to_string().lines().count(), CONTEXTS_MAX);
    }
}
