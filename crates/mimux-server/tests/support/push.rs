//! A stand-in push service that records what the server sends, and a device subscribed to it.

use std::time::Duration;

type ReceivedPushes = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

pub struct FakePushService {
    received: ReceivedPushes,
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl FakePushService {
    pub async fn start() -> Self {
        use axum::{extract::State, http::HeaderMap, routing::post};
        let received = ReceivedPushes::default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let router = axum::Router::new()
            .route(
                "/push/{device}",
                post(
                    |State(received): State<ReceivedPushes>,
                     headers: HeaderMap,
                     body: axum::body::Bytes| async move {
                        let authorization = headers["authorization"].to_str().unwrap().to_owned();
                        received
                            .lock()
                            .unwrap()
                            .push((authorization, body.to_vec()));
                        axum::http::StatusCode::CREATED
                    },
                ),
            )
            .with_state(received.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            received,
            port,
            task,
        }
    }

    pub fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }

    pub async fn wait_for(&self, count: usize, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        while tokio::time::Instant::now() < deadline {
            if self.count() >= count {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.count() >= count
    }

    pub fn payload(
        &self,
        index: usize,
        device_secret: &web_push_native::p256::SecretKey,
    ) -> serde_json::Value {
        let (authorization, body) = self.received.lock().unwrap()[index].clone();
        assert!(authorization.starts_with("vapid t="));
        let decrypted = web_push_native::decrypt(
            body,
            device_secret,
            &web_push_native::Auth::clone_from_slice(&[5; 16]),
        )
        .unwrap();
        serde_json::from_slice(&decrypted).unwrap()
    }
}

impl Drop for FakePushService {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Subscribes a device to `push_port`'s service on the server at `port`, returning the device's
/// key.
pub async fn register_device(port: u16, push_port: u16) -> web_push_native::p256::SecretKey {
    use mimux_wire::pb::{
        RegisterPushSubscriptionRequest,
        push_notification_service_client::PushNotificationServiceClient,
    };
    use web_push_native::p256::elliptic_curve::{rand_core::OsRng, sec1::ToEncodedPoint as _};
    let device_secret = web_push_native::p256::SecretKey::random(&mut OsRng);
    let channel = super::connect(port).await;
    PushNotificationServiceClient::new(channel)
        .register_push_subscription(RegisterPushSubscriptionRequest {
            endpoint: format!("http://127.0.0.1:{push_port}/push/phone"),
            app_origin: "https://mimux.example".to_owned(),
            p256dh: device_secret
                .public_key()
                .to_encoded_point(false)
                .as_bytes()
                .to_vec(),
            auth: vec![5; 16],
        })
        .await
        .unwrap();
    device_secret
}
