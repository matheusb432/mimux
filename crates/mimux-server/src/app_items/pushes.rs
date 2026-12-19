//! Pushes the apps' items that start needing the user, through the gate.

use std::{sync::Arc, time::Duration};

use mimux_application::{
    ports::PushGateway,
    push_notifications::{
        list_app_item_push_targets::{self, ListAppItemPushTargets},
        send_app_item_push::{self, SendAppItemPush},
    },
};
use mimux_models::{
    agents::AgentTime,
    apps::{LocalApp, items::AppItem},
    push_notifications::app_items::AppItemPushTargets,
};
use tokio::{sync::broadcast, task::JoinSet};
use tokio_util::sync::CancellationToken;

use super::{AppItemsMonitor, AppSnapshots, push_gate::AppItemPushGate};
use crate::state::CommittedChange;

/// How long a stopping server waits for the item pushes in flight to go out.
const SENDS_DRAIN_MAX: Duration = Duration::from_secs(3);

pub(crate) struct AppItemPushDispatch<G> {
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) db: mimux_infra::app_db::SqliteAppDb,
    pub(crate) gateway: G,
    pub(crate) committed_changes: broadcast::Receiver<CommittedChange>,
}

impl AppItemsMonitor {
    /// Pushes each item of the apps' snapshots that starts needing the user while neither it nor
    /// its app's tab is shown, until cancelled.
    pub(crate) async fn push_items<G>(
        self,
        mut push: AppItemPushDispatch<G>,
        cancellation: CancellationToken,
    ) where
        G: PushGateway + Clone + Send + Sync + 'static,
    {
        let mut gate = AppItemPushGate::new(now());
        let mut targets = load_targets(&push).await;
        let mut snapshots = self.subscribe_push_snapshots();
        let mut views = self.0.views.subscribe();
        let mut reveals = self.0.reveals.subscribe();
        let mut observed: AppSnapshots = vec![None; self.0.apps.len()];
        let mut changes_open = true;
        let mut sends = JoinSet::new();
        loop {
            tokio::select! {
                () = cancellation.cancelled() => break,
                changed = snapshots.changed() => {
                    if changed.is_err() { break; }
                    let current = snapshots.borrow_and_update().clone();
                    let viewed = views.borrow().clone();
                    for ((app, snapshot), seen) in
                        self.0.apps.iter().zip(&current).zip(&mut observed)
                    {
                        let Some(items) = snapshot else { continue };
                        if seen.as_ref().is_some_and(|seen| Arc::ptr_eq(seen, items)) {
                            continue;
                        }
                        *seen = Some(Arc::clone(items));
                        let ready = gate.observe(&app.id, items, &targets, viewed.contains(&app.id));
                        spawn_pushes(&mut sends, &push, app, ready);
                    }
                }
                changed = views.changed() => {
                    if changed.is_err() { break; }
                    for app in views.borrow_and_update().apps() {
                        gate.viewed(app);
                    }
                }
                revealed = reveals.recv() => match revealed {
                    Ok((app, link)) => gate.revealed(&app, &link),
                    Err(broadcast::error::RecvError::Lagged(missed)) => {
                        tracing::debug!(missed, "the app item push gate missed reveals");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                change = push.committed_changes.recv(), if changes_open => {
                    match change {
                        Ok(
                            CommittedChange::ProjectCatalog
                            | CommittedChange::PushSubscriptions
                            | CommittedChange::ProfileMembership(_)
                            | CommittedChange::ProfileSettings,
                        )
                        | Err(broadcast::error::RecvError::Lagged(_)) => {
                            targets = tokio::select! {
                                () = cancellation.cancelled() => break,
                                targets = load_targets(&push) => targets,
                            };
                        }
                        Ok(_) => {}
                        Err(broadcast::error::RecvError::Closed) => changes_open = false,
                    }
                }
                Some(finished) = sends.join_next(), if !sends.is_empty() => match finished {
                    Ok((item, Err(error))) => {
                        tracing::warn!(%item, %error, "app item push delivery failed");
                    }
                    Err(error) => tracing::error!(%error, "app item push delivery task failed"),
                    Ok((_, Ok(()))) => {}
                },
            }
        }
        let drained = tokio::time::timeout(SENDS_DRAIN_MAX, async {
            while sends.join_next().await.is_some() {}
        })
        .await;
        if drained.is_err() {
            tracing::warn!(
                pending = sends.len(),
                "app item pushes did not go out before the server stopped"
            );
        }
        sends.shutdown().await;
    }
}

fn now() -> AgentTime {
    let since_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    AgentTime::from_unix_micros(i64::try_from(since_epoch.as_micros()).unwrap_or(i64::MAX))
}

/// Which items push; none while they cannot be read, so a failing database pushes nothing.
async fn load_targets<G>(push: &AppItemPushDispatch<G>) -> AppItemPushTargets {
    let loaded = match push.database.acquire().await {
        Ok(mut connection) => {
            list_app_item_push_targets::execute(ListAppItemPushTargets, &push.db, &mut connection)
                .await
        }
        Err(error) => Err(error.into()),
    };
    loaded.unwrap_or_else(|error| {
        tracing::warn!(
            error = format!("{error:#}"),
            "listing app item push targets failed"
        );
        AppItemPushTargets::default()
    })
}

/// Sends a push for each of `app`'s `ready` items in the background.
fn spawn_pushes<G>(
    sends: &mut JoinSet<(String, Result<(), String>)>,
    push: &AppItemPushDispatch<G>,
    app: &LocalApp,
    ready: Vec<AppItem>,
) where
    G: PushGateway + Clone + Send + Sync + 'static,
{
    for item in ready {
        let database = push.database.clone();
        let gateway = push.gateway.clone();
        let command = SendAppItemPush {
            app: app.id.clone(),
            name: app.name.clone(),
            item,
        };
        sends.spawn(async move {
            let label = format!("{}/{}", command.app, command.item.id.as_ref());
            let result = match database.acquire().await {
                Ok(mut connection) => {
                    send_app_item_push::execute(command, &mut connection, &gateway)
                        .await
                        .map(|_| ())
                        .map_err(|error| format!("{error:#}"))
                }
                Err(error) => Err(error.to_string()),
            };
            (label, result)
        });
    }
}
