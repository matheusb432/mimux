//! Pure transport helpers (no web APIs): build the session WebSocket URL and map
//! the connection state to a (label, css-class) pair for the AppBar conn pill.
//! Kept pure so they unit-test on the host with plain `cargo test`.

use leptos_use::core::ConnectionReadyState;

/// `protocol` is `window.location.protocol` ("https:" / "http:"); `host` is
/// `location.host`. Returns the `/ws?session=` URL with `wss`/`ws` chosen to
/// match, and the session name percent-encoded.
pub fn ws_url(protocol: &str, host: &str, session: &str) -> String {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    format!("{scheme}://{host}/ws?session={}", encode_component(session))
}

/// Minimal RFC 3986 component encoding (sessions are usually plain, but names can
/// contain spaces/slashes). Avoids pulling a crate for three characters.
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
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
    use super::*;
    use leptos_use::core::ConnectionReadyState::*;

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
