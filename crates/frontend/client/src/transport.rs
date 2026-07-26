//! Pure terminal WebSocket URL construction.

use std::fmt::Write as _;

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// RFC 3986 component encoding set that preserves only unreserved characters.
pub(crate) const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Builds a terminal WebSocket URL with percent-encoded `term` and optional `cwd` values.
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

#[cfg(test)]
mod tests {
    use super::*;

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
