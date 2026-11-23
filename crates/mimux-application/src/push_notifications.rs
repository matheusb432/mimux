pub mod ensure_push_vapid_key;
pub mod list_app_item_push_targets;
pub mod list_push_targets;
pub mod register_push_subscription;
pub mod send_app_item_push;
pub mod send_attention_push;
pub mod unregister_push_subscription;

use anyhow::Context as _;
use mimux_models::{
    PushAppOrigin, PushNotification, PushSubscription, PushSubscriptionEndpoint, PushVapidKeyPair,
};

use crate::{
    database,
    ports::{PushGateway, PushGatewayError},
};

/// What sending one notification to every subscribed device did.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PushDelivery {
    pub delivered: usize,
    pub failed: usize,
    /// Subscriptions the push service no longer knows, which were deleted.
    pub forgotten: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum SendPushError {
    #[error(transparent)]
    Key(#[from] EnsureVapidKeyPairError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sends `notification` to every subscribed device, forgetting those the push service no longer
/// knows.
pub(crate) async fn send_to_subscribed_devices(
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
    notification: &PushNotification,
) -> Result<PushDelivery, SendPushError> {
    let subscriptions = read_subscriptions(connection).await?;
    let mut delivery = PushDelivery::default();
    if subscriptions.is_empty() {
        return Ok(delivery);
    }
    let key_pair = ensure_vapid_key_pair(connection, gateway).await?;
    for subscription in &subscriptions {
        match gateway.send(&key_pair, subscription, notification).await {
            Ok(()) => delivery.delivered += 1,
            Err(PushGatewayError::SubscriptionGone) => {
                delete_subscription(connection, subscription.endpoint()).await?;
                delivery.forgotten += 1;
            }
            Err(PushGatewayError::Delivery(_)) => delivery.failed += 1,
        }
    }
    Ok(delivery)
}

pub(crate) async fn ensure_vapid_key_pair(
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
) -> Result<PushVapidKeyPair, EnsureVapidKeyPairError> {
    if let Some(existing) = read_vapid_key_pair(connection).await? {
        return Ok(existing);
    }
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting the push key transaction")?;
    // Another caller may initialize the key before this transaction starts.
    if let Some(existing) = read_vapid_key_pair(&mut transaction).await? {
        return Ok(existing);
    }
    let generated = gateway
        .generate_vapid_key_pair()
        .map_err(EnsureVapidKeyPairError::Generation)?;
    let private_key = generated.private_key().as_slice();
    let public_key = generated.public_key().as_slice();
    sqlx::query!(
        "INSERT INTO push_vapid_key (push_vapid_key_id, private_key, public_key) VALUES (1, ?1, ?2)",
        private_key,
        public_key,
    )
    .execute(&mut *transaction)
    .await
    .context("storing the push VAPID key")?;
    transaction
        .commit()
        .await
        .context("committing the push VAPID key")?;
    Ok(generated)
}

#[derive(Debug, thiserror::Error)]
pub enum EnsureVapidKeyPairError {
    #[error("generating the push VAPID key failed")]
    Generation(#[source] PushGatewayError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

pub(crate) async fn read_vapid_key_pair(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Option<PushVapidKeyPair>> {
    let row = sqlx::query!(
        r#"
        SELECT private_key AS "private_key!", public_key AS "public_key!"
        FROM push_vapid_key
        WHERE push_vapid_key_id = 1
        "#,
    )
    .fetch_optional(connection)
    .await
    .context("reading the push VAPID key")?;
    row.map(|row| {
        PushVapidKeyPair::try_new(&row.private_key, &row.public_key)
            .context("validating the stored push VAPID key")
    })
    .transpose()
}

pub(crate) async fn read_subscriptions(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Vec<PushSubscription>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            endpoint AS "endpoint!",
            app_origin AS "app_origin!",
            p256dh AS "p256dh!",
            auth AS "auth!"
        FROM push_subscription
        ORDER BY created_at, endpoint
        "#,
    )
    .fetch_all(connection)
    .await
    .context("listing push subscriptions")?;
    rows.into_iter()
        .map(|row| {
            let endpoint = PushSubscriptionEndpoint::try_new(row.endpoint)
                .context("validating a stored push endpoint")?;
            let app_origin = PushAppOrigin::try_new(row.app_origin)
                .context("validating a stored push app origin")?;
            PushSubscription::try_new(endpoint, app_origin, &row.p256dh, &row.auth)
                .context("validating stored push subscription keys")
        })
        .collect()
}

pub(crate) async fn delete_subscription(
    connection: &mut sqlx::SqliteConnection,
    endpoint: &PushSubscriptionEndpoint,
) -> anyhow::Result<bool> {
    let result = sqlx::query!(
        "DELETE FROM push_subscription WHERE endpoint = ?1",
        endpoint.as_ref(),
    )
    .execute(connection)
    .await
    .context("deleting a push subscription")?;
    Ok(result.rows_affected() == 1)
}
