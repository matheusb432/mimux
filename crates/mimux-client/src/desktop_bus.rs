//! A client of the settings bus that mimux-gui's session window serves for its port: `Execute`
//! sends a JSON [`Action`] and answers the window's JSON [`State`], and the `StateChanged` signal
//! tells clients to ask again. [The wire contract](mimux_wire::ghostty::desktop_bus) owns the
//! endpoint and its bounds.

use std::{
    sync::{Mutex, PoisonError},
    time::Duration,
};

use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::ghostty::{
    Action, State,
    desktop_bus::{INTERFACE, PATH, REPLY_TIMEOUT, name},
};

/// Bounds an `Execute` call past the window's own reply timeout, which fails a slow request
/// first, so only a window that stopped answering times out here.
const EXECUTE_TIMEOUT: Duration = Duration::from_secs(REPLY_TIMEOUT.as_secs() + 5);
/// Bounds asking the bus whether a window owns its name, which the bus answers itself.
const NAME_QUERY_TIMEOUT: Duration = Duration::from_secs(5);

/// The session bus connection this process's `Execute` calls share, so a client that sends a
/// request per keystroke authenticates to the bus once. A connection serves only the runtime
/// whose tasks read its socket, and a call that fails on the connection itself replaces it.
static EXECUTE_BUS: Mutex<Option<ExecuteBus>> = Mutex::new(None);

struct ExecuteBus {
    runtime: tokio::runtime::Id,
    connection: zbus::Connection,
}

#[derive(Debug, thiserror::Error)]
pub enum DesktopRequestError {
    #[error("mimux-gui is not running")]
    NotRunning,
    #[error("mimux-gui did not answer within {} seconds", EXECUTE_TIMEOUT.as_secs())]
    TimedOut,
    #[error("the settings bus request failed: {0}")]
    Bus(#[from] zbus::Error),
    #[error("encoding the settings bus request failed: {0}")]
    Encode(#[source] serde_json::Error),
    #[error("mimux-gui answered with an invalid state: {0}")]
    Decode(#[source] serde_json::Error),
}

/// The window's endpoint on `bus`, for its `StateChanged` signal.
pub async fn proxy(
    bus: &zbus::Connection,
    port: ConfiguredServerPort,
) -> zbus::Result<zbus::Proxy<'_>> {
    zbus::Proxy::new(bus, name(port.get()), PATH, INTERFACE).await
}

/// Sends `action` to the window on the session bus and returns the state it answers.
pub async fn send(
    port: ConfiguredServerPort,
    action: &Action,
) -> Result<State, DesktopRequestError> {
    let request = serde_json::to_string(action).map_err(DesktopRequestError::Encode)?;
    let answer = call_execute(port, request).await.map_err(|error| {
        if names_unowned_destination(&error) {
            DesktopRequestError::NotRunning
        } else if is_timeout(&error) {
            DesktopRequestError::TimedOut
        } else {
            DesktopRequestError::Bus(error)
        }
    })?;
    serde_json::from_str(&answer).map_err(DesktopRequestError::Decode)
}

pub async fn state(port: ConfiguredServerPort) -> Result<State, DesktopRequestError> {
    send(port, &Action::State).await
}

/// Whether a window owns the port's name on the session bus, without asking it anything.
pub async fn is_running(port: ConfiguredServerPort) -> zbus::Result<bool> {
    let bus = session_bus(NAME_QUERY_TIMEOUT).await?;
    let names = zbus::fdo::DBusProxy::new(&bus).await?;
    let name = zbus::names::BusName::try_from(name(port.get()))?;
    Ok(names.name_has_owner(name).await?)
}

/// Calls the window's `Execute` method with a JSON action and returns its JSON answer.
async fn call_execute(port: ConfiguredServerPort, request: String) -> zbus::Result<String> {
    let bus = execute_bus().await?;
    let answer = proxy(&bus, port).await?.call("Execute", &(request,)).await;
    if let Err(error) = &answer
        && !is_answer(error)
    {
        EXECUTE_BUS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
    answer
}

/// The shared `Execute` connection for the current runtime, connecting when it has none.
async fn execute_bus() -> zbus::Result<zbus::Connection> {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return session_bus(EXECUTE_TIMEOUT).await;
    };
    let runtime = handle.id();
    if let Some(shared) = EXECUTE_BUS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .filter(|shared| shared.runtime == runtime)
    {
        return Ok(shared.connection.clone());
    }
    let connection = session_bus(EXECUTE_TIMEOUT).await?;
    *EXECUTE_BUS.lock().unwrap_or_else(PoisonError::into_inner) = Some(ExecuteBus {
        runtime,
        connection: connection.clone(),
    });
    Ok(connection)
}

/// A session bus connection whose method calls fail once `method_timeout` passes unanswered.
async fn session_bus(method_timeout: Duration) -> zbus::Result<zbus::Connection> {
    zbus::connection::Builder::session()?
        .method_timeout(method_timeout)
        .build()
        .await
}

/// Whether the bus or the window answered the call with an error, which leaves the connection
/// usable.
fn is_answer(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(..) | zbus::Error::FDO(_))
}

fn is_timeout(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::InputOutput(error) if error.kind() == std::io::ErrorKind::TimedOut)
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

#[cfg(test)]
mod tests {
    use std::{io, sync::Arc};

    use super::*;

    #[test]
    fn method_calls_past_their_timeout_read_as_timeouts() {
        let io_error = |error| zbus::Error::InputOutput(Arc::new(error));

        assert!(is_timeout(&io_error(io::Error::new(
            io::ErrorKind::TimedOut,
            "Method call timed out"
        ))));
        assert!(!is_timeout(&io_error(
            io::ErrorKind::ConnectionRefused.into()
        )));
        assert!(!is_timeout(&zbus::Error::Failure("refused".to_owned())));
    }
}
