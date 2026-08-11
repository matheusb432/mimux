//! Pure terminal WebSocket URL construction.

use std::fmt::Write as _;

use mimux_models::SessionName;
use nutype::nutype;
use percent_encoding::utf8_percent_encode;
use url::Url;

use crate::shared::url::URI_COMPONENT;

/// A validated URL for the Mimux terminal WebSocket endpoint.
#[nutype(
    validate(predicate = is_valid_terminal_websocket_url),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display)
)]
pub(super) struct TerminalWebsocketUrl(String);

/// Builds a validated terminal WebSocket URL with an optional working directory.
///
/// # Errors
///
/// Returns [`TerminalWebsocketUrlError`] when the generated URL does not match the terminal
/// endpoint invariant.
pub(super) fn terminal_websocket_url(
    protocol: &str,
    host: &str,
    session_name: &SessionName,
    working_directory: Option<&str>,
) -> Result<TerminalWebsocketUrl, TerminalWebsocketUrlError> {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let mut url = format!("{scheme}://{host}/ws?term={session_name}");
    if let Some(working_directory) = working_directory {
        let working_directory_encoded = utf8_percent_encode(working_directory, URI_COMPONENT);
        let _ = write!(url, "&cwd={working_directory_encoded}");
    }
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

    let mut has_term = false;
    let mut has_cwd = false;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "term" if !has_term && is_valid_terminal_session_name(value.as_ref()) => {
                has_term = true;
            }
            "cwd" if !has_cwd => {
                has_cwd = true;
            }
            _ => return false,
        }
    }
    has_term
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
            terminal_websocket_url("https:", "phone.example.net", &name("main"), None)
                .unwrap()
                .as_ref(),
            "wss://phone.example.net/ws?term=main"
        );
        assert_eq!(
            terminal_websocket_url("http:", "127.0.0.1:7681", &name("dev"), None)
                .unwrap()
                .as_ref(),
            "ws://127.0.0.1:7681/ws?term=dev"
        );
    }

    #[test]
    fn terminal_url_includes_only_a_requested_working_directory() {
        assert_eq!(
            terminal_websocket_url("https:", "h", &name("dev"), Some("/home/user/my project"),)
                .unwrap()
                .as_ref(),
            "wss://h/ws?term=dev&cwd=%2Fhome%2Fuser%2Fmy%20project"
        );
        assert_eq!(
            terminal_websocket_url("https:", "h", &name("dev"), None)
                .unwrap()
                .as_ref(),
            "wss://h/ws?term=dev"
        );
    }

    #[test]
    fn terminal_websocket_url_rejects_values_outside_the_terminal_endpoint() {
        for value in [
            "http://host/ws?term=dev",
            "ws://host/other?term=dev",
            "ws://host/ws",
            "ws://host/ws?term=dev&term=other",
            "ws://host/ws?term=dev&unknown=value",
            "ws://user:password@host/ws?term=dev",
            "ws://host/ws?term=dev#fragment",
        ] {
            assert!(
                TerminalWebsocketUrl::try_new(value.to_owned()).is_err(),
                "{value}"
            );
        }
    }
}
