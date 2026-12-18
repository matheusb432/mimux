//! Serves embedded client assets in the brotli or zstd encoding the client build precompressed.
//!
//! The client build replaces each compressible file with `<file>.br` and `<file>.zst`, so the
//! binary carries no identity copy; the rare client that accepts neither gets the zstd copy
//! decoded. A client served by `trunk serve` has only identity files, which are served as they
//! are.
//!
//! Content-hashed build outputs and versioned file icons are immutable; every other asset is
//! revalidated against its content entity tag, so an unchanged one costs a `304`, not its body.
//!
//! The shell carries [the page's content security policy](SHELL_CONTENT_SECURITY_POLICY).

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use axum::{
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use mimux_models::connections::build_identity::BuildIdentity;
use rust_embed::EmbeddedFile;

use self::encoding::ContentCoding;

mod encoding;

#[cfg(not(debug_assertions))]
#[derive(rust_embed::RustEmbed)]
#[folder = "browser-dist"]
struct BinaryClient;

/// The browser client a server binary serves, which [`embedded_client!`](crate::embedded_client)
/// names for [`run`](crate::run).
///
/// An optimized binary embeds the client build its package held when it compiled. A debug binary
/// reads its checkout's client build at each request instead, so a client rebuild needs no server
/// rebuild.
///
/// Each binary names that directory with `env!("CARGO_MANIFEST_DIR")`, which the compiler tracks:
/// a compiler cache keys the binary to its checkout, and nothing depends on a binary. In this
/// library the same `env!` would key the library, and every crate depending on it, to one
/// checkout. The debug build of an embedding derive reads the package directory untracked, so the
/// path stays out of the cache key, and a checkout restores the library another checkout built
/// and serves that checkout's client.
#[derive(Debug)]
pub struct EmbeddedClient(ClientSource);

#[derive(Debug)]
enum ClientSource {
    #[cfg(not(debug_assertions))]
    Binary,
    CheckoutDirectory(PathBuf),
}

static EMBEDDED_CLIENT: OnceLock<EmbeddedClient> = OnceLock::new();

impl EmbeddedClient {
    /// The client build an optimized binary embeds.
    #[cfg(not(debug_assertions))]
    #[doc(hidden)]
    #[must_use]
    pub const fn from_binary() -> Self {
        Self(ClientSource::Binary)
    }

    /// The client build in `directory`, read at each request.
    #[doc(hidden)]
    #[must_use]
    pub fn from_checkout_directory(directory: PathBuf) -> Self {
        Self(ClientSource::CheckoutDirectory(directory))
    }

    /// Serves this client for the rest of the process, unless the process already serves one.
    pub(crate) fn serve(self) {
        EMBEDDED_CLIENT.get_or_init(|| self);
    }

    fn file(&self, path: &str) -> Option<EmbeddedFile> {
        match &self.0 {
            #[cfg(not(debug_assertions))]
            ClientSource::Binary => BinaryClient::get(path),
            ClientSource::CheckoutDirectory(directory) => read_directory_file(directory, path),
        }
    }
}

/// Reads `path` under `directory`; a path that resolves outside the directory reads nothing.
fn read_directory_file(directory: &Path, path: &str) -> Option<EmbeddedFile> {
    let directory = directory.canonicalize().ok()?;
    let file = directory.join(path).canonicalize().ok()?;
    if !file.starts_with(&directory) {
        return None;
    }
    rust_embed::utils::read_file_from_fs(&file).ok()
}

fn embedded_file(path: &str) -> Option<EmbeddedFile> {
    EMBEDDED_CLIENT.get()?.file(path)
}

/// Name the build of the shell, which [the service worker](../../../mimux-browser/pwa/sw.js)
/// compares to keep the newest client it has fetched from any box.
pub(crate) const SHELL_BUILD_VERSION_HEADER: HeaderName =
    HeaderName::from_static("x-mimux-build-version");
pub(crate) const SHELL_BUILD_COMMIT_HEADER: HeaderName =
    HeaderName::from_static("x-mimux-build-commit");
pub(crate) const SHELL_BUILD_COMMITTED_AT_HEADER: HeaderName =
    HeaderName::from_static("x-mimux-build-committed-at");
const SHELL_PATH: &str = "index.html";

/// The app page runs only its own scripts, embeds no plugins, and only its own origin may frame
/// it. The page calls the workspace's other boxes, their WebTransport ports, and a home phone's
/// relay over HTTPS. Frames, media and Markdown images can also use HTTP. Leptos writes
/// `style` attributes and xterm.js adds `<style>` elements, so styles may be inline; neither
/// runs script.
const SHELL_CONTENT_SECURITY_POLICY: HeaderValue = HeaderValue::from_static(concat!(
    "default-src 'self'; ",
    "script-src 'self' 'wasm-unsafe-eval'; ",
    "style-src 'self' 'unsafe-inline'; ",
    "connect-src 'self' https:; ",
    "frame-src 'self' https: http:; ",
    "img-src 'self' data: blob: https: http:; ",
    "media-src 'self' blob: https: http:; ",
    "object-src 'none'; ",
    "base-uri 'none'; ",
    "frame-ancestors 'self'"
));

const BROTLI_SUFFIX: &str = ".br";
const ZSTD_SUFFIX: &str = ".zst";

/// The embedded representations of one client path.
enum ClientAsset {
    /// A file the build left as it is.
    Identity(EmbeddedFile),
    /// A compressible file the build replaced with its encodings.
    Precompressed {
        brotli: EmbeddedFile,
        zstd: EmbeddedFile,
    },
}

impl ClientAsset {
    fn find(path: &str) -> Option<Self> {
        if path.ends_with(BROTLI_SUFFIX) || path.ends_with(ZSTD_SUFFIX) {
            return None;
        }
        if let Some(identity) = embedded_file(path) {
            return Some(Self::Identity(identity));
        }
        Some(Self::Precompressed {
            brotli: embedded_file(&format!("{path}{BROTLI_SUFFIX}"))?,
            zstd: embedded_file(&format!("{path}{ZSTD_SUFFIX}"))?,
        })
    }

    const fn has(&self, coding: ContentCoding) -> bool {
        matches!(
            (self, coding),
            (Self::Precompressed { .. }, _) | (Self::Identity(_), ContentCoding::Identity)
        )
    }

    /// A precompressed asset's zstd file stands for its content, which every encoding shares.
    fn content_sha256(&self) -> [u8; 32] {
        match self {
            Self::Identity(file) | Self::Precompressed { zstd: file, .. } => {
                file.metadata.sha256_hash()
            }
        }
    }

    fn body(self, coding: ContentCoding) -> std::io::Result<Cow<'static, [u8]>> {
        match (self, coding) {
            (Self::Identity(file), _) => Ok(file.data),
            (Self::Precompressed { brotli, .. }, ContentCoding::Brotli) => Ok(brotli.data),
            (Self::Precompressed { zstd, .. }, ContentCoding::Zstd) => Ok(zstd.data),
            (Self::Precompressed { zstd, .. }, ContentCoding::Identity) => {
                zstd::decode_all(zstd.data.as_ref()).map(Cow::Owned)
            }
        }
    }
}

