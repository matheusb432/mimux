use mimux_models::{PushNotification, PushSubscription, PushVapidKeyPair};
use thiserror::Error;

pub trait PushGateway: Send + Sync + 'static {
    fn generate_vapid_key_pair(&self) -> Result<PushVapidKeyPair, PushGatewayError>;

    fn send(
        &self,
        key_pair: &PushVapidKeyPair,
        subscription: &PushSubscription,
        notification: &PushNotification,
    ) -> impl Future<Output = Result<(), PushGatewayError>> + Send;
}

#[derive(Debug, Error)]
pub enum PushGatewayError {
    #[error("push subscription is no longer valid")]
    SubscriptionGone,
    #[error("push delivery failed")]
    Delivery(#[source] anyhow::Error),
}
