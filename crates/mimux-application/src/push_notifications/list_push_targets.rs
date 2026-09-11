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

/// Lists the enabled projects that push attention notifications while a device is subscribed.
#[cqrsy::query]
pub async fn execute(
    _query: ListPushTargets,
    connection: &mut sqlx::SqliteConnection,
) -> Result<PushTargets, ListPushTargetsError> {
    let device_subscribed = sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM push_subscription) AS "subscribed!: bool""#,
    )
    .fetch_one(&mut *connection)
    .await
    .context("checking for push subscriptions")?;
    if !device_subscribed {
        return Ok(PushTargets::default());
    }
    let rows = sqlx::query!(
        r#"
        SELECT
            display_name AS "display_name!",
            mux_session_name AS "mux_session_name!",
            push_notifications_enabled AS "push_notifications_enabled: bool"
        FROM project
        WHERE disabled_at IS NULL
        ORDER BY project_id
        "#,
    )
    .fetch_all(connection)
    .await
    .context("listing push notification projects")?;
    let projects = rows
        .into_iter()
        .filter(|row| ProjectPushNotifications::from(row.push_notifications_enabled).is_enabled())
        .map(|row| {
            Ok::<_, anyhow::Error>(PushTarget::new(
                ProjectName::try_new(row.display_name)
                    .context("validating stored project display name")?,
                ProjectMuxSessionName::try_new(row.mux_session_name)
                    .context("validating stored project mux session name")?,
            ))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(PushTargets::new(projects))
}
