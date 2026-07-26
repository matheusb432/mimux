//! The PWA contract the client's committed assets must declare.
//!
//! These read source files rather than drive a browser, so they belong with the
//! crate that owns the assets and run on every `just test` instead of behind
//! the browser gate.

use std::path::{Path, PathBuf};

/// Smallest believable size for a real icon, in bytes. Anything under this is a
/// leftover stub rather than artwork.
const ICON_SIZE_MIN_BYTES: u64 = 2048;

fn client_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    let path = client_dir().join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("reading {}: {error}", path.display()))
}

/// Concatenates every committed file under `directory` with `extension`, so a
/// contract spread across sources can be asserted as a whole.
fn concatenate(directory: &Path, extension: &str) -> String {
    let mut chunks = Vec::new();
    let mut stack = vec![directory.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
                chunks.push(std::fs::read_to_string(&path).unwrap_or_default());
            }
        }
    }
    chunks.join("\n")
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
fn the_web_manifest_describes_a_standalone_phone_app() {
    let manifest: serde_json::Value =
        serde_json::from_str(&read("pwa/manifest.webmanifest")).expect("manifest is valid JSON");

    assert_eq!(manifest["name"], "sapp phone agent");
    assert_eq!(manifest["short_name"], "sapp");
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

#[test]
fn client_styles_account_for_every_safe_area_inset() {
    let styles = concatenate(&client_dir().join("styles"), "css");
    let sources = concatenate(&client_dir().join("src"), "rs");
    let all = format!("{styles}\n{sources}");
    for inset in [
        "safe-area-inset-top",
        "safe-area-inset-bottom",
        "safe-area-inset-left",
        "safe-area-inset-right",
    ] {
        assert!(
            all.contains(inset),
            "client styles must account for {inset}"
        );
    }
}

#[test]
fn the_scroll_body_shrinks_and_the_screen_clears_the_tabbar() {
    // The shared scroll body must be allowed to shrink below its content, or
    // the last row hides behind the fixed tab bar.
    let sources = concatenate(&client_dir().join("src"), "rs");
    assert!(
        sources.contains("flex-1 overflow-auto min-h-0 flex flex-col"),
        "the shrinkable scroll-body utility run must survive inline"
    );

    // `.screen` is declared more than once, so every block is scanned rather
    // than only the first.
    let tailwind = read("styles/tailwind.css");
    let clears_tabbar = tailwind
        .match_indices(".screen {")
        .filter_map(|(start, _)| {
            let rest = &tailwind[start..];
            rest.split_once('}').map(|(rule, _)| rule)
        })
        .any(|rule| {
            rule.contains("padding-bottom")
                && rule.contains("--tabbar-h")
                && rule.contains("safe-area-inset-bottom")
        });
    assert!(
        clears_tabbar,
        "the screen's last row must clear the tab bar and the home indicator"
    );
}
