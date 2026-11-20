//! Native document navigation for rendered file previews.

pub const PATH: &str = "/api/files/preview";
pub const MOUNT_PATH: &str = "/api/files/preview/mount";
pub const MOUNT_ROUTE: &str = "/api/files/preview/{grant}/{*path}";
pub const MOUNT_PREFIX: &str = "/api/files/preview/";
/// Preserves native navigation destination when a service worker forwards a fetch.
pub const DESTINATION_HEADER: &str = "x-mimux-preview-destination";

const PATH_QUERY_KEY: &str = "path";

/// Expands to the sandbox tokens so `concat!` can derive the response policy at compile time.
macro_rules! sandbox_tokens {
    () => {
        "allow-scripts allow-popups allow-popups-to-escape-sandbox"
    };
}

/// Frame sandbox for rendered previews. Omitting `allow-same-origin` keeps the
/// document away from the app's DOM, storage, and session cookie.
pub const SANDBOX_TOKENS: &str = sandbox_tokens!();

/// Opaque preview frames need explicit playback delegation.
pub const FRAME_PERMISSIONS: &str = "clipboard-write; autoplay *";

/// Response policy that enforces [`SANDBOX_TOKENS`] even when the preview URL is opened directly,
/// and lets only this server's own pages embed the response.
pub const CONTENT_SECURITY_POLICY: &str =
    concat!("sandbox ", sandbox_tokens!(), "; frame-ancestors 'self'");

/// [`CONTENT_SECURITY_POLICY`] that also lets `page` embed the response, for a frame mounted by
/// a page another computer served, such as the installed client's while it uses this one.
#[must_use]
pub fn content_security_policy_embedded_by(
    page: &mimux_models::connections::ConnectionOrigin,
) -> String {
    format!("{CONTENT_SECURITY_POLICY} {}", page.as_str())
}

#[derive(Debug, serde::Deserialize)]
pub struct FilePreviewRequest {
    pub path: String,
}

impl FilePreviewRequest {
    /// Returns the same-origin URL whose query decodes back into this request.
    #[must_use]
    pub fn url(&self) -> String {
        self.url_for(PATH)
    }

    #[must_use]
    pub fn mount_url(&self) -> String {
        self.url_for(MOUNT_PATH)
    }

    fn url_for(&self, route: &str) -> String {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair(PATH_QUERY_KEY, &self.path)
            .finish();
        format!("{route}?{query}")
    }
}

#[must_use]
pub fn mounted_url(
    grant: &mimux_models::connections::ConnectionCredential,
    path: &mimux_models::files::FilePreviewPath,
) -> String {
    let path = path
        .as_str()
        .split('/')
        .map(|segment| {
            url::form_urlencoded::byte_serialize(segment.as_bytes())
                .collect::<String>()
                .replace('+', "%20")
        })
        .collect::<Vec<_>>()
        .join("/");
    format!("{MOUNT_PREFIX}{}/{path}", grant.expose())
}

/// Validates a preview URL received by the app before using it as a frame source.
#[must_use]
pub fn decode_mounted_url(
    value: &str,
) -> Option<(
    mimux_models::connections::ConnectionCredential,
    mimux_models::files::FilePreviewPath,
)> {
    let (grant, path) = value.strip_prefix(MOUNT_PREFIX)?.split_once('/')?;
    let grant = mimux_models::connections::ConnectionCredential::parse(grant.to_owned()).ok()?;
    let path = url::form_urlencoded::parse(path.as_bytes())
        .next()?
        .0
        .into_owned();
    let path = mimux_models::files::FilePreviewPath::parse(path).ok()?;
    (mounted_url(&grant, &path) == value).then_some((grant, path))
}

#[cfg(test)]
mod tests {
    use mimux_models::{connections::ConnectionCredential, files::FilePreviewPath};

    use super::*;

    #[test]
    fn received_preview_urls_preserve_file_names_and_reject_other_destinations() {
        let grant = ConnectionCredential::from_bytes([1; 32]);
        let path = FilePreviewPath::parse("docs/review + # ? &= café.html".to_owned()).unwrap();
        let value = mounted_url(&grant, &path);
        let decoded = decode_mounted_url(&value).unwrap();
        assert_eq!(decoded.0.expose(), grant.expose());
        assert_eq!(decoded.1, path);
        for invalid in [
            format!("https://other.invalid{value}"),
            "javascript:alert(1)".to_owned(),
            format!("{value}?other=1"),
            format!("{MOUNT_PREFIX}{}/../private.html", grant.expose()),
            format!("{MOUNT_PREFIX}{}/index.html&other=1", grant.expose()),
        ] {
            assert!(decode_mounted_url(&invalid).is_none());
        }
    }
}
