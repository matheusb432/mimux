//! Pure terminal WebSocket URL construction.

use std::fmt::Write as _;

use mimux_models::SessionName;
use percent_encoding::utf8_percent_encode;

use crate::shared::url::URI_COMPONENT;

/// Builds a terminal WebSocket URL with a validated session identity and optional working
/// directory.
pub(super) fn terminal_websocket_url(
    protocol: &str,
    host: &str,
    session_name: &SessionName,
    working_directory: Option<&str>,
) -> String {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let mut url = format!("{scheme}://{host}/ws?term={session_name}");
    if let Some(working_directory) = working_directory {
        let working_directory_encoded = utf8_percent_encode(working_directory, URI_COMPONENT);
        let _ = write!(url, "&cwd={working_directory_encoded}");
    }
    url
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
            terminal_websocket_url("https:", "phone.example.net", &name("main"), None),
            "wss://phone.example.net/ws?term=main"
        );
        assert_eq!(
            terminal_websocket_url("http:", "127.0.0.1:7681", &name("dev"), None),
            "ws://127.0.0.1:7681/ws?term=dev"
        );
    }

    #[test]
    fn terminal_url_includes_only_a_requested_working_directory() {
        assert_eq!(
            terminal_websocket_url("https:", "h", &name("dev"), Some("/home/user/my project"),),
            "wss://h/ws?term=dev&cwd=%2Fhome%2Fuser%2Fmy%20project"
        );
        assert_eq!(
            terminal_websocket_url("https:", "h", &name("dev"), None),
            "wss://h/ws?term=dev"
        );
    }
}
