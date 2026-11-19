use anyhow::Context as _;
use mimux_models::{
    ProjectMuxSessionName, ProjectName, ProjectPushNotifications, PushTarget, PushTargets,
};
use thiserror::Error;

#[derive(Clone, Copy, Debug)]
pub struct ListPushTargets;

#[derive(Debug, Error)]
pub enum ListPushTargetsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Lists the active projects that push attention notifications while a device is subscribed.
#[cqrsy::query]
pub async fn execute(
    _query: ListPushTargets,
    connection: &mut sqlx::SqliteConnection,
) -> Result<PushTargets, ListPushTargetsError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            display_name AS "display_name!",
            mux_session_name AS "mux_session_name!",
            push_notifications_enabled AS "push_notifications_enabled: bool"
        FROM (SELECT 1 FROM push_subscription LIMIT 1) AS subscribed
        CROSS JOIN project
        WHERE paused_at IS NULL AND unmanaged_at IS NULL
        ORDER BY project_id
        "#,
    )
    .fetch_all(connection)
    .await
    .context("listing push notification projects")?;
    let mut targets = Vec::new();
    let mut muted_project_session_names = Vec::new();
    for row in rows {
        let mux_session_name = ProjectMuxSessionName::try_new(row.mux_session_name)
            .context("validating stored project mux session name")?;
        if ProjectPushNotifications::from(row.push_notifications_enabled).is_enabled() {
            targets.push(PushTarget::new(
                ProjectName::try_new(row.display_name)
                    .context("validating stored project display name")?,
                mux_session_name,
            ));
        } else {
            muted_project_session_names.push(mux_session_name);
        }
    }
    Ok(PushTargets::new(targets, muted_project_session_names))
}
