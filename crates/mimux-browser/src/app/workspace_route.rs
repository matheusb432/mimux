use mimux_models::{
    GatewayMachine, HostSession, Project, ProjectId, ProjectSessionIndex, RemoteHost,
    apps::{AppId, AppLink},
};
use pwf_models::task::TaskId;

use crate::views::{
    apps::app_screen_view::LINK_QUERY, projects::workspace_navigation::ProjectSection,
    tasks::tasks_sheet::TasksSheetState,
};

pub(super) const WORKSPACES_SEGMENT: &str = "workspaces";
pub(super) const PROJECTS_SEGMENT: &str = "projects";
pub(super) const PROJECT_PARAMETER: &str = "project";
pub(super) const SLOT_PARAMETER: &str = "slot";
pub(super) const SECTION_PARAMETER: &str = "section";
pub(super) const TERMINAL_QUERY: &str = "term";
pub(super) const SECTION_QUERY: &str = "view";
pub(super) const DIRECTORY_QUERY: &str = "directory";
pub(super) const UPLOADS_QUERY: &str = "uploads";
pub(super) const TASKS_QUERY: &str = "tasks";
pub(super) const TASK_QUERY: &str = "task";
/// The segment of the section that listed a project's tasks before they moved over its terminal;
/// such a URL opens the Terminal section with the tasks shown.
const LEGACY_TASKS_SEGMENT: &str = "tasks";
pub(super) const ENABLED_QUERY_VALUE: &str = "1";

/// URL slot `host:n + 1` addresses the project session with index `n` on the machine `host`, so
/// slot `tower:1` is tower's canonical session; a slot without a host, as URLs from before the app
/// named every session's machine have, addresses the box the app calls.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspaceSlot {
    host: Option<RemoteHost>,
    index: ProjectSessionIndex,
}

impl WorkspaceSlot {
    fn parse(value: &str) -> Option<Self> {
        let (host, ordinal) = match value.split_once(':') {
            Some((host, ordinal)) => (Some(RemoteHost::try_new(host.to_owned()).ok()?), ordinal),
            None => (None, value),
        };
        let leading_digit_is_nonzero = ordinal
            .as_bytes()
            .first()
            .is_some_and(|byte| matches!(byte, b'1'..=b'9'));
        if !leading_digit_is_nonzero || !ordinal.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let ordinal = ordinal.parse::<u64>().ok()?;
        let index = u32::try_from(ordinal.checked_sub(1)?).ok()?;
        Some(Self {
            host,
            index: ProjectSessionIndex::new(index),
        })
    }

