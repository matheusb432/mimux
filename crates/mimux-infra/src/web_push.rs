pub mod config;

use std::time::Duration;

use anyhow::{Context as _, anyhow};
use mimux_application::ports::{PushGateway, PushGatewayError};
use mimux_models::{PushNotification, PushSubscription, PushVapidContact, PushVapidKeyPair};
use web_push_native::{
    Auth, WebPushBuilder,
    jwt_simple::algorithms::ES256KeyPair,
    p256::{
        PublicKey, SecretKey,
        elliptic_curve::{rand_core::OsRng, sec1::ToEncodedPoint as _},
    },
};

/// The contact pushes name when the install configures none: the Mimux repository, which names no
/// install's host.
const VAPID_CONTACT_DEFAULT: &str = "https://github.com/mimux/mimux";
const DECLARATIVE_WEB_PUSH_VERSION: u32 = 8030;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const NOTIFICATION_TIME_TO_LIVE: Duration = Duration::from_hours(1);
const RESPONSE_REASON_BYTES_MAX: usize = 512;

#[derive(Clone, Debug)]
pub struct WebPushGateway {
    delivery: PushDelivery,
}

/// Where a gateway's notifications go.
#[derive(Clone, Debug)]
enum PushDelivery {
    /// To each subscription's push service, naming `contact`.
    Network {
        http: reqwest::Client,
        contact: PushVapidContact,
    },
    /// Nowhere: sending fails without contacting a push service.
    Withheld,
}

impl WebPushGateway {
    /// A gateway whose pushes name `contact`, or else the Mimux repository.
    pub fn new(contact: Option<PushVapidContact>) -> anyhow::Result<Self> {
        Self::with_http(reqwest::Client::builder(), contact)
    }

    fn with_http(
        http: reqwest::ClientBuilder,
        contact: Option<PushVapidContact>,
    ) -> anyhow::Result<Self> {
        let http = http
            .timeout(REQUEST_TIMEOUT)
            .build()
            .context("building the web push HTTP client")?;
        let contact = match contact {
            Some(contact) => contact,
            None => PushVapidContact::try_new(VAPID_CONTACT_DEFAULT.to_owned())
                .context("reading the default push contact")?,
        };
        Ok(Self {
            delivery: PushDelivery::Network { http, contact },
        })
    }

    /// A gateway that makes keys but sends no notification, for a server that contacts no push
    /// service.
    #[must_use]
    pub const fn withholding() -> Self {
        Self {
            delivery: PushDelivery::Withheld,
        }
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
        let PushDelivery::Network { http, contact } = &self.delivery else {
            return Err(PushGatewayError::Delivery(anyhow!(
                "this server sends no push notifications"
            )));
        };
        let request = build_request(key_pair, subscription, notification, contact)
            .map_err(PushGatewayError::Delivery)?;
        let request = reqwest::Request::try_from(request)
            .context("converting the web push request")
            .map_err(PushGatewayError::Delivery)?;
        let response = http
            .execute(request)
            .await
            .context("sending the web push request")
            .map_err(PushGatewayError::Delivery)?;
        match response.status() {
            status if status.is_success() => Ok(()),
            reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE => {
                Err(PushGatewayError::SubscriptionGone)
            }
            status => {
                let reason = response_reason(response).await;
                tracing::warn!(%status, reason, "a push service refused a push");
                Err(PushGatewayError::Delivery(if reason.is_empty() {
                    anyhow!("push service answered {status}")
                } else {
                    anyhow!("push service answered {status}: {reason}")
                }))
            }
        }
    }
}

/// The start of a refusal's body, where push services give the reason, such as Apple's
/// `BadJwtToken`.
async fn response_reason(mut response: reqwest::Response) -> String {
    let mut body = Vec::new();
    while body.len() < RESPONSE_REASON_BYTES_MAX {
        match response.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            Ok(None) | Err(_) => break,
        }
    }
    body.truncate(RESPONSE_REASON_BYTES_MAX);
    String::from_utf8_lossy(&body).trim().to_owned()
}

