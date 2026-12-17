//! The PWA contract the client's committed assets must declare.
//!
//! These read source files rather than drive a browser, so they belong with the
//! crate that owns the assets and run on every `just test` instead of behind
//! the browser gate. They are unit tests because an integration test would make
//! Cargo build the host binary, which no test runs.

use std::{collections::BTreeSet, path::PathBuf};

/// Smallest believable size for a real icon, in bytes. Anything under this is a
/// leftover stub rather than artwork.
const ICON_SIZE_MIN_BYTES: u64 = 2048;

fn client_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(relative: &str) -> String {
    let path = client_dir().join(relative);
    std::fs::read_to_string(&path).unwrap()
}

fn read_bytes(relative: &str) -> Vec<u8> {
    let path = client_dir().join(relative);
    std::fs::read(&path).unwrap()
}

fn catalog_asset_names(relative: &str) -> BTreeSet<String> {
    let catalog = read(relative);
    let mut lines = catalog.lines();
    assert!(
        lines
            .next()
            .is_some_and(|header| header.starts_with("mimux-file-icon-catalog-v1\t"))
    );
    let mut assets = BTreeSet::new();
    for line in lines {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert!(
            matches!(fields.as_slice(), ["F" | "D", _] | ["e" | "f" | "d", _, _]),
            "malformed file icon catalog line: {line}"
        );
        assets.insert(fields.last().unwrap().to_string());
    }
    assets
}

fn svg_asset_names(relative: &str) -> BTreeSet<String> {
    std::fs::read_dir(client_dir().join(relative))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "svg"))
        .map(|path| path.file_stem().unwrap().to_string_lossy().into_owned())
        .collect()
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
fn xterm_dom_bundle_is_source_owned_and_available_offline() {
    let index = read("index.html");
    for script in ["/xterm/xterm.js", "/xterm/addon-fit.js", "/kitty-images.js"] {
        assert!(
            index.contains(&format!("<script src=\"{script}\"></script>")),
            "index.html must load {script}"
        );
    }
    assert!(
        !index.contains("addon-webgl"),
        "index.html must use xterm's DOM renderer without the WebGL addon"
    );

    let worker = read("pwa/sw.js");
    for asset in [
        "/xterm/xterm.css",
        "/xterm/xterm.js",
        "/xterm/addon-fit.js",
        "/kitty-images.js",
    ] {
        assert!(
            worker.contains(&format!("'{asset}'")),
            "{asset} must be available offline"
        );
    }
    assert!(
        !worker.contains("addon-webgl"),
        "the offline shell must not cache the WebGL addon"
    );

    let provenance = read("src/views/terminal/assets/xterm/PROVENANCE.txt");
    for package_version in [
        "@xterm/xterm 6.1.0-beta.340",
        "@xterm/addon-fit 0.12.0-beta.336",
    ] {
        assert!(
            provenance.contains(package_version),
            "xterm provenance must identify {package_version}"
        );
    }
    assert!(
        !provenance.contains("addon-webgl"),
        "xterm provenance must describe only shipped packages"
    );

    let asset_dir = client_dir().join("src/views/terminal/assets/xterm");
    for (asset, size_min_bytes) in [("xterm.js", 100_000), ("addon-fit.js", 1_000)] {
        let path = asset_dir.join(asset);
        let metadata = std::fs::metadata(&path).unwrap();
        assert!(
            metadata.len() > size_min_bytes,
            "vendored xterm asset {asset} is unexpectedly small at {} bytes",
            metadata.len()
        );
    }
    assert!(
        !asset_dir.join("addon-webgl.js").exists(),
        "the WebGL addon must not be shipped"
    );
}

