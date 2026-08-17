//! Pure terminal WebSocket URL construction.

use mimux_models::SessionName;
use nutype::nutype;
use url::Url;

/// A validated URL for the Mimux terminal WebSocket endpoint.
#[nutype(
    validate(predicate = is_valid_terminal_websocket_url),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display)
)]
pub(super) struct TerminalWebsocketUrl(String);

/// Builds a validated terminal WebSocket URL for one tmux session.
///
/// # Errors
///
/// Returns [`TerminalWebsocketUrlError`] when the generated URL does not match the terminal
/// endpoint invariant.
pub(super) fn terminal_websocket_url(
    protocol: &str,
    host: &str,
    session_name: &SessionName,
) -> Result<TerminalWebsocketUrl, TerminalWebsocketUrlError> {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let url = format!("{scheme}://{host}/ws?session_name={session_name}");
    TerminalWebsocketUrl::try_new(url)
}

fn is_valid_terminal_websocket_url(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !matches!(url.scheme(), "ws" | "wss")
        || url.host_str().is_none_or(str::is_empty)
        || url.path() != "/ws"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }

    let mut has_session_name = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "session_name"
                if !has_session_name && is_valid_terminal_session_name(value.as_ref()) =>
            {
                has_session_name = true;
            }
            _ => return false,
        }
    }
    has_session_name
}

fn is_valid_terminal_session_name(value: &str) -> bool {
    SessionName::try_new(value.to_owned()).is_ok_and(|session_name| session_name.as_ref() == value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_string()).unwrap()
    }

    #[test]
    fn terminal_url_selects_the_websocket_scheme() {
        assert_eq!(
            terminal_websocket_url("https:", "phone.example.net", &name("main"))
                .unwrap()
                .as_ref(),
            "wss://phone.example.net/ws?session_name=main"
        );
        assert_eq!(
            terminal_websocket_url("http:", "127.0.0.1:7681", &name("dev"))
                .unwrap()
                .as_ref(),
            "ws://127.0.0.1:7681/ws?session_name=dev"
        );
    }

    #[test]
    fn terminal_websocket_url_rejects_values_outside_the_terminal_endpoint() {
        for value in [
            "http://host/ws?session_name=dev",
            "ws://host/other?session_name=dev",
            "ws://host/ws",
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