pub(crate) async fn static_handler(headers: HeaderMap, uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let requested_path = if raw.is_empty() { SHELL_PATH } else { raw };
    let (path, asset) = if let Some(asset) = ClientAsset::find(requested_path) {
        (requested_path, asset)
    } else if is_client_navigation(&headers, requested_path) {
        let Some(index) = ClientAsset::find(SHELL_PATH) else {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "client index unavailable",
            )
                .into_response();
        };
        (SHELL_PATH, index)
    } else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let entity_tag = entity_tag(&asset.content_sha256());
    let cache_control = asset_cache_control(path);
    if let Some(entity_tag) = &entity_tag
        && headers
            .get(header::IF_NONE_MATCH)
            .is_some_and(|value| entity_tag_matches(value, entity_tag))
    {
        let mut response = (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, entity_tag.clone()),
                (header::CACHE_CONTROL, cache_control),
                (header::VARY, HeaderValue::from_static("Accept-Encoding")),
            ],
        )
            .into_response();
        if path == SHELL_PATH {
            insert_shell_headers(response.headers_mut(), crate::build_identity().as_ref());
        }
        return response;
    }
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let coding = encoding::negotiate(headers.get(header::ACCEPT_ENCODING), |coding| {
        asset.has(coding)
    });
    let Ok(body) = asset.body(coding) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            "embedded asset is corrupt",
        )
            .into_response();
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, mime.as_ref()),
            (header::VARY, "Accept-Encoding"),
        ],
        body,
    )
        .into_response();
    let response_headers = response.headers_mut();
    if let Some(content_encoding) = coding.header_value() {
        response_headers.insert(
            header::CONTENT_ENCODING,
            HeaderValue::from_static(content_encoding),
        );
    }
    response_headers.insert(header::CACHE_CONTROL, cache_control);
    if let Some(entity_tag) = entity_tag {
        response_headers.insert(header::ETAG, entity_tag);
    }
    if path == SHELL_PATH {
        insert_shell_headers(response_headers, crate::build_identity().as_ref());
    }
    response
}

