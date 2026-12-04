//! Reads the session in front on logind's first seat, which shows a desktop or the login screen.

use std::collections::HashMap;

use anyhow::Context as _;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

const LOGIND_NAME: &str = "org.freedesktop.login1";
const SEAT_PATH: &str = "/org/freedesktop/login1/seat/seat0";
const SEAT_INTERFACE: &str = "org.freedesktop.login1.Seat";
const SESSION_INTERFACE: &str = "org.freedesktop.login1.Session";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

/// The logind properties of the session in front on `seat0`, by name, such as `Class` and
/// `IdleHint`.
pub(crate) async fn active_session_properties(
    system: &zbus::Connection,
) -> anyhow::Result<HashMap<String, OwnedValue>> {
    let reply = system
        .call_method(
            Some(LOGIND_NAME),
            SEAT_PATH,
            Some(PROPERTIES_INTERFACE),
            "Get",
            &(SEAT_INTERFACE, "ActiveSession"),
        )
        .await
        .context("reading seat0's active session")?;
    let active: OwnedValue = reply
        .body()
        .deserialize()
        .context("reading seat0's active session")?;
    let (_id, path) =
        <(String, OwnedObjectPath)>::try_from(active).context("reading seat0's active session")?;
    let reply = system
        .call_method(
            Some(LOGIND_NAME),
            path.as_str(),
            Some(PROPERTIES_INTERFACE),
            "GetAll",
            &SESSION_INTERFACE,
        )
        .await
        .with_context(|| format!("reading the session at {}", path.as_str()))?;
    reply
        .body()
        .deserialize()
        .with_context(|| format!("reading the session at {}", path.as_str()))
}
