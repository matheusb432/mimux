//! Terminal HTTP and WebSocket client boundaries.

pub(crate) mod check_terminal_session;
pub(super) mod create_project_terminal_sessions;
pub(super) mod delete_terminal_session;
pub(super) mod list_terminal_sessions;

use nutype::nutype;
use url::Url;

/// A validated URL for the Mimux terminal WebSocket endpoint.
#[nutype(
    validate(predicate = is_valid_terminal_websocket_url),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display)
)]
pub(super) struct TerminalWebsocketUrl(String);

/// Builds the validated terminal WebSocket endpoint URL.
///
/// # Errors
///
/// Returns [`TerminalWebsocketUrlError`] when the generated URL does not match the terminal
/// endpoint invariant.
pub(super) fn terminal_websocket_url(
    protocol: &str,
    host: &str,
) -> Result<TerminalWebsocketUrl, TerminalWebsocketUrlError> {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let url = format!("{scheme}://{host}/ws");
    TerminalWebsocketUrl::try_new(url)
}

fn is_valid_terminal_websocket_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !matches!(url.scheme(), "ws" | "wss")
        || url.host_str().is_none_or(str::is_empty)
        || !matches!(url.path(), "/ws" | "/ws/activity")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_url_selects_the_websocket_scheme() {
        assert_eq!(
            terminal_websocket_url("https:", "phone.example.net")
                .unwrap()
                .as_ref(),
            "wss://phone.example.net/ws"
        );
        assert_eq!(
            terminal_websocket_url("http:", "127.0.0.1:7681")
                .unwrap()
                .as_ref(),
            "ws://127.0.0.1:7681/ws"
        );
    }

    #[test]
    fn terminal_websocket_url_rejects_values_outside_the_terminal_endpoint() {
        for value in [
            "http://host/ws?session_name=dev",
            "ws://host/other?session_name=dev",
            "ws://host/ws?session_name=dev&session_name=other",
            "ws://host/ws?session_name=dev&unknown=value",
            "ws://user:password@host/ws?session_name=dev",
            "ws://host/ws?session_name=dev#fragment",
        ] {
            assert!(
                TerminalWebsocketUrl::try_new(value.to_owned()).is_err(),
                "{value}"
            );
        }
    }
}
