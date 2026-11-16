//! Registers and forgets push subscriptions against the server's stable key.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn push_subscriptions_register_against_a_stable_server_key_and_can_be_forgotten() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut push = PushNotificationServiceClient::new(connect(server.port()).await);

    let first_key = push
        .get_push_notification_server_key(GetPushNotificationServerKeyRequest {})
        .await
        .unwrap()
        .into_inner()
        .vapid_public_key;
    assert_eq!(first_key.len(), 65);
    assert_eq!(first_key[0], 4);
    let device_key = std::iter::once(4u8)
        .chain(std::iter::repeat_n(7u8, 64))
        .collect::<Vec<_>>();
    push.register_push_subscription(RegisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
        app_origin: "https://mimux.example".to_owned(),
        p256dh: device_key.clone(),
        auth: vec![1; 16],
    })
    .await
    .unwrap();
    let rejected = push
        .register_push_subscription(RegisterPushSubscriptionRequest {
            endpoint: "https://push.example/device-2".to_owned(),
            app_origin: "https://mimux.example/app".to_owned(),
            p256dh: device_key,
            auth: vec![1; 16],
        })
        .await
        .unwrap_err();
    assert_eq!(rejected.code(), Code::InvalidArgument);

    let server = server.restart(|port| spawn_hermetic_server(port, home.path(), workspace.path()));
    let mut push = PushNotificationServiceClient::new(connect(server.port()).await);
    let restarted_key = push
        .get_push_notification_server_key(GetPushNotificationServerKeyRequest {})
        .await
        .unwrap()
        .into_inner()
        .vapid_public_key;
    assert_eq!(restarted_key, first_key);
    push.unregister_push_subscription(UnregisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
    })
    .await
    .unwrap();
    push.unregister_push_subscription(UnregisterPushSubscriptionRequest {
        endpoint: "https://push.example/device-1".to_owned(),
    })
    .await
    .unwrap();
}
