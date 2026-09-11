use anyhow::Context as _;
use mimux_models::{PUSH_SUBSCRIPTIONS_MAX, PushSubscription};
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct RegisterPushSubscription {
    pub subscription: PushSubscription,
}

#[derive(Debug, Error)]
pub enum RegisterPushSubscriptionError {
    #[error("at most {PUSH_SUBSCRIPTIONS_MAX} push subscriptions can be registered")]
    TooMany,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: RegisterPushSubscription,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), RegisterPushSubscriptionError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting the push subscription transaction")?;
    let endpoint = command.subscription.endpoint().as_ref();
    let registered: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*) AS "count!: i64"
        FROM push_subscription
        WHERE endpoint <> ?1
        "#,
        endpoint,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting push subscriptions")?;
    if usize::try_from(registered).unwrap_or(usize::MAX) >= PUSH_SUBSCRIPTIONS_MAX {
        return Err(RegisterPushSubscriptionError::TooMany);
    }
    let app_origin = command.subscription.app_origin().as_ref();
    let p256dh = command.subscription.p256dh().as_slice();
    let auth = command.subscription.auth().as_slice();
    sqlx::query!(
        r#"
        INSERT INTO push_subscription (endpoint, app_origin, p256dh, auth)
        VALUES (?1, ?2, ?3, ?4)
        ON CONFLICT (endpoint) DO UPDATE
        SET app_origin = excluded.app_origin, p256dh = excluded.p256dh, auth = excluded.auth
        "#,
        endpoint,
        app_origin,
        p256dh,
        auth,
    )
    .execute(&mut *transaction)
    .await
    .context("storing the push subscription")?;
    transaction
        .commit()
        .await
        .context("committing the push subscription")?;
    Ok(())
}
