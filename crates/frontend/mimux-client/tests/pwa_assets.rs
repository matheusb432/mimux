#![cfg(test)]

//! The PWA contract the client's committed assets must declare.
//!
//! These read source files rather than drive a browser, so they belong with the
//! crate that owns the assets and run on every `just test` instead of behind
//! the browser gate.

use std::path::PathBuf;

/// Smallest believable size for a real icon, in bytes. Anything under this is a
/// leftover stub rather than artwork.
const ICON_SIZE_MIN_BYTES: u64 = 2048;

fn client_dir() -> PathBuf {
    let current_directory = std::env::current_dir().expect("resolving the test directory failed");
    if current_directory.join("pwa").is_dir() {
        current_directory
    } else {
        current_directory.join("crates/frontend/mimux-client")
    }
}

fn read(relative: &str) -> String {
    let path = client_dir().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("reading {}: {error}", path.display()))
}

#[test]
fn index_html_declares_the_installable_pwa_contract() {
    let index = read("index.html");
    for required in [
        "rel=\"manifest\"",
        "manifest.webmanifest",
        "apple-mobile-web-app-capable",
        "apple-touch-icon",
        "viewport-fit=cover",
        "pwa-register.js",
    ] {
        assert!(
            index.contains(required),
            "index.html must declare {required}"
        );
    }
}

#[test]
fn xterm_bundle_is_source_owned_and_available_offline() {
    let index = read("index.html");
    assert!(
        index.contains("<script src=\"xterm/addon-webgl.js\"></script>"),
        "index.html must load the vendored xterm WebGL addon"
    );

    let worker = read("pwa/sw.js");
    assert!(
        worker.contains("'/xterm/addon-webgl.js'"),
        "the xterm WebGL addon must be available offline"
    );

    let provenance = read("src/views/terminal/assets/xterm/PROVENANCE.txt");
    for package_version in [
        "@xterm/xterm       6.0.0",
        "@xterm/addon-fit   0.11.0",
        "@xterm/addon-webgl 0.19.0",
    ] {
        assert!(
            provenance.contains(package_version),
            "xterm provenance must identify {package_version}"
        );
    }
    let bundle = client_dir().join("src/views/terminal/assets/xterm/addon-webgl.js");
    let metadata = std::fs::metadata(&bundle)
        .unwrap_or_else(|error| panic!("vendored xterm WebGL addon missing: {error}"));
    assert!(
        metadata.len() > 100_000,
        "vendored xterm WebGL addon is unexpectedly small at {} bytes",
        metadata.len()
    );
}

#[test]
fn the_launch_shell_uses_the_shared_vector_mark() {
    let index = read("index.html");
    for required in [
        "id=\"launch-splash\"",
        "src=\"/app-icon.svg\"",
        ">Mimux</div>",
        "data-trunk rel=\"copy-file\" href=\"src/app/assets/app-icon.svg\"",
    ] {
        assert!(
            index.contains(required),
            "index.html must declare {required}"
        );
    }
    assert!(
        !index.contains("splash-concepts"),
        "the selected PNG is design evidence, not a shipped asset"
    );
    let worker = read("pwa/sw.js");
    assert!(
        worker.contains("'/app-icon.svg'"),
        "the vector launch mark must be available offline"
    );
}

#[test]
fn tailwind_source_keeps_component_styles_in_markup() {
    let styles = read("src/app/styles/tailwind.css");
    let selector_prefixes = ['.', '#'];

    for (line_index, line) in styles.lines().enumerate() {
        let line = line.trim_start();
        let is_component_selector = selector_prefixes
            .iter()
            .any(|prefix| line.starts_with(*prefix));
        let is_document_layout_selector = line.starts_with("html") || line.starts_with("body");

        assert!(
            !is_component_selector && !is_document_layout_selector,
            "tailwind.css line {} must use markup utilities instead of `{line}`",
            line_index + 1,
        );
    }
}

#[test]
fn the_web_manifest_describes_a_standalone_phone_app() {
    let manifest: serde_json::Value =
        serde_json::from_str(&read("pwa/manifest.webmanifest")).expect("manifest is valid JSON");

    assert_eq!(manifest["name"], "Mimux");
    assert_eq!(manifest["short_name"], "Mimux");
    assert_eq!(manifest["start_url"], "/");
    assert_eq!(manifest["scope"], "/");
    assert_eq!(manifest["display"], "standalone");

    let display_override = manifest["display_override"]
        .as_array()
        .expect("display_override is an array");
    assert!(
        display_override.iter().any(|mode| mode == "fullscreen"),
        "the phone app must be able to go fullscreen: {display_override:?}"
    );

    let icons = manifest["icons"].as_array().expect("icons is an array");
    let has_icon = |sizes: &str, src_fragment: &str| {
        icons.iter().any(|icon| {
            icon["sizes"] == sizes
                && icon["src"]
                    .as_str()
                    .is_some_and(|src| src.contains(src_fragment))
        })
    };
    assert!(has_icon("180x180", "apple-touch-icon"), "{icons:?}");
    assert!(has_icon("192x192", ""), "{icons:?}");
    assert!(has_icon("512x512", ""), "{icons:?}");

    for icon in icons {
        let src = icon["src"].as_str().expect("icon src is a string");
        let path = client_dir().join("pwa").join(src.trim_start_matches('/'));
        let metadata = std::fs::metadata(&path)
            .unwrap_or_else(|error| panic!("manifest icon {src} missing: {error}"));
        assert!(
            metadata.len() > ICON_SIZE_MIN_BYTES,
            "manifest icon {src} still looks like a stub at {} bytes",
            metadata.len()
        );
    }
}

#[test]
fn the_service_worker_keeps_dynamic_server_data_off_the_static_cache() {
    let worker = read("pwa/sw.js");
    assert!(worker.contains("mimux-shell-"));
    let cache_version = worker
        .lines()
        .find_map(|line| {
            line.strip_prefix("const CACHE_VERSION = '")
                .and_then(|version| version.strip_suffix("';"))
        })
        .expect("the Mimux service worker must declare a cache version");
    assert!(
        !cache_version.is_empty(),
        "the Mimux service-worker cache version must not be empty"
    );
    assert_ne!(
        cache_version, "2026-07-03",
        "the Mimux service-worker cache version must be bumped"
    );
    assert!(
        worker.contains("event.request.url.includes('/ws')"),
        "the worker must never intercept the PTY socket"
    );
    assert!(
        worker.contains("event.request.mode === 'navigate'"),
        "the worker must special-case navigations to serve the offline shell"
    );
    // Dynamic server data must stay network-first so no device pins a stale
    // copy. A cache-first-for-everything worker is what broke cross-device
    // profile sync.
    assert!(
        worker.contains("isStaticAsset"),
        "the worker must split static assets from dynamic server data"
    );
}