/// Gives a shell response its content security policy and names `build` on it.
fn insert_shell_headers(headers: &mut HeaderMap, build: Option<&BuildIdentity>) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        SHELL_CONTENT_SECURITY_POLICY,
    );
    insert_shell_build(headers, build);
}

/// Names `build` on a shell response; a build that recorded none names nothing.
fn insert_shell_build(headers: &mut HeaderMap, build: Option<&BuildIdentity>) {
    let Some(build) = build else {
        return;
    };
    let Ok(commit) = HeaderValue::from_str(build.commit().as_str()) else {
        return;
    };
    if let Some(version) = build.version_string()
        && let Ok(value) = HeaderValue::from_str(&version)
    {
        headers.insert(SHELL_BUILD_VERSION_HEADER, value);
    }
    headers.insert(SHELL_BUILD_COMMIT_HEADER, commit);
    headers.insert(
        SHELL_BUILD_COMMITTED_AT_HEADER,
        HeaderValue::from(build.committed_at().as_second()),
    );
}

fn asset_cache_control(path: &str) -> HeaderValue {
    if path.starts_with("file-icons/") || is_content_hashed_build_asset(path) {
        HeaderValue::from_static("public, max-age=31536000, immutable")
    } else {
        HeaderValue::from_static("no-cache")
    }
}