    fn segment(&self) -> String {
        let place = (u64::from(self.index.get()) + 1).to_string();
        match &self.host {
            Some(host) => format!("{host}:{place}"),
            None => place,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkspaceRoute {
    pub project: ProjectId,
    slot: WorkspaceSlot,
    pub section: ProjectSection,
    pub directory: Option<String>,
    pub uploads: bool,
    /// Where an app section's frame opens; URLs carry it only for app sections.
    pub link: AppLink,
    /// What the Terminal section shows of the project's tasks; URLs carry it only for that
    /// section.
    pub tasks: TasksSheetState,
}

impl WorkspaceRoute {
    pub fn parse(path: &str, query: &str) -> Option<Self> {
        let mut segments = path.strip_prefix('/')?.split('/');
        if segments.next()? != WORKSPACES_SEGMENT || segments.next()? != PROJECTS_SEGMENT {
            return None;
        }
        let project = ProjectId::try_new(segments.next()?.to_owned()).ok()?;
        let slot = WorkspaceSlot::parse(segments.next()?)?;
        let (section, mut tasks_open) = match segments.next()? {
            ProjectSection::APPS => (
                ProjectSection::App(AppId::try_new(segments.next()?.to_owned()).ok()?),
                false,
            ),
            LEGACY_TASKS_SEGMENT => (ProjectSection::Terminal, true),
            section => (ProjectSection::parse_fixed(section)?, false),
        };
        if segments.next().is_some() {
            return None;
        }
        let query = url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes());
        let mut route = Self {
            project,
            slot,
            section,
            directory: None,
            uploads: false,
            link: AppLink::default(),
            tasks: TasksSheetState::Closed,
        };
        let mut task = None;
        for (key, value) in query {
            match key.as_ref() {
                DIRECTORY_QUERY => route.directory = Some(value.into_owned()),
                UPLOADS_QUERY => route.uploads = value == ENABLED_QUERY_VALUE,
                LINK_QUERY if route.section.app().is_some() => {
                    route.link = AppLink::try_new(value.into_owned()).unwrap_or_default();
                }
                TASKS_QUERY => tasks_open |= value == ENABLED_QUERY_VALUE,
                TASK_QUERY => task = TaskId::try_new(value.into_owned()).ok(),
                _ => {}
            }
        }
        if route.section == ProjectSection::Terminal {
            route.tasks = match task {
                Some(task) => TasksSheetState::Task(task),
                None if tasks_open => TasksSheetState::List,
                None => TasksSheetState::Closed,
            };
        }
        Some(route)
    }

    /// Whether `path` names the retired Tasks section, which shows as the Terminal section's URL.
    pub fn names_retired_tasks_section(path: &str) -> bool {
        let mut segments = path.rsplit('/');
        segments.next() == Some(LEGACY_TASKS_SEGMENT)
            && segments.next() != Some(ProjectSection::APPS)
    }

    pub fn for_session(project: &Project, session: &HostSession) -> Option<Self> {
        let index = project.mux_session_name().session_index(session.name())?;
        Some(Self {
            project: project.id().clone(),
            slot: WorkspaceSlot {
                host: session.host().cloned(),
                index,
            },
            section: ProjectSection::Terminal,
            directory: None,
            uploads: false,
            link: AppLink::default(),
            tasks: TasksSheetState::Closed,
        })
    }

    /// The project's first session, at the slot its canonical session takes.
    pub fn first_session(project: ProjectId, section: ProjectSection) -> Self {
        Self {
            project,
            slot: WorkspaceSlot {
                host: None,
                index: ProjectSessionIndex::CANONICAL,
            },
            section,
            directory: None,
            uploads: false,
            link: AppLink::default(),
            tasks: TasksSheetState::Closed,
        }
    }

    /// Whether the slot names a machine while `gateway` has not named itself, so whether that
    /// machine is the box the app calls, and the session local or remote, is still unknown.
    pub fn awaits_gateway_name(&self, gateway: &GatewayMachine) -> bool {
        self.slot.host.is_some() && gateway.name().is_none()
    }

    /// The route with a slot that names no host taken as on `gateway`.
    #[must_use]
    pub fn named_from(mut self, gateway: &GatewayMachine) -> Self {
        if self.slot.host.is_none() {
            self.slot.host = gateway.host().cloned();
        }
        self
    }

    pub fn same_context(&self, other: &Self) -> bool {
        self.project == other.project && self.slot == other.slot
    }

    pub fn session(&self, projects: &[Project]) -> Option<HostSession> {
        let project = projects
            .iter()
            .find(|project| project.id() == &self.project)?;
        let name = project.mux_session_name().session_name(self.slot.index);
        if projects.iter().any(|other| {
            other.id() != project.id() && other.mux_session_name().as_ref() == name.as_ref()
        }) {
            return None;
        }
        Some(match &self.slot.host {
            Some(host) => HostSession::remote(host.clone(), name),
            None => HostSession::local(name),
        })
    }

    pub fn url(&self) -> String {
        let section = &self.section;
        let path = format!(
            "/{WORKSPACES_SEGMENT}/{PROJECTS_SEGMENT}/{}/{}/{section}",
            self.project.to_string().to_ascii_lowercase(),
            self.slot.segment()
        );
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(directory) = &self.directory {
            query.append_pair(DIRECTORY_QUERY, directory);
        }
        if self.uploads {
            query.append_pair(UPLOADS_QUERY, ENABLED_QUERY_VALUE);
        }
        if self.section.app().is_some() && !self.link.as_ref().is_empty() {
            query.append_pair(LINK_QUERY, self.link.as_ref());
        }
        if self.section == ProjectSection::Terminal {
            match &self.tasks {
                TasksSheetState::Closed => {}
                TasksSheetState::List => {
                    query.append_pair(TASKS_QUERY, ENABLED_QUERY_VALUE);
                }
                TasksSheetState::Task(task) => {
                    query.append_pair(TASK_QUERY, task.as_ref());
                }
            }
        }
        let query = query.finish();
        if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_section_carries_the_tasks_it_shows() {
        let task =
            WorkspaceRoute::parse("/workspaces/projects/mux/2/terminal", "task=MUX-0496").unwrap();
        assert_eq!(
            task.tasks,
            TasksSheetState::Task(TaskId::try_new("MUX-0496".to_owned()).unwrap())
        );
        assert_eq!(
            task.url(),
            "/workspaces/projects/mux/2/terminal?task=MUX-0496"
        );
        let list = WorkspaceRoute::parse("/workspaces/projects/mux/2/terminal", "tasks=1").unwrap();
        assert_eq!(list.tasks, TasksSheetState::List);
        assert_eq!(list.url(), "/workspaces/projects/mux/2/terminal?tasks=1");

        let files =
            WorkspaceRoute::parse("/workspaces/projects/mux/2/files", "tasks=1&task=MUX-0496")
                .unwrap();
        assert_eq!(
            files.tasks,
            TasksSheetState::Closed,
            "only the Terminal section shows tasks"
        );
    }

    #[test]
    fn the_retired_tasks_section_opens_the_terminal_with_its_tasks_shown() {
        let list = WorkspaceRoute::parse("/workspaces/projects/mux/2/tasks", "").unwrap();
        assert_eq!(list.section, ProjectSection::Terminal);
        assert_eq!(list.url(), "/workspaces/projects/mux/2/terminal?tasks=1");

        assert!(WorkspaceRoute::names_retired_tasks_section(
            "/workspaces/projects/mux/2/tasks"
        ));
        assert!(!WorkspaceRoute::names_retired_tasks_section(
            "/workspaces/projects/mux/2/apps/tasks"
        ));

        let task =
            WorkspaceRoute::parse("/workspaces/projects/mux/2/tasks", "task=MUX-0496").unwrap();
        assert_eq!(
            task.url(),
            "/workspaces/projects/mux/2/terminal?task=MUX-0496"
        );
    }

    #[test]
    fn workspace_routes_preserve_slot_and_file_location() {
        let route = WorkspaceRoute::parse(
            "/workspaces/projects/mux/2/files",
            "directory=%2Fwork%2Fa%20b&uploads=1",
        )
        .unwrap();
        assert_eq!(route.project.as_ref(), "MUX");
        assert_eq!(
            route.slot,
            WorkspaceSlot {
                host: None,
                index: ProjectSessionIndex::new(1)
            }
        );
        assert_eq!(
            route.url(),
            "/workspaces/projects/mux/2/files?directory=%2Fwork%2Fa+b&uploads=1"
        );
        for path in [
            "/workspaces/projects/mux/0/files",
            "/workspaces/projects/mux/01/files",
            "/workspaces/projects/mux/4294967297/files",
            "/workspaces/projects/mux/1/unknown",
            "/workspaces/projects/mux/1/files/extra",
            "/workspaces/projects/mux/-rig:1/files",
            "/workspaces/projects/mux/rig:0/files",
        ] {
            assert!(WorkspaceRoute::parse(path, "").is_none(), "{path}");
        }
    }

    #[test]
    fn an_app_item_push_opens_the_items_project_on_the_apps_section_at_its_link() {
        use mimux_models::{
            ProjectId, PushNotification,
            apps::{
                AppName,
                items::{AppItem, AppItemDetail, AppItemId, AppItemState, AppItemTitle},
            },
        };

        let app = AppId::try_new("heron".to_owned()).unwrap();
        let item = AppItem {
            id: AppItemId::try_new("dawn/2".to_owned()).unwrap(),
            title: AppItemTitle::try_new("Dawn, round 2".to_owned()).unwrap(),
            detail: AppItemDetail::default(),
            state: AppItemState::NeedsYou,
            since: None,
            path: None,
            link: AppLink::try_new("rounds/dawn/2/?view=grid".to_owned()).unwrap(),
            project: Some(ProjectId::try_new("MUX".to_owned()).unwrap()),
        };
        let pushed = PushNotification::for_app_item(
            &app,
            &AppName::try_new("Heron".to_owned()).unwrap(),
            &item,
        );
        let (path, query) = pushed.navigate_path().split_once('?').unwrap();
        let route = WorkspaceRoute::parse(path, query).unwrap();
        assert_eq!(route.project, ProjectId::try_new("MUX".to_owned()).unwrap());
        assert_eq!(route.section, ProjectSection::App(app));
        assert_eq!(route.link, item.link);
        assert_eq!(
            route,
            WorkspaceRoute {
                section: route.section.clone(),
                link: route.link.clone(),
                ..WorkspaceRoute::first_session(route.project.clone(), ProjectSection::Terminal)
            },
            "it opens the project's first session on the box in use"
        );
    }

    #[test]
    fn app_sections_carry_their_link_and_drop_an_unusable_one() {
        let route = WorkspaceRoute::parse(
            "/workspaces/projects/mux/2/apps/heron",
            "link=rounds%2Fdawn%2F2%2F%3Fview%3Dgrid&directory=%2Fwork",
        )
        .unwrap();
        assert_eq!(
            route.section,
            ProjectSection::App(AppId::try_new("heron".to_owned()).unwrap())
        );
        assert_eq!(route.link.as_ref(), "rounds/dawn/2/?view=grid");
        assert_eq!(
            WorkspaceRoute::parse(
                "/workspaces/projects/mux/2/apps/heron",
                route.url().split_once('?').unwrap().1
            ),
            Some(route.clone()),
            "the URL reads back as the same route"
        );
        assert_eq!(
            route.url(),
            "/workspaces/projects/mux/2/apps/heron?directory=%2Fwork&link=rounds%2Fdawn%2F2%2F%3Fview%3Dgrid"
        );

        let oversized = "a".repeat(AppLink::BYTES_MAX + 1);
        for link in [
            "..%2Fsecret",
            "rounds%2F..%2F..%2Fsecret",
            "%2Fabsolute",
            &oversized,
        ] {
            let route = WorkspaceRoute::parse(
                "/workspaces/projects/mux/1/apps/heron",
                &format!("link={link}"),
            )
            .unwrap();
            assert_eq!(route.link, AppLink::default(), "{link} opens the root");
            assert_eq!(route.url(), "/workspaces/projects/mux/1/apps/heron");
        }

        let files =
            WorkspaceRoute::parse("/workspaces/projects/mux/1/files", "link=rounds%2F").unwrap();
        assert_eq!(
            files.link,
            AppLink::default(),
            "only app sections keep a link"
        );
        for path in [
            "/workspaces/projects/mux/1/apps",
            "/workspaces/projects/mux/1/apps/Heron",
            "/workspaces/projects/mux/1/apps/her_on",
            "/workspaces/projects/mux/1/apps/heron/rounds",
            "/workspaces/projects/mux/1/terminal/heron",
        ] {
            assert!(WorkspaceRoute::parse(path, "").is_none(), "{path}");
        }
    }

    fn project(id: &str, canonical: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            mimux_models::ProjectName::try_new(id.to_owned()).unwrap(),
            mimux_models::ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            mimux_models::ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            None,
            mimux_models::ProjectStatus::Active,
        )
    }

    #[test]
    fn a_slot_naming_a_machine_waits_for_the_gateway_to_name_itself() {
        let unnamed = GatewayMachine::new(None);
        let tower = GatewayMachine::new(Some(
            mimux_models::MachineName::try_new("tower".to_owned()).unwrap(),
        ));
        let named = WorkspaceRoute::parse("/workspaces/projects/mux/tower:1/terminal", "").unwrap();
        let plain = WorkspaceRoute::parse("/workspaces/projects/mux/1/terminal", "").unwrap();

        assert!(named.awaits_gateway_name(&unnamed));
        assert!(!named.awaits_gateway_name(&tower));
        assert!(!plain.awaits_gateway_name(&unnamed));
    }

    #[test]
    fn slots_address_any_session_index_unless_another_project_owns_the_name() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let session = |path: &str| {
            WorkspaceRoute::parse(path, "")
                .unwrap()
                .session(&projects)
                .map(|name| name.to_string())
        };

        assert_eq!(
            session("/workspaces/projects/mux/1/terminal").as_deref(),
            Some("mux")
        );
        assert_eq!(
            session("/workspaces/projects/mux/13/terminal").as_deref(),
            Some("mux-12")
        );
        assert_eq!(session("/workspaces/projects/mux/2/terminal"), None);

        assert_eq!(
            session("/workspaces/projects/mux/rig:3/terminal").as_deref(),
            Some("rig: mux-2")
        );
        let name = mimux_models::SessionName::try_new("mux-12".to_owned()).unwrap();
        assert_eq!(
            WorkspaceRoute::for_session(&projects[0], &HostSession::local(name.clone()))
                .unwrap()
                .url(),
            "/workspaces/projects/mux/13/terminal"
        );
        let rig = RemoteHost::try_new("rig".to_owned()).unwrap();
        assert_eq!(
            WorkspaceRoute::for_session(&projects[0], &HostSession::remote(rig, name))
                .unwrap()
                .url(),
            "/workspaces/projects/mux/rig:13/terminal"
        );
    }

    #[test]
    fn slots_name_only_indexed_sessions() {
        let projects = [project("MUX", "mux")];
        for path in [
            "/workspaces/projects/mux/pwf/terminal",
            "/workspaces/projects/mux/rig:gtl/terminal",
            "/workspaces/projects/mux/rig:/terminal",
        ] {
            assert!(WorkspaceRoute::parse(path, "").is_none(), "{path}");
        }
        let companion = mimux_models::SessionName::try_new("pwf-mux".to_owned()).unwrap();
        assert_eq!(
            WorkspaceRoute::for_session(&projects[0], &HostSession::local(companion)),
            None
        );
    }
}
