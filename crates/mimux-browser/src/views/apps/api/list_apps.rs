use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::apps::{
    AppId, AppName, AppStartCommand,
    items::{AppIcon, AppIconFormat},
};
use mimux_wire::pb;

use crate::shared::{
    grpc::RequestError,
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
};

const LOCAL_APPS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("apps");

/// A configured app as the server listed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListedApp {
    pub(crate) id: AppId,
    pub(crate) name: AppName,
    pub(crate) start_command: Option<AppStartCommand>,
    pub(crate) state: ListedAppState,
    pub(crate) icon: Option<AppIcon>,
}

impl ListedApp {
    /// The start command as the frame shows it while the app starts: the program's file name and
    /// its arguments.
    pub(crate) fn start_command_label(&self) -> Option<String> {
        let start = self.start_command.as_ref()?;
        let program = start
            .program()
            .rsplit('/')
            .next()
            .unwrap_or(start.program());
        Some(
            std::iter::once(program)
                .chain(start.arguments().iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// Whether the app answered when the server listed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListedAppState {
    Ready,
    Stopped,
    Unreachable,
    Starting,
    StartFailed,
}

impl TryFrom<pb::LocalApp> for ListedApp {
    type Error = RequestError;

    fn try_from(app: pb::LocalApp) -> Result<Self, Self::Error> {
        let state = match app.state() {
            pb::LocalAppState::Ready => ListedAppState::Ready,
            pb::LocalAppState::Stopped => ListedAppState::Stopped,
            pb::LocalAppState::Unreachable => ListedAppState::Unreachable,
            pb::LocalAppState::Starting => ListedAppState::Starting,
            pb::LocalAppState::StartFailed => ListedAppState::StartFailed,
            pb::LocalAppState::Unspecified => return Err(RequestError::invalid_response()),
        };
        let start_command = if app.start_command.is_empty() {
            None
        } else {
            Some(
                AppStartCommand::try_new(app.start_command)
                    .map_err(|_| RequestError::invalid_response())?,
            )
        };
        // An unusable mark leaves the generic one rather than hiding the app.
        let icon = app.icon.and_then(|icon| {
            let format = match icon.format() {
                pb::AppIconFormat::Png => AppIconFormat::Png,
                pb::AppIconFormat::Svg => AppIconFormat::Svg,
                pb::AppIconFormat::Unspecified => return None,
            };
            AppIcon::try_new(format, icon.data).ok()
        });
        Ok(Self {
            id: AppId::try_new(app.id).map_err(|_| RequestError::invalid_response())?,
            name: AppName::try_new(app.name).map_err(|_| RequestError::invalid_response())?,
            start_command,
            state,
            icon,
        })
    }
}

impl From<&ListedApp> for pb::LocalApp {
    fn from(app: &ListedApp) -> Self {
        let state = match app.state {
            ListedAppState::Ready => pb::LocalAppState::Ready,
            ListedAppState::Stopped => pb::LocalAppState::Stopped,
            ListedAppState::Unreachable => pb::LocalAppState::Unreachable,
            ListedAppState::Starting => pb::LocalAppState::Starting,
            ListedAppState::StartFailed => pb::LocalAppState::StartFailed,
        };
        Self {
            id: app.id.to_string(),
            name: app.name.to_string(),
            start_command: app
                .start_command
                .as_ref()
                .map_or_default(|command| command.argv().to_vec()),
            state: state.into(),
            icon: app.icon.as_ref().map(Into::into),
        }
    }
}

#[derive(Clone, Copy)]
struct LocalApps {
    /// The last listing that loaded, kept through failed refreshes so frames stay mounted.
    listed: Memo<Vec<ListedApp>>,
    loaded: Memo<bool>,
}

/// Owns the configured apps' listing until the app shell is disposed.
pub(crate) fn provide_local_apps() {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let snapshot = expect_context::<SnapshotStore>();
    let saved = snapshot
        .restore::<pb::ListAppsResponse>(LOCAL_APPS_SNAPSHOT)
        .and_then(|response| {
            response
                .apps
                .into_iter()
                .map(ListedApp::try_from)
                .collect::<Result<Vec<_>, _>>()
                .ok()
        });
    if let Some(apps) = saved.clone() {
        query_client.set_query_local(list_apps_query(grpc_client.clone()), (), Ok(apps));
        query_client.invalidate_query(list_apps_query(grpc_client.clone()), ());
    }
    let resource = query_client.local_resource(list_apps_query(grpc_client), || ());
    let saved = StoredValue::new(saved);
    let latest = Memo::new(move |_| {
        resource
            .get()
            .and_then(Result::ok)
            .or_else(|| saved.get_value())
    });
    snapshot.follow(
        LOCAL_APPS_SNAPSHOT,
        move || latest.track(),
        move || {
            latest
                .try_with_untracked(|apps| {
                    apps.as_ref().map(|apps| pb::ListAppsResponse {
                        apps: apps.iter().map(Into::into).collect(),
                    })
                })
                .flatten()
        },
    );
    let listed = Memo::new(move |previous: Option<&Vec<ListedApp>>| {
        latest
            .get()
            .or_else(|| previous.cloned())
            .unwrap_or_default()
    });
    let loaded = Memo::new(move |previous: Option<&bool>| {
        latest.with(Option::is_some) || previous.copied().unwrap_or_default()
    });
    provide_context(LocalApps { listed, loaded });
}

fn list_apps_query(
    grpc_client: MimuxClient,
) -> QueryScopeLocal<(), Result<Vec<ListedApp>, RequestError>> {
    QueryScopeLocal::new(move || {
        let grpc_client = grpc_client.clone();
        async move {
            let response = grpc_client
                .apps()
                .list_apps(request(pb::ListAppsRequest {}))
                .await?;
            if let Some(snapshot) = use_context::<SnapshotStore>() {
                snapshot.refreshed(LOCAL_APPS_SNAPSHOT);
            }
            response
                .into_inner()
                .apps
                .into_iter()
                .map(ListedApp::try_from)
                .collect()
        }
    })
    .with_options(
        QueryOptions::new()
            .with_gc_time(Duration::from_mins(30))
            // The list changes only with a server restart; states and marks refresh on mounts.
            .with_stale_time(Duration::from_mins(5)),
    )
}

/// The configured apps in configuration order, as last listed; empty until a listing loads.
pub(crate) fn use_listed_apps() -> Memo<Vec<ListedApp>> {
    expect_context::<LocalApps>().listed
}

/// Whether a listing has loaded, so an app missing from it is not configured.
pub(crate) fn use_listed_apps_loaded() -> Memo<bool> {
    expect_context::<LocalApps>().loaded
}

/// Lists the apps again, so their states and marks follow a mount.
pub(crate) fn refresh_listed_apps(query_client: QueryClient, grpc_client: MimuxClient) {
    query_client.invalidate_query_scope(list_apps_query(grpc_client));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(start_command: &[&str], state: pb::LocalAppState) -> Result<ListedApp, RequestError> {
        ListedApp::try_from(pb::LocalApp {
            id: "heron".to_owned(),
            name: "Heron".to_owned(),
            start_command: start_command
                .iter()
                .map(|&argument| argument.to_owned())
                .collect(),
            state: state.into(),
            icon: Some(pb::AppIcon {
                format: pb::AppIconFormat::Png.into(),
                data: b"not a png".to_vec(),
            }),
        })
    }

    #[test]
    fn listed_apps_decode_their_start_command_and_drop_an_unusable_mark() {
        let app = listed(
            &["/home/ana/.local/bin/heron", "server", "start"],
            pb::LocalAppState::Stopped,
        )
        .unwrap();
        assert_eq!(app.state, ListedAppState::Stopped);
        assert_eq!(app.icon, None);
        assert_eq!(
            app.start_command_label().as_deref(),
            Some("heron server start")
        );
        assert_eq!(
            listed(&[], pb::LocalAppState::Ready)
                .unwrap()
                .start_command_label(),
            None
        );
        assert!(listed(&["bin/heron"], pb::LocalAppState::Ready).is_err());
        assert!(listed(&[], pb::LocalAppState::Unspecified).is_err());
    }
}