/// Trunk names build outputs `<name>-<hash>[_bg].<extension>` from their content, writing the
/// hash's 64 bits in lowercase hexadecimal without leading zeros; a hash of fewer than 8 digits is
/// vanishingly rare, so shorter names read as unhashed, as the service worker reads them.
fn is_content_hashed_build_asset(path: &str) -> bool {
    let Some((stem, extension)) = path.rsplit_once('.') else {
        return false;
    };
    if path.contains('/') || !matches!(extension, "css" | "js" | "wasm") {
        return false;
    }
    let stem = stem.trim_suffix("_bg");
    stem.rsplit_once('-').is_some_and(|(name, hash)| {
        !name.is_empty()
            && (8..=16).contains(&hash.len())
            && hash
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Weak, because every encoding of the content shares one tag.
fn entity_tag(content_sha256: &[u8; 32]) -> Option<HeaderValue> {
    use std::fmt::Write as _;

    let mut tag = String::with_capacity(4 + content_sha256.len() * 2);
    tag.push_str("W/\"");
    for byte in &content_sha256[..16] {
        let _ = write!(tag, "{byte:02x}");
    }
    tag.push('"');
    HeaderValue::try_from(tag).ok()
}

fn entity_tag_matches(if_none_match: &HeaderValue, entity_tag: &HeaderValue) -> bool {
    fn opaque_tag(tag: &str) -> &str {
        tag.trim().trim_start_matches("W/")
    }

    let (Ok(candidates), Ok(current)) = (if_none_match.to_str(), entity_tag.to_str()) else {
        return false;
    };
    let current = opaque_tag(current);
    candidates
        .split(',')
        .any(|candidate| candidate.trim() == "*" || opaque_tag(candidate) == current)
}

fn is_client_navigation(headers: &HeaderMap, path: &str) -> bool {
    Path::new(path).extension().is_none()
        && headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.split(',').any(|item| item.trim() == "text/html"))
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn extensionless_html_requests_use_client_routing() {
        let headers = HeaderMap::from_iter([(header::ACCEPT, "text/html".parse().unwrap())]);

        assert!(is_client_navigation(&headers, "files"));
        assert!(is_client_navigation(&headers, "settings/terminal"));
        assert!(!is_client_navigation(&headers, "missing.js"));
    }

    #[test]
    fn extensionless_non_html_requests_remain_missing_assets() {
        let headers = HeaderMap::from_iter([(header::ACCEPT, "application/json".parse().unwrap())]);

        assert!(!is_client_navigation(&headers, "missing"));
    }

    #[test]
    fn versioned_and_content_hashed_assets_are_immutable() {
        for path in [
            "file-icons/catppuccin-v1.26.0/catalog.tsv",
            "mimux-browser-59ee484213d97513.js",
            "mimux-browser-d207d431649dc376_bg.wasm",
            "mimux-browser-5cf648175424e02_bg.wasm",
            "generated-43f232114436bc8a.css",
        ] {
            assert_eq!(
                asset_cache_control(path),
                "public, max-age=31536000, immutable",
                "{path}"
            );
        }
    }

    #[test]
    fn unversioned_assets_revalidate() {
        for path in [
            "index.html",
            "sw.js",
            "pwa-register.js",
            "manifest.webmanifest",
            "fonts/maple-mono-regular.woff2",
            "xterm/xterm.js",
            "mimux-browser-59ee484.js",
            "mimux-browser-59ee484213d975130.js",
            "mimux-browser-59EE484213D97513.js",
            "nested/mimux-browser-59ee484213d97513.js",
        ] {
            assert_eq!(asset_cache_control(path), "no-cache", "{path}");
        }
    }

    #[test]
    fn if_none_match_accepts_weak_strong_listed_and_wildcard_tags() {
        let tag = entity_tag(&[0xab; 32]).unwrap();
        let current = tag.to_str().unwrap().to_owned();
        let strong = current.trim_start_matches("W/").to_owned();
        for header in [
            current.clone(),
            strong,
            format!("W/\"other\", {current}"),
            "*".to_owned(),
        ] {
            assert!(
                entity_tag_matches(&HeaderValue::try_from(header.as_str()).unwrap(), &tag),
                "{header}"
            );
        }
        assert!(!entity_tag_matches(
            &HeaderValue::from_static("W/\"other\""),
            &tag
        ));
    }

    /// Serves the client this build of the tests has, as a binary of its profile does. Cargo and
    /// Nextest name the package directory to each test they run; `embedded_client!` would compile
    /// the checkout's path into the test build.
    fn serve_checkout_client() {
        #[cfg(debug_assertions)]
        let client = EmbeddedClient::from_checkout_directory(
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("browser-dist"),
        );
        #[cfg(not(debug_assertions))]
        let client = EmbeddedClient::from_binary();
        client.serve();
    }

    #[test]
    fn a_checkout_directory_serves_only_the_files_it_holds() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("client");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("index.html"), "shell").unwrap();
        let outside = root.path().join("outside.txt");
        std::fs::write(&outside, "outside").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, directory.join("link.txt")).unwrap();
        let client = EmbeddedClient::from_checkout_directory(directory);

        let shell = client.file("index.html").unwrap();
        assert_eq!(shell.data.as_ref(), b"shell");
        assert!(client.file("missing.js").is_none());
        assert!(client.file("../outside.txt").is_none());
        assert!(client.file(outside.to_str().unwrap()).is_none());
        #[cfg(unix)]
        assert!(client.file("link.txt").is_none());
    }

    #[tokio::test]
    async fn matching_validator_answers_not_modified_without_a_body() {
        serve_checkout_client();
        let shell = static_handler(HeaderMap::new(), Uri::from_static("/index.html")).await;
        let entity_tag = shell.headers().get(header::ETAG).unwrap().clone();
        let headers = HeaderMap::from_iter([(header::IF_NONE_MATCH, entity_tag.clone())]);

        let revalidated = static_handler(headers, Uri::from_static("/index.html")).await;

        assert_eq!(revalidated.status(), StatusCode::NOT_MODIFIED);
        assert_eq!(revalidated.headers().get(header::ETAG), Some(&entity_tag));
        assert_eq!(
            revalidated.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-cache"
        );
        assert_eq!(
            revalidated.headers().get(header::CONTENT_SECURITY_POLICY),
            Some(&SHELL_CONTENT_SECURITY_POLICY)
        );
        let body = axum::body::to_bytes(revalidated.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(body.is_empty());
    }

    async fn shell_response(
        accept_encoding: Option<&'static str>,
    ) -> (Option<String>, HeaderValue, Vec<u8>) {
        serve_checkout_client();
        let headers = HeaderMap::from_iter(
            accept_encoding.map(|value| (header::ACCEPT_ENCODING, HeaderValue::from_static(value))),
        );
        let response = static_handler(headers, Uri::from_static("/index.html")).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::VARY).unwrap(),
            "Accept-Encoding"
        );
        let content_encoding = response
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(|value| value.to_str().unwrap().to_owned());
        let entity_tag = response.headers().get(header::ETAG).unwrap().clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (content_encoding, entity_tag, body.to_vec())
    }

    fn decode(content_encoding: Option<&str>, body: &[u8]) -> std::io::Result<Vec<u8>> {
        match content_encoding {
            None => Ok(body.to_vec()),
            Some("zstd") => zstd::decode_all(body),
            Some("br") => {
                let mut decoded = Vec::new();
                brotli_decompressor::BrotliDecompress(&mut &*body, &mut decoded)?;
                Ok(decoded)
            }
            Some(other) => Err(std::io::Error::other(format!(
                "unexpected encoding {other}"
            ))),
        }
    }

    /// The checkout's client may be a precompressed build or `trunk serve` output, so whichever
    /// encoding answers must decode to the identity shell under the same tag.
    #[tokio::test]
    async fn every_negotiated_encoding_carries_the_identity_shell() {
        let (identity_encoding, identity_tag, identity) = shell_response(None).await;
        assert_eq!(identity_encoding, None);

        for accept_encoding in ["gzip, deflate, br, zstd", "zstd", "br;q=0, zstd", "gzip"] {
            let (content_encoding, entity_tag, body) = shell_response(Some(accept_encoding)).await;
            let decoded = decode(content_encoding.as_deref(), &body);
            assert_eq!(decoded.unwrap(), identity, "{accept_encoding}");
            assert_eq!(entity_tag, identity_tag, "{accept_encoding}");
        }
        assert_eq!(shell_response(Some("gzip")).await.0, None);
        assert_ne!(
            shell_response(Some("br;q=0, zstd")).await.0.as_deref(),
            Some("br")
        );
    }

    #[test]
    fn a_shell_names_its_build_for_the_service_worker() {
        let build = BuildIdentity::parse("4567cdef", 1_795_244_820, Some("1.2.3")).unwrap();
        let mut headers = HeaderMap::new();

        insert_shell_build(&mut headers, Some(&build));

        assert_eq!(headers.get(SHELL_BUILD_VERSION_HEADER).unwrap(), "1.2.3");
        assert_eq!(headers.get(SHELL_BUILD_COMMIT_HEADER).unwrap(), "4567cdef");
        assert_eq!(
            headers.get(SHELL_BUILD_COMMITTED_AT_HEADER).unwrap(),
            "1795244820"
        );
        let legacy = BuildIdentity::parse("abcd1234", 1_795_244_820, None).unwrap();
        let mut legacy_headers = HeaderMap::new();
        insert_shell_build(&mut legacy_headers, Some(&legacy));
        assert!(!legacy_headers.contains_key(SHELL_BUILD_VERSION_HEADER));
        assert_eq!(
            legacy_headers.get(SHELL_BUILD_COMMIT_HEADER).unwrap(),
            "abcd1234"
        );

        let mut unrecorded = HeaderMap::new();
        insert_shell_build(&mut unrecorded, None);
        assert!(unrecorded.is_empty());
    }

    #[tokio::test]
    async fn the_shell_carries_the_content_security_policy_on_every_client_route() {
        serve_checkout_client();
        let navigation = HeaderMap::from_iter([(header::ACCEPT, "text/html".parse().unwrap())]);
        for path in ["/", "/index.html", "/settings/terminal"] {
            let response = static_handler(navigation.clone(), Uri::from_static(path)).await;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(
                response.headers().get(header::CONTENT_SECURITY_POLICY),
                Some(&SHELL_CONTENT_SECURITY_POLICY),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn precompressed_files_are_not_addressable() {
        for path in ["/index.html.br", "/index.html.zst"] {
            let response = static_handler(HeaderMap::new(), Uri::from_static(path)).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}
