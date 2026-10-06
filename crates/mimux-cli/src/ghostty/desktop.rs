use std::time::Duration;

pub(super) use controller::name;
use mimux_infra::ghostty::controller::{self, DesktopRequestError, PATH};
use mimux_models::connections::ConfiguredServerPort;
pub(super) use mimux_wire::ghostty::{Action, State};
use tokio::sync::{mpsc, oneshot};

pub(super) struct Request {
    pub action: Action,
    pub reply: oneshot::Sender<Result<State, String>>,
}

struct Desktop {
    sender: mpsc::Sender<Request>,
}

#[zbus::interface(name = "io.github.mimux.Desktop1")]
impl Desktop {
    async fn execute(&self, input: &str) -> zbus::fdo::Result<String> {
        if input.len() > 16_384 {
            return Err(zbus::fdo::Error::InvalidArgs(
                "request too large".to_owned(),
            ));
        }
        let action = serde_json::from_str(input)
            .map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        let (reply, response) = oneshot::channel();
        self.sender
            .try_send(Request { action, reply })
            .map_err(|_| zbus::fdo::Error::LimitsExceeded("desktop is busy".to_owned()))?;
        let state = tokio::time::timeout(Duration::from_secs(30), response)
            .await
            .map_err(|_| zbus::fdo::Error::Timeout("desktop request timed out".to_owned()))?
            .map_err(|_| zbus::fdo::Error::Failed("desktop stopped".to_owned()))?
            .map_err(zbus::fdo::Error::Failed)?;
        serde_json::to_string(&state).map_err(|error| zbus::fdo::Error::Failed(error.to_string()))
    }
}

pub(super) async fn serve(
    bus: &zbus::Connection,
    sender: mpsc::Sender<Request>,
) -> zbus::Result<()> {
    bus.object_server().at(PATH, Desktop { sender }).await?;
    Ok(())
}

pub(super) use controller::send;

pub(super) async fn state(port: ConfiguredServerPort) -> Result<State, DesktopRequestError> {
    send(port.get(), Action::State).await
}
