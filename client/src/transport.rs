//! Pure transport helpers (no web APIs): build the session WebSocket URL and map
//! the connection state to a (label, css-class) pair for the AppBar conn pill.
//! Kept pure so they unit-test on the host with plain `cargo test`.

use leptos_use::core::ConnectionReadyState;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// RFC 3986 unreserved set: everything is percent-encoded except `A-Za-z0-9`
/// and `-_.~`. (`NON_ALPHANUMERIC` encodes all non-alphanumerics; we exempt the
/// four unreserved punctuation bytes.)
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// `protocol` is `window.location.protocol` ("https:" / "http:"); `host` is
/// `location.host`. Returns the `/ws?session=` URL with `wss`/`ws` chosen to
/// match, and the session name percent-encoded.
pub fn ws_url(protocol: &str, host: &str, session: &str) -> String {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let session = utf8_percent_encode(session, COMPONENT);
    format!("{scheme}://{host}/ws?session={session}")
}

/// Map (socket state, idle-locked) → (pill text, pill css class). `idle` wins:
/// an idle-locked session reads "locked" regardless of the underlying socket.
pub fn conn_label(state: ConnectionReadyState, idle: bool) -> (&'static str, &'static str) {
    if idle {
        return ("locked", "off");
    }
    match state {
        ConnectionReadyState::Open => ("secured · live", "ok"),
        ConnectionReadyState::Connecting => ("connecting…", "wait"),
        ConnectionReadyState::Closing | ConnectionReadyState::Closed => ("reconnecting…", "wait"),
    }
}

#[cfg(test)]
mod tests {
    use leptos_use::core::ConnectionReadyState::*;

    use super::*;

    #[test]
    fn ws_url_uses_wss_for_https_and_encodes_session() {
        assert_eq!(
            ws_url("https:", "phone.example.net", "self"),
            "wss://phone.example.net/ws?session=self"
        );
    }

    #[test]
    fn ws_url_uses_ws_for_http() {
        assert_eq!(
            ws_url("http:", "127.0.0.1:7681", "code"),
            "ws://127.0.0.1:7681/ws?session=code"
        );
    }

    #[test]
    fn ws_url_percent_encodes_unusual_names() {
        assert_eq!(
            ws_url("https:", "h", "a b/c"),
            "wss://h/ws?session=a%20b%2Fc"
        );
    }

    #[test]
    fn conn_label_maps_states() {
        // idle lock wins over the socket state.
        assert_eq!(conn_label(Open, true), ("locked", "off"));
        assert_eq!(conn_label(Open, false), ("secured · live", "ok"));
        assert_eq!(conn_label(Connecting, false), ("connecting…", "wait"));
        assert_eq!(conn_label(Closing, false), ("reconnecting…", "wait"));
        assert_eq!(conn_label(Closed, false), ("reconnecting…", "wait"));
    }
}
