//! The URLs and headers through which mimux frames local apps and proxies to their sockets.

use mimux_models::{
    apps::{AppActivationToken, AppLink, AppPath},
    connections::ConnectionCredential,
};

pub mod items_feed;

/// Every app request starts here, followed by its grant and the app-relative path.
pub const MOUNT_PREFIX: &str = "/api/apps/";
/// An app's root, which keeps its trailing slash.
pub const MOUNT_ROOT_ROUTE: &str = "/api/apps/{grant}/";
pub const MOUNT_ROUTE: &str = "/api/apps/{grant}/{*path}";
/// Names the project a grant opened the app for, as [`encode_project_path`] writes it.
pub const PROJECT_PATH_HEADER: &str = "mimux-project-path";
/// Names the version of the proxy rules on every request mimux forwards.
pub const APPS_VERSION_HEADER: &str = "mimux-apps-version";
pub const APPS_VERSION: &str = "1";
/// Where mimux asks an app on its socket to show a link in its own window.
pub const REVEAL_PATH: &str = "/mimux/v1/reveal";

/// The JSON body of a request to [`REVEAL_PATH`]: `{"link"}`, with `"activation_token"` when the
/// click that asked for the reveal brought one, which an app that knows it raises its window with
/// and others ignore.
#[must_use]
pub fn encode_reveal_body(
    link: &AppLink,
    activation_token: Option<&AppActivationToken>,
) -> Vec<u8> {
    let mut body = serde_json::json!({ "link": link.as_ref() });
    if let Some(token) = activation_token {
        body["activation_token"] = token.as_ref().into();
    }
    body.to_string().into_bytes()
}

/// The same-origin URL a frame loads to open the app at `link` under `grant`.
#[must_use]
pub fn mounted_url(grant: &ConnectionCredential, link: &AppLink) -> String {
    format!("{MOUNT_PREFIX}{}/{link}", grant.expose())
}

/// Validates a mount URL received by the browser before using it as a frame source.
#[must_use]
pub fn decode_mounted_url(value: &str) -> Option<(ConnectionCredential, AppLink)> {
    let (grant, link) = value.strip_prefix(MOUNT_PREFIX)?.split_once('/')?;
    let grant = ConnectionCredential::parse(grant.to_owned()).ok()?;
    let link = AppLink::try_new(link.to_owned()).ok()?;
    Some((grant, link))
}

/// Percent-encodes the path as UTF-8, leaving only unreserved characters and `/` as they are, so
/// any path fits in a header value.
#[must_use]
pub fn encode_project_path(path: &AppPath) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(path.as_ref().len());
    for &byte in path.as_ref().as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    #[test]
    fn reveal_bodies_carry_the_link_and_any_activation_token_as_json() {
        let link = AppLink::try_new(r#"rounds/a"b/2@gus/?x=1"#.to_owned()).unwrap();

        let token = AppActivationToken::try_new("mutter/1".to_owned()).unwrap();

        let bare: serde_json::Value =
            serde_json::from_slice(&encode_reveal_body(&link, None)).unwrap();
        let raising: serde_json::Value =
            serde_json::from_slice(&encode_reveal_body(&link, Some(&token))).unwrap();

        assert_eq!(
            bare,
            serde_json::json!({ "link": r#"rounds/a"b/2@gus/?x=1"# })
        );
        assert_eq!(
            raising,
            serde_json::json!({ "link": r#"rounds/a"b/2@gus/?x=1"#, "activation_token": "mutter/1" })
        );
    }

    #[test]
    fn project_paths_keep_only_unreserved_characters_and_slashes() {
        let path = AppPath::normalize("/home/ana/café games/a+b%~_.-").unwrap();
        assert_eq!(
            encode_project_path(&path),
            "/home/ana/caf%C3%A9%20games/a%2Bb%25~_.-"
        );
    }

    #[test]
    fn received_mount_urls_carry_a_grant_and_a_link_under_the_app_root() {
        let grant = ConnectionCredential::from_bytes([1; 32]);
        let link = AppLink::try_new("rounds/a/2/?view=grid".to_owned()).unwrap();
        let value = mounted_url(&grant, &link);
        assert_eq!(
            value,
            format!("/api/apps/{}/rounds/a/2/?view=grid", grant.expose())
        );
        let (decoded_grant, decoded_link) = decode_mounted_url(&value).unwrap();
        assert_eq!(decoded_grant.expose(), grant.expose());
        assert_eq!(decoded_link, link);
        let root = mounted_url(&grant, &AppLink::default());
        assert!(root.ends_with('/'));
        assert_eq!(decode_mounted_url(&root).unwrap().1, AppLink::default());
        for invalid in [
            format!("https://other.invalid{value}"),
            format!("/api/apps/{}", grant.expose()),
            format!("/api/apps/{}/../files", grant.expose()),
            format!("/api/apps/{}//evil.example/", grant.expose()),
            "/api/apps/short/".to_owned(),
        ] {
            assert!(decode_mounted_url(&invalid).is_none(), "{invalid}");
        }
    }
}
