//! Pure transport helpers (no web APIs): build the session WebSocket URL and map
//! the connection state to a (label, tone) pair for the `AppBar` conn pill. Kept
//! pure so they unit-test on the host with plain `cargo test`; the component maps
//! [`ConnTone`] to its scoped class constant.

use std::fmt::Write as _;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use transport::client::ConnState;

/// RFC 3986 unreserved set: everything is percent-encoded except `A-Za-z0-9`
/// and `-_.~`. (`NON_ALPHANUMERIC` encodes all non-alphanumerics; we exempt the
/// four unreserved punctuation bytes.)
pub(crate) const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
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

/// Build the PTY terminal WebSocket URL: `{ws|wss}://{host}/ws?term={name}`
/// with an optional `&cwd={cwd}` appended when `Some`. Both `name` and `cwd`
/// are percent-encoded with the `COMPONENT` set.
pub fn term_ws_url(protocol: &str, host: &str, name: &str, cwd: Option<&str>) -> String {
    let scheme = if protocol == "https:" { "wss" } else { "ws" };
    let name_enc = utf8_percent_encode(name, COMPONENT);
    let mut url = format!("{scheme}://{host}/ws?term={name_enc}");
    if let Some(cwd) = cwd {
        let cwd_enc = utf8_percent_encode(cwd, COMPONENT);
        let _ = write!(url, "&cwd={cwd_enc}");
    }
    url
}

/// The visual tone of the `AppBar` connection pill. The component maps each variant
/// to its scoped class constant, keeping this module web- and style-free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnTone {
    Ok,
    Wait,
    Off,
}

/// Map (`ConnCore` state, idle-locked) → (pill text, pill tone). `idle` wins: an
/// idle-locked session reads "locked" regardless of the underlying socket.
pub fn conn_pill(state: ConnState, idle: bool) -> (&'static str, ConnTone) {
    if idle {
        return ("locked", ConnTone::Off);
    }
    match state {
        ConnState::Connected => ("secured · live", ConnTone::Ok),
        ConnState::New | ConnState::Connecting => ("connecting…", ConnTone::Wait),
        ConnState::Degraded | ConnState::Failed => ("reconnecting…", ConnTone::Wait),
    }
}

#[cfg(test)]
mod tests {
    use transport::client::ConnState;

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
    fn conn_pill_maps_states() {
        // idle lock wins over the socket state.
        assert_eq!(
            conn_pill(ConnState::Connected, true),
            ("locked", ConnTone::Off)
        );
        assert_eq!(
            conn_pill(ConnState::Connected, false),
            ("secured · live", ConnTone::Ok)
        );
        assert_eq!(
            conn_pill(ConnState::Connecting, false),
            ("connecting…", ConnTone::Wait)
        );
        assert_eq!(
            conn_pill(ConnState::New, false),
            ("connecting…", ConnTone::Wait)
        );
        assert_eq!(
            conn_pill(ConnState::Degraded, false),
            ("reconnecting…", ConnTone::Wait)
        );
        assert_eq!(
            conn_pill(ConnState::Failed, false),
            ("reconnecting…", ConnTone::Wait)
        );
    }

    #[test]
    fn term_ws_url_uses_wss_for_https() {
        assert_eq!(
            term_ws_url("https:", "phone.example.net", "main", None),
            "wss://phone.example.net/ws?term=main"
        );
    }

    #[test]
    fn term_ws_url_uses_ws_for_http() {
        assert_eq!(
            term_ws_url("http:", "127.0.0.1:7681", "dev", None),
            "ws://127.0.0.1:7681/ws?term=dev"
        );
    }

    #[test]
    fn term_ws_url_appends_cwd_when_some() {
        assert_eq!(
            term_ws_url("https:", "h", "dev", Some("/home/user/my project")),
            "wss://h/ws?term=dev&cwd=%2Fhome%2Fuser%2Fmy%20project"
        );
    }

    #[test]
    fn term_ws_url_omits_cwd_when_none() {
        assert_eq!(
            term_ws_url("https:", "h", "dev", None),
            "wss://h/ws?term=dev"
        );
    }

    #[test]
    fn term_ws_url_percent_encodes_name() {
        assert_eq!(
            term_ws_url("https:", "h", "my session/1", None),
            "wss://h/ws?term=my%20session%2F1"
        );
    }
}