fn build_request(
    key_pair: &PushVapidKeyPair,
    subscription: &PushSubscription,
    notification: &PushNotification,
    contact: &PushVapidContact,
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
    .with_vapid(&vapid, contact.as_ref())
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
    use std::{
        io::{BufReader, Read as _, Write as _},
        net::TcpListener,
        thread::JoinHandle,
    };

    use mimux_models::{
        ProjectMuxSessionName, ProjectName, PushAppOrigin, PushSubscriptionEndpoint, PushTarget,
        SessionName, terminal_activity::TerminalAttentionReason,
    };
    use web_push_native::{
        decrypt,
        jwt_simple::{
            algorithms::{ECDSAP256PublicKeyLike as _, ES256PublicKey},
            claims::NoCustomClaims,
        },
    };

    use super::*;

    const APP_ORIGIN: &str = "https://mimux.example";
    const ENDPOINT: &str = "https://push.example/device";
    const CONTACT: &str = "mailto:push@example.org";

    fn subscription(
        endpoint: &str,
        app_origin: &str,
        device_secret: &SecretKey,
    ) -> PushSubscription {
        PushSubscription::try_new(
            PushSubscriptionEndpoint::try_new(endpoint.to_owned()).unwrap(),
            PushAppOrigin::try_new(app_origin.to_owned()).unwrap(),
            device_secret
                .public_key()
                .to_encoded_point(false)
                .as_bytes(),
            &[9; 16],
        )
        .unwrap()
    }

    fn notification() -> PushNotification {
        PushNotification::for_attention(
            &PushTarget::new(
                ProjectName::try_new("Mimux".to_owned()).unwrap(),
                ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ),
            &mimux_models::MachineName::try_new("tower".to_owned()).unwrap(),
            &SessionName::try_new("mimux".to_owned()).unwrap(),
            &TerminalAttentionReason::Bell,
        )
    }

    /// The `sub` claim of a request's VAPID token, once the server's public key verifies it.
    fn signed_contact(authorization: &str, key_pair: &PushVapidKeyPair) -> String {
        let (token, _) = authorization
            .strip_prefix("vapid t=")
            .unwrap()
            .split_once(", k=")
            .unwrap();
        ES256PublicKey::from_bytes(key_pair.public_key())
            .unwrap()
            .verify_token::<NoCustomClaims>(token, None)
            .unwrap()
            .subject
            .unwrap()
    }

    /// A push service that reads one request and sends `reply`; its endpoint is the address, and
    /// its worker returns the request's `authorization` header.
    fn push_service_answering(reply: &'static str) -> (String, JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/device", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let head = read_head(&mut reader);
            reader
                .read_exact(&mut vec![0; head.content_length])
                .unwrap();
            reader.into_inner().write_all(reply.as_bytes()).unwrap();
            head.authorization
        });
        (endpoint, worker)
    }

    struct RequestHead {
        content_length: usize,
        authorization: String,
    }

    fn read_head(reader: &mut impl std::io::BufRead) -> RequestHead {
        let mut head = RequestHead {
            content_length: 0,
            authorization: String::new(),
        };
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
            let (name, value) = line.split_once(':').unwrap_or_default();
            match name.to_ascii_lowercase().as_str() {
                "content-length" => head.content_length = value.trim().parse().unwrap(),
                "authorization" => value.trim().clone_into(&mut head.authorization),
                _ => {}
            }
            line.clear();
        }
        head
    }

    #[test]
    fn generated_keys_sign_requests_that_the_subscriber_can_decrypt() {
        let gateway = WebPushGateway::new(None).unwrap();
        let key_pair = gateway.generate_vapid_key_pair().unwrap();
        let device_secret = SecretKey::random(&mut OsRng);
        let subscription = subscription(ENDPOINT, APP_ORIGIN, &device_secret);

        let request = build_request(
            &key_pair,
            &subscription,
            &notification(),
            &PushVapidContact::try_new(CONTACT.to_owned()).unwrap(),
        )
        .unwrap();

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

    #[tokio::test]
    async fn pushes_name_the_configured_contact_or_else_the_mimux_repository() {
        let repository = env!("CARGO_PKG_REPOSITORY");

        for (configured, app_origin, expected) in [
            (None, APP_ORIGIN, repository),
            (None, "http://localhost:3000", repository),
            (Some(CONTACT), APP_ORIGIN, CONTACT),
            (Some(CONTACT), "http://localhost:3000", CONTACT),
        ] {
            let (endpoint, push_service) = push_service_answering(
                "HTTP/1.1 201 Created\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            );
            let contact =
                configured.map(|contact| PushVapidContact::try_new(contact.to_owned()).unwrap());
            let gateway =
                WebPushGateway::with_http(reqwest::Client::builder().no_proxy(), contact).unwrap();
            let key_pair = gateway.generate_vapid_key_pair().unwrap();
            let subscription = subscription(&endpoint, app_origin, &SecretKey::random(&mut OsRng));

            gateway
                .send(&key_pair, &subscription, &notification())
                .await
                .unwrap();

            let authorization = push_service.join().unwrap();
            assert_eq!(
                signed_contact(&authorization, &key_pair),
                expected,
                "{configured:?} {app_origin}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_push_reports_the_reason_the_push_service_gave() {
        let (endpoint, push_service) = push_service_answering(
            "HTTP/1.1 403 Forbidden\r\ncontent-length: 24\r\nconnection: close\r\n\r\n{\"reason\":\"BadJwtToken\"}",
        );
        let gateway =
            WebPushGateway::with_http(reqwest::Client::builder().no_proxy(), None).unwrap();
        let key_pair = gateway.generate_vapid_key_pair().unwrap();
        let subscription = subscription(&endpoint, APP_ORIGIN, &SecretKey::random(&mut OsRng));

        let error = gateway
            .send(&key_pair, &subscription, &notification())
            .await
            .unwrap_err();

        push_service.join().unwrap();
        assert!(
            matches!(
                &error,
                PushGatewayError::Delivery(error)
                    if error.to_string()
                        == "push service answered 403 Forbidden: {\"reason\":\"BadJwtToken\"}"
            ),
            "{error:?}"
        );
    }

    #[tokio::test]
    async fn a_withholding_gateway_contacts_no_push_service() {
        let push_service = TcpListener::bind("127.0.0.1:0").unwrap();
        push_service.set_nonblocking(true).unwrap();
        let gateway = WebPushGateway::withholding();
        let key_pair = gateway.generate_vapid_key_pair().unwrap();
        let subscription = subscription(
            &format!("https://{}/device", push_service.local_addr().unwrap()),
            APP_ORIGIN,
            &SecretKey::random(&mut OsRng),
        );

        let sent = gateway
            .send(&key_pair, &subscription, &notification())
            .await;

        assert!(matches!(sent, Err(PushGatewayError::Delivery(_))));
        assert_eq!(
            push_service.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}
