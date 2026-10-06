use mimux_application::ghostty::ports::DesktopController;
use mimux_wire::ghostty::{Action, State};

pub const PATH: &str = "/io/github/mimux/Desktop";

#[must_use]
pub fn name(port: u16) -> String {
    format!("io.github.mimux.Desktop.p{port}")
}

pub struct Controller {
    port: u16,
}

impl Controller {
    #[must_use]
    pub const fn new(port: u16) -> Self {
        Self { port }
    }
}

impl DesktopController for Controller {
    async fn execute(&self, action: Action) -> anyhow::Result<State> {
        Ok(send(self.port, action).await?)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DesktopRequestError {
    #[error("the Ghostty desktop is not running")]
    NotRunning,
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

pub async fn send(port: u16, action: Action) -> Result<State, DesktopRequestError> {
    request(port, action).await.map_err(|error| {
        if error
            .downcast_ref::<zbus::Error>()
            .is_some_and(names_unowned_destination)
        {
            DesktopRequestError::NotRunning
        } else {
            DesktopRequestError::Failed(error)
        }
    })
}

async fn request(port: u16, action: Action) -> anyhow::Result<State> {
    let bus = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(&bus, name(port), PATH, "io.github.mimux.Desktop1").await?;
    let output: String = proxy
        .call("Execute", &(serde_json::to_string(&action)?,))
        .await?;
    Ok(serde_json::from_str(&output)?)
}

fn names_unowned_destination(error: &zbus::Error) -> bool {
    let zbus::Error::MethodError(name, _, _) = error else {
        return false;
    };
    matches!(
        name.as_str(),
        "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner"
    )
}
