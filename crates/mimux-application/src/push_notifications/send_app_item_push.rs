use mimux_models::{
    PushNotification,
    apps::{AppId, AppName, items::AppItem},
};

use super::{PushDelivery, SendPushError, send_to_subscribed_devices};
use crate::ports::PushGateway;

/// Tells every subscribed device that `item` of the app `app`, named `name`, needs the user.
#[derive(Debug)]
pub struct SendAppItemPush {
    pub app: AppId,
    pub name: AppName,
    pub item: AppItem,
}

#[cqrsy::command]
pub async fn execute(
    command: SendAppItemPush,
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
) -> Result<PushDelivery, SendPushError> {
    let notification = PushNotification::for_app_item(&command.app, &command.name, &command.item);
    send_to_subscribed_devices(connection, gateway, &notification).await
}
