//! Which apps' items push, and what their notifications say.

use super::PushNotification;
use crate::{
    Project, ProjectId, ProjectStatus,
    apps::{
        AppId, AppName, AppPath,
        items::{AppItem, deepest_holder, project_paths},
    },
};

const WORKSPACE_PROJECTS_ROUTE: &str = "/workspaces/projects/";
/// The slot of a project's first session, which names no machine, so the box in use opens it.
const FIRST_SESSION_SLOT: &str = "1";
const APP_SCREEN_ROUTE: &str = "/apps/";
const APP_LINK_QUERY: &str = "link";

/// Whether an app's item may push: one under a managed project's path follows the deepest such
/// project, which pushes only while it is active and its setting allows, and one under none
/// follows the device; nothing pushes without a subscribed device.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppItemPushTargets {
    /// Whether each managed project pushes, beside its path, in the order that decides between
    /// equal paths.
    projects: Vec<(bool, AppPath)>,
    devices_subscribed: bool,
}

impl AppItemPushTargets {
    /// Equal paths go to the first in `home_order`, then in `catalog`'s order, as items are filed.
    #[must_use]
    pub fn new(catalog: &[Project], home_order: &[ProjectId], devices_subscribed: bool) -> Self {
        let managed = catalog
            .iter()
            .filter(|project| project.status().is_managed());
        Self {
            projects: project_paths(managed, home_order, |project| {
                project.status() == ProjectStatus::Active
                    && project.push_notifications().is_enabled()
            }),
            devices_subscribed,
        }
    }

    /// Whether an item filed under `path` pushes.
    #[must_use]
    pub fn admits(&self, path: Option<&AppPath>) -> bool {
        self.devices_subscribed
            && path
                .and_then(|path| deepest_holder(&self.projects, path))
                .is_none_or(|pushes| *pushes)
    }
}

impl PushNotification {
    /// Notifies that `item` of the app `app`, named `name`, needs the user, opening its link in
    /// the app: in its project's first session for an item filed under a project, and on the
    /// app's own screen otherwise.
    #[must_use]
    pub fn for_app_item(app: &AppId, name: &AppName, item: &AppItem) -> Self {
        let route = match &item.project {
            Some(project) => format!(
                "{WORKSPACE_PROJECTS_ROUTE}{}/{FIRST_SESSION_SLOT}/apps/{app}",
                project.to_string().to_ascii_lowercase()
            ),
            None => format!("{APP_SCREEN_ROUTE}{app}"),
        };
        let navigate_path = if item.link.as_ref().is_empty() {
            route
        } else {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .append_pair(APP_LINK_QUERY, item.link.as_ref())
                .finish();
            format!("{route}?{query}")
        };
        Self {
            title: format!("{name} \u{b7} {}", item.title.as_ref()),
            body: item.detail.as_ref().to_owned(),
            navigate_path,
            tag: format!("app:{app}:{}", item.id.as_ref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectPushNotifications,
        apps::{
            AppLink,
            items::{AppItemDetail, AppItemId, AppItemState, AppItemTitle},
        },
    };

    fn project(id: &str, path: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
            ProjectPath::try_new(path.into()).unwrap(),
            None,
            status,
        )
    }

    fn admits(targets: &AppItemPushTargets, path: Option<&str>) -> bool {
        let path = path.map(|path| AppPath::normalize(path).unwrap());
        targets.admits(path.as_ref())
    }

    #[test]
    fn items_follow_the_deepest_managed_project_holding_them_or_else_the_device() {
        let catalog = [
            project("GA", "/games", ProjectStatus::Active),
            project("PA", "/games/paused", ProjectStatus::PAUSED),
            project("MU", "/games/muted", ProjectStatus::Active)
                .with_push_notifications(ProjectPushNotifications::Disabled),
            project("ON", "/games/muted/on", ProjectStatus::Active)
                .with_push_notifications(ProjectPushNotifications::Enabled),
            project(
                "UN",
                "/games/unmanaged",
                ProjectStatus::Unmanaged { paused: None },
            ),
        ];
        let targets = AppItemPushTargets::new(&catalog, &[], true);
        for (path, pushes) in [
            (Some("/games/kestrel"), true),
            (Some("/games/paused/round"), false),
            (Some("/games/muted/round"), false),
            (Some("/games/muted/on/round"), true),
            (Some("/games/unmanaged/round"), true),
            (Some("/elsewhere"), true),
            (None, true),
        ] {
            assert_eq!(admits(&targets, path), pushes, "{path:?}");
        }
        let unsubscribed = AppItemPushTargets::new(&catalog, &[], false);
        assert!(!admits(&unsubscribed, None));
        assert!(!admits(&unsubscribed, Some("/games/kestrel")));
    }

    fn round(project: Option<&str>, link: &str, detail: &str) -> AppItem {
        AppItem {
            id: AppItemId::try_new("dawn/2".to_owned()).unwrap(),
            title: AppItemTitle::try_new("Dawn chorus, round 2".to_owned()).unwrap(),
            detail: AppItemDetail::try_new(detail.to_owned()).unwrap(),
            state: AppItemState::NeedsYou,
            since: None,
            path: None,
            link: AppLink::try_new(link.to_owned()).unwrap(),
            project: project.map(|id| ProjectId::try_new(id.to_owned()).unwrap()),
        }
    }

    #[test]
    fn an_item_notification_names_the_app_and_item_and_opens_its_link() {
        let app = AppId::try_new("heron".to_owned()).unwrap();
        let name = AppName::try_new("Heron".to_owned()).unwrap();
        let filed = PushNotification::for_app_item(
            &app,
            &name,
            &round(
                Some("MUX"),
                "rounds/dawn%20chorus/2/?view=grid",
                "3 clips to pick",
            ),
        );
        assert_eq!(filed.title(), "Heron \u{b7} Dawn chorus, round 2");
        assert_eq!(filed.body(), "3 clips to pick");
        assert_eq!(
            filed.navigate_path(),
            "/workspaces/projects/mux/1/apps/heron?link=rounds%2Fdawn%2520chorus%2F2%2F%3Fview%3Dgrid"
        );
        assert_eq!(filed.tag(), "app:heron:dawn/2");

        let unfiled = PushNotification::for_app_item(&app, &name, &round(None, "rounds/a/", ""));
        assert_eq!(unfiled.body(), "");
        assert_eq!(unfiled.navigate_path(), "/apps/heron?link=rounds%2Fa%2F");
        let root = PushNotification::for_app_item(&app, &name, &round(None, "", ""));
        assert_eq!(root.navigate_path(), "/apps/heron");
    }
}
