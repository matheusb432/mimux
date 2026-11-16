use std::time::Duration;

use anyhow::{Context as _, anyhow};
use mimux_application::ports::{PushGateway, PushGatewayError};
use mimux_models::{PushNotification, PushSubscription, PushVapidKeyPair};
use web_push_native::{
    Auth, WebPushBuilder,
    jwt_simple::algorithms::ES256KeyPair,
    p256::{
        PublicKey, SecretKey,
        elliptic_curve::{rand_core::OsRng, sec1::ToEncodedPoint as _},
    },
};

const VAPID_CONTACT: &str = "https://github.com/mimux/mimux";
const DECLARATIVE_WEB_PUSH_VERSION: u32 = 8030;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const NOTIFICATION_TIME_TO_LIVE: Duration = Duration::from_hours(1);

#[derive(Clone, Debug)]
pub struct WebPushGateway {
    http: reqwest::Client,
}

impl WebPushGateway {
    pub fn new() -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .context("building the web push HTTP client")?;
        Ok(Self { http })
    }
}

impl PushGateway for WebPushGateway {
    fn generate_vapid_key_pair(&self) -> Result<PushVapidKeyPair, PushGatewayError> {
        let secret = SecretKey::random(&mut OsRng);
        let public = secret.public_key().to_encoded_point(false);
        PushVapidKeyPair::try_new(&secret.to_bytes(), public.as_bytes())
            .map_err(|error| PushGatewayError::Delivery(anyhow!(error)))
    }

    async fn send(
        &self,
        key_pair: &PushVapidKeyPair,
        subscription: &PushSubscription,
        notification: &PushNotification,
    ) -> Result<(), PushGatewayError> {
        let request = build_request(key_pair, subscription, notification)
            .map_err(PushGatewayError::Delivery)?;
        let request = reqwest::Request::try_from(request)
            .context("converting the web push request")
            .map_err(PushGatewayError::Delivery)?;
        let response = self
            .http
            .execute(request)
            .await
            .context("sending the web push request")
            .map_err(PushGatewayError::Delivery)?;
        match response.status() {
            status if status.is_success() => Ok(()),
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE => {
                Err(PushGatewayError::SubscriptionGone)
            }
            status => Err(PushGatewayError::Delivery(anyhow!(
                "push service answered {status}"
            ))),
        }
    }
}

fn build_request(
    key_pair: &PushVapidKeyPair,
    subscription: &PushSubscription,
    notification: &PushNotification,
) -> anyhow::Result<http::Request<Vec<u8>>> {
    let vapid = ES256KeyPair::from_bytes(key_pair.private_key())
        .context("loading the push VAPID private key")?;
    let endpoint: http::Uri = subscription
        .endpoint()
        .as_ref()
        .parse()
        .context("parsing the push endpoint")?;
    let ua_public = PublicKey::from_sec1_bytes(subscription.p256dh())
        .context("parsing the push subscription key")?;
    let mut request = WebPushBuilder::new(
        endpoint,
        ua_public,
        Auth::clone_from_slice(subscription.auth()),
    )
    .with_valid_duration(NOTIFICATION_TIME_TO_LIVE)
    .with_vapid(&vapid, VAPID_CONTACT)
    .build(declarative_payload(subscription, notification))
    .context("encrypting the push payload")?;
    request
        .headers_mut()
        .insert("Urgency", http::HeaderValue::from_static("high"));
    Ok(request)
}

fn declarative_payload(
    subscription: &PushSubscription,
    notification: &PushNotification,
) -> Vec<u8> {
    serde_json::json!({
        "web_push": DECLARATIVE_WEB_PUSH_VERSION,
        "notification": {
            "title": notification.title(),
            "body": notification.body(),
            "navigate": format!("{}{}", subscription.app_origin().as_ref(), notification.navigate_path()),
            "tag": notification.tag(),
        },
    })
    .to_string()
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectMuxSessionName, ProjectName, PushAppOrigin, PushSubscriptionEndpoint, PushTarget,
        SessionName, terminal_activity::TerminalAttentionReason,
    };
    use web_push_native::decrypt;

    use super::*;

    #[test]
    fn generated_keys_sign_requests_that_the_subscriber_can_decrypt() {
        let gateway = WebPushGateway::new().unwrap();
        let key_pair = gateway.generate_vapid_key_pair().unwrap();
        let device_secret = SecretKey::random(&mut OsRng);
        let device_public = device_secret.public_key().to_encoded_point(false);
        let subscription = PushSubscription::try_new(
            PushSubscriptionEndpoint::try_new("https://push.example/device".to_owned()).unwrap(),
            PushAppOrigin::try_new("https://mimux.example".to_owned()).unwrap(),
            device_public.as_bytes(),
            &[9; 16],
        )
        .unwrap();
        let notification = PushNotification::for_attention(
            &PushTarget::new(
                ProjectName::try_new("Mimux".to_owned()).unwrap(),
                ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ),
            &mimux_models::MachineName::try_new("tower".to_owned()).unwrap(),
            &SessionName::try_new("mimux".to_owned()).unwrap(),
            &TerminalAttentionReason::Bell,
        );

        let request = build_request(&key_pair, &subscription, &notification).unwrap();

        let authorization = request.headers()["authorization"].to_str().unwrap();
        assert!(authorization.starts_with("vapid t="));
        assert_eq!(request.headers()["content-encoding"], "aes128gcm");
        assert_eq!(request.headers()["urgency"], "high");
        let body = decrypt(
            request.body().clone(),
            &device_secret,
            &Auth::clone_from_slice(&[9; 16]),
        )
        .unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(payload["web_push"], 8030);
        assert_eq!(payload["notification"]["title"], "Mimux");
        assert_eq!(
            payload["notification"]["navigate"],
            "https://mimux.example/terminal?term=tower:mimux"
        );
        assert_eq!(payload["notification"]["tag"], "mimux");
    }
}
