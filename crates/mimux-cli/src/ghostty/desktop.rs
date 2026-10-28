//! The picker's end of the settings bus that mimux-gui's session window serves: `Execute` sends a
//! JSON [`Action`] and answers the desktop's JSON [`State`], and `StateChanged` tells the picker
//! to ask again.

use mimux_models::{connections::ConfiguredServerPort, ghostty::Appearance};
use mimux_wire::ghostty::desktop_bus::{INTERFACE, PATH, name};
pub(super) use mimux_wire::ghostty::{Action, State};

#[derive(Debug, thiserror::Error)]
pub(super) enum DesktopRequestError {
    #[error("mimux-gui is not running")]
    NotRunning,
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

/// The desktop's endpoint, for its `StateChanged` signal.
pub(super) async fn proxy(bus: &zbus::Connection, port: u16) -> zbus::Result<zbus::Proxy<'_>> {
    zbus::Proxy::new(bus, name(port), PATH, INTERFACE).await
}

pub(super) async fn send(port: u16, action: Action) -> Result<State, DesktopRequestError> {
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

pub(super) async fn state(port: ConfiguredServerPort) -> Result<State, DesktopRequestError> {
    send(port.get(), Action::State).await
}

/// Previews the whole draft under the picker's preview and saves it.
pub(super) async fn save_draft(
    port: u16,
    appearance: Appearance,
    owner: u32,
) -> Result<State, DesktopRequestError> {
    send(port, Action::Preview { appearance, owner }).await?;
    send(port, Action::Save { owner }).await
}

async fn request(port: u16, action: Action) -> anyhow::Result<State> {
    let bus = zbus::Connection::session().await?;
    let proxy = proxy(&bus, port).await?;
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
