use clap::{Args, Subcommand};
use mimux_client::request;
use mimux_models::{
    PushAppOrigin, PushSubscription, PushSubscriptionEndpoint, connections::ConfiguredServerPort,
};
use mimux_wire::pb;
use serde::Deserialize;
use serde_json::json;

use crate::{
    error::Error,
    json::{DecodeJson, Json},
    output::{ExitCode, Outcome},
    rpc,
};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Get the public VAPID key as JSON, creating the persisted key pair if absent.
    Key,
    /// Register a subscription; p256dh and auth are JSON byte arrays.
    Register {
        #[arg(value_name = "JSON_PAYLOAD")]
        payload: Json<pb::RegisterPushSubscriptionRequest>,
    },
    /// Remove a subscription by its endpoint; missing subscriptions succeed.
    Unregister {
        #[arg(value_parser = parse_endpoint)]
        endpoint: PushSubscriptionEndpoint,
    },
}

fn parse_endpoint(value: &str) -> Result<PushSubscriptionEndpoint, String> {
    PushSubscriptionEndpoint::try_new(value.to_owned()).map_err(|error| error.to_string())
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;
    match arguments.command {
        Command::Key => {
            let key = client
                .push_notifications()
                .get_push_notification_server_key(request(
                    pb::GetPushNotificationServerKeyRequest {},
                ))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner()
                .vapid_public_key;
            Outcome::json(ExitCode::Success, &json!({"vapid_public_key": key}))
        }
        Command::Register { payload } => {
            let endpoint = payload.0.endpoint.clone();
            client
                .push_notifications()
                .register_push_subscription(request(payload.0))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation("Registered push subscription", endpoint, arguments.json)
        }
        Command::Unregister { endpoint } => {
            client
                .push_notifications()
                .unregister_push_subscription(request(pb::UnregisterPushSubscriptionRequest {
                    endpoint: endpoint.as_ref().to_owned(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            Outcome::mutation(
                "Removed push subscription",
                endpoint.as_ref(),
                arguments.json,
            )
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SubscriptionJson {
    endpoint: String,
    app_origin: String,
    p256dh: Vec<u8>,
    auth: Vec<u8>,
}

impl DecodeJson for pb::RegisterPushSubscriptionRequest {
    type Input = SubscriptionJson;
    fn decode(input: SubscriptionJson) -> Result<Self, String> {
        let endpoint = parse_endpoint(&input.endpoint)?;
        let origin = PushAppOrigin::try_new(input.app_origin).map_err(|error| error.to_string())?;
        let subscription = PushSubscription::try_new(endpoint, origin, &input.p256dh, &input.auth)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            endpoint: subscription.endpoint().as_ref().to_owned(),
            app_origin: subscription.app_origin().as_ref().to_owned(),
            p256dh: input.p256dh,
            auth: input.auth,
        })
    }
}