#[test]
fn maple_mono_assets_are_source_owned_and_available_offline() {
    let index = read("index.html");
    assert!(
        index.contains("data-trunk rel=\"css\" href=\"src/app/styles/maple-mono.css\""),
        "index.html must bundle the Maple Mono stylesheet"
    );
    assert!(
        index.contains("data-trunk rel=\"copy-dir\" href=\"src/app/assets/fonts\""),
        "index.html must bundle the source-owned font assets"
    );
    assert!(
        !index.contains("JetBrains+Mono") && !index.contains("Fira+Code"),
        "the product monospace must not depend on a remote fallback"
    );

    let font_styles = read("src/app/styles/maple-mono.css");
    assert_eq!(
        font_styles.matches("@font-face{").count(),
        3,
        "regular, medium, and bold Maple Mono faces must be embedded"
    );
    let worker = read("pwa/sw.js");
    for (asset, weight) in [
        ("maple-mono-regular.woff2", 400),
        ("maple-mono-medium.woff2", 500),
        ("maple-mono-bold.woff2", 700),
    ] {
        assert!(
            font_styles.contains(&format!("font-weight:{weight}")),
            "Maple Mono weight {weight} must be embedded"
        );
        let asset_url = format!("/fonts/{asset}");
        assert!(
            font_styles.contains(&format!("url('{asset_url}')")),
            "Maple Mono weight {weight} must load from {asset_url}"
        );
        assert!(
            worker.contains(&format!("'{asset_url}'")),
            "{asset_url} must be available offline"
        );
        let bytes = read_bytes(&format!("src/app/assets/fonts/{asset}"));
        assert!(
            bytes.starts_with(b"wOF2"),
            "{asset} must be a committed WOFF2 font"
        );
    }
    assert_eq!(
        font_styles.matches("font-family:'Maple Mono'").count(),
        3,
        "every embedded face must retain the Maple Mono family name"
    );
    assert!(
        !font_styles.contains("data:font/woff2") && !font_styles.contains("local("),
        "the webfont must load only from source-owned client assets"
    );

    let foundation = read("src/app/styles/foundation.scss");
    assert!(
        foundation.contains(r#"--font-mono: "Maple Mono", ui-monospace, monospace;"#),
        "monospace styles must prefer the embedded Maple Mono family"
    );
}

#[test]
fn inter_is_self_hosted_with_its_license_and_available_offline() {
    let index = read("index.html");
    assert!(
        !index.contains("fonts.googleapis.com") && !index.contains("fonts.gstatic.com"),
        "the interface font must not need a third-party connection"
    );

    let foundation = read("src/app/styles/foundation.scss");
    let face = foundation
        .split_once("@font-face {")
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    for declaration in [
        r#"font-family: "Inter";"#,
        "font-weight: 400 700;",
        "font-display: swap;",
        r#"src: url("/fonts/inter-latin.woff2") format("woff2");"#,
        "unicode-range: U+0000-00FF,",
    ] {
        assert!(
            face.contains(declaration),
            "the Inter face must declare {declaration}"
        );
    }
    assert!(
        foundation.contains(r#"--font-sans: "Inter", system-ui, -apple-system, sans-serif;"#),
        "interface styles must prefer the self-hosted Inter family"
    );

    let worker = read("pwa/sw.js");
    assert!(
        worker.contains("'/fonts/inter-latin.woff2'"),
        "Inter must be available offline"
    );
    assert!(read_bytes("src/app/assets/fonts/inter-latin.woff2").starts_with(b"wOF2"));
    let provenance = read("src/app/assets/fonts/PROVENANCE");
    assert!(provenance.contains("inter-latin.woff2") && provenance.contains("SHA-256"));
    assert!(
        read("src/app/assets/fonts/LICENSE-INTER").contains("SIL Open Font License, Version 1.1")
    );
}

#[test]
fn file_icons_are_source_owned_and_loaded_on_demand() {
    let index = read("index.html");
    assert!(
        index.contains("src/shared/ui/file_icon/assets")
            && index.contains("data-target-path=\"file-icons\""),
        "index.html must copy the source-owned file icon packs"
    );

    let worker = read("pwa/sw.js");
    let static_shell = worker
        .split_once("const STATIC_SHELL = [")
        .unwrap()
        .1
        .split_once("];\n")
        .unwrap()
        .0;
    assert!(
        !static_shell.contains("/file-icons/"),
        "the application shell must not eagerly cache file icons"
    );
    for cache_contract in [
        "FILE_ICON_CACHE",
        "FILE_ICON_PATH_PREFIX",
        "respondWithCachedAsset(event, FILE_ICON_CACHE)",
        "event.waitUntil(response.then",
    ] {
        assert!(
            worker.contains(cache_contract),
            "the service worker must implement {cache_contract}"
        );
    }
    let component = read("src/shared/ui/file_icon.rs");
    assert!(component.contains("loading=\"lazy\""));
    assert!(component.contains("LocalResource::new"));

    for (asset_pack, release, commit, expected_asset_count, asset_directories) in [
        (
            "catppuccin-v1.26.0",
            "v1.26.0",
            "b6915da9f6889b683a110aa747de96c2820a537d",
            442,
            &["latte", "macchiato"][..],
        ),
        (
            "material-icon-theme-v5.38.1",
            "v5.38.1",
            "448ab3977ef83b817c2c722ce7cd5034d195b39f",
            629,
            &["icons"][..],
        ),
    ] {
        let asset_pack_path = format!("src/shared/ui/file_icon/assets/{asset_pack}");
        let provenance = read(&format!("{asset_pack_path}/PROVENANCE.txt"));
        assert!(provenance.contains(&format!("Release: {release}")));
        assert!(provenance.contains(commit));
        assert!(
            client_dir()
                .join(&asset_pack_path)
                .join("LICENSE")
                .is_file()
        );

        let catalog_assets = catalog_asset_names(&format!("{asset_pack_path}/catalog.tsv"));
        assert_eq!(catalog_assets.len(), expected_asset_count);
        for asset_directory in asset_directories {
            assert_eq!(
                svg_asset_names(&format!("{asset_pack_path}/{asset_directory}")),
                catalog_assets,
                "{asset_pack}/{asset_directory} must contain exactly the reachable SVGs"
            );
        }
    }
}

#[test]
fn a_replacement_service_worker_reloads_running_clients() {
    let worker = read("pwa/sw.js");
    assert!(
        worker.contains("staleShellCaches"),
        "the worker must distinguish an update from the first installation"
    );
    assert!(
        worker.contains("self.clients.matchAll"),
        "the worker must find clients still running the replaced application shell"
    );
    assert!(
        worker.contains("client.navigate(client.url)"),
        "the worker must navigate stale clients onto the new application shell"
    );
}

#[test]
fn the_service_worker_answers_the_page_asking_it_to_cache_the_newest_shell() {
    let worker = read("pwa/sw.js");
    assert!(
        worker.contains(&format!(
            "const CACHE_NEWEST_SHELL_MESSAGE = '{}';",
            crate::shared::app_shell::CACHE_NEWEST_SHELL_MESSAGE
        )),
        "the page and the worker must name the same message"
    );
    assert!(
        worker.contains(&format!(
            "const TAKE_SHELL_FALLBACKS_MESSAGE = '{}';",
            crate::shared::app_shell::TAKE_SHELL_FALLBACKS_MESSAGE
        )),
        "the page and the worker must name the same fallbacks message"
    );
}

#[test]
fn the_service_worker_shows_declarative_push_payloads_and_opens_their_target() {
    let worker = read("pwa/sw.js");
    assert!(
        worker.contains("addEventListener('push'"),
        "the worker must show pushes on browsers without declarative support"
    );
    assert!(
        worker.contains("payload.notification"),
        "the worker must read the same declarative JSON the server sends"
    );
    assert!(
        worker.contains("showNotification(notification.title"),
        "the worker must show the notification title from the payload"
    );
    assert!(
        worker.contains("addEventListener('notificationclick'"),
        "the worker must open the notification target on click"
    );
    assert!(
        worker.contains("self.clients.openWindow(target.href)"),
        "the worker must open a window when no client is running"
    );
}

#[test]
fn the_launch_shell_uses_the_shared_vector_mark() {
    let index = read("index.html");
    for required in [
        "id=\"launch-splash\"",
        "src=\"/app-icon.svg\"",
        // Declaring the icon stops browsers probing a missing /favicon.ico on every launch.
        "rel=\"icon\" type=\"image/svg+xml\" href=\"/app-icon.svg\"",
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
fn the_web_manifest_describes_a_standalone_phone_app() {
    let manifest: serde_json::Value =
        serde_json::from_str(&read("pwa/manifest.webmanifest")).unwrap();

    assert_eq!(manifest["name"], "Mimux");
    assert_eq!(manifest["short_name"], "Mimux");
    assert_eq!(manifest["start_url"], "/");
    assert_eq!(manifest["scope"], "/");
    assert_eq!(manifest["display"], "standalone");

    let display_override = manifest["display_override"].as_array().unwrap();
    assert!(
        display_override.iter().any(|mode| mode == "fullscreen"),
        "the phone app must be able to go fullscreen: {display_override:?}"
    );

    let icons = manifest["icons"].as_array().unwrap();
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
        let src = icon["src"].as_str().unwrap();
        let path = client_dir().join("pwa").join(src.trim_start_matches('/'));
        let metadata = std::fs::metadata(&path).unwrap();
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
        .unwrap();
    assert!(
        !cache_version.is_empty(),
        "the Mimux service-worker cache version must not be empty"
    );
    assert_ne!(
        cache_version, "2026-07-03",
        "the Mimux service-worker cache version must be bumped"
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
