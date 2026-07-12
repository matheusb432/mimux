//! Integration: /fs/list and /fs/read (Files tab) against a temp HOME tree.
//! The default listing root is the child's $HOME, so each test injects a
//! hermetic temp home into the spawned server.

use std::{
    path::Path,
    process::{Child, Command},
};

mod support;

mod common {
    use super::*;

    /// Spawn sapp-serve on `port` with stub tools and `home` as the child's $HOME.
    pub fn spawn_server(port: u16, home: &Path) -> Child {
        Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--zellij",
                "/bin/true",
                "--loom",
                "/bin/true",
            ])
            .env("HOME", home)
            .current_dir(home)
            .spawn()
            .expect("spawn sapp-serve")
    }

    /// Spawn a server over `home`, wait for bind, GET `path`, return the triple.
    pub fn get(home: &Path, path: &str) -> (u16, String, String) {
        let server = super::support::spawn_on_free_port(|port| spawn_server(port, home));
        super::support::http_get(server.port(), path)
    }
}

/// Build a home tree: dirs `alpha/`, `zeta/`; files `Apple.txt`, `beta.md`.
fn seeded_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(home.path().join("zeta")).unwrap();
    std::fs::create_dir(home.path().join("alpha")).unwrap();
    std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
    std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
    home
}

#[test]
fn fs_list_defaults_to_home_dirs_first_case_insensitive() {
    let home = seeded_home();
    let (status, _, body) = common::get(home.path(), "/fs/list");
    assert_eq!(status, 200, "got {body}");
    let listing: serde_json::Value = serde_json::from_str(&body).unwrap();
    let names: Vec<&str> = listing["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["alpha", "zeta", "Apple.txt", "beta.md"]);
    assert_eq!(listing["entries"][0]["kind"], "dir");
    assert_eq!(listing["entries"][2]["kind"], "file");
    assert!(listing["entries"][2]["size"].is_u64());
}

#[test]
fn fs_list_explicit_path_reports_canonical_path_and_parent() {
    let home = seeded_home();
    let canonical = home.path().canonicalize().unwrap();
    let sub = canonical.join("alpha");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/list?path={}", sub.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    let listing: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(listing["path"], sub.to_str().unwrap());
    assert_eq!(listing["parent"], canonical.to_str().unwrap());
}

#[test]
fn fs_list_rejects_relative_path_with_400() {
    let home = seeded_home();
    let (status, _, body) = common::get(home.path(), "/fs/list?path=alpha");
    assert_eq!(status, 400, "got {body}");
    let err: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains("absolute"),
        "got {body}"
    );
    assert_eq!(err["path"], "alpha");
}

#[test]
fn fs_list_missing_dir_is_404_and_file_is_400() {
    let home = seeded_home();
    let missing = home.path().join("nope");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/list?path={}", missing.to_str().unwrap()),
    );
    assert_eq!(status, 404, "got {body}");

    let file = home.path().join("Apple.txt");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/list?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 400, "got {body}");
    let err: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains("not a directory"),
        "got {body}"
    );
}

#[test]
fn fs_read_returns_text_with_mime_and_errors_on_dir() {
    let home = seeded_home();
    let file = home.path().join("beta.md");
    let (status, ctype, body) = common::get(
        home.path(),
        &format!("/fs/read?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    assert!(ctype.starts_with("text/"), "got content-type {ctype}");
    assert_eq!(body, "# beta\n");

    let dir = home.path().join("alpha");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/read?path={}", dir.to_str().unwrap()),
    );
    assert_eq!(status, 400, "got {body}");
    let err: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains("not a file"),
        "got {body}"
    );
}

#[test]
fn fs_read_extensionless_utf8_falls_back_to_text_plain() {
    let home = seeded_home();
    std::fs::write(home.path().join("Makefile"), "all:\n\techo hi\n").unwrap();
    let file = home.path().join("Makefile");
    let (status, ctype, body) = common::get(
        home.path(),
        &format!("/fs/read?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    assert!(ctype.starts_with("text/plain"), "got content-type {ctype}");
}

#[test]
fn fs_read_caps_oversized_files_with_413() {
    let home = seeded_home();
    let big = home.path().join("big.txt");
    std::fs::write(&big, vec![b'x'; 2 * 1024 * 1024 + 1]).unwrap();
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/read?path={}", big.to_str().unwrap()),
    );
    assert_eq!(status, 413, "got {body}");
    let err: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains("too large"),
        "got {body}"
    );
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_uses_zstd_when_accepted() {
    let home = seeded_home();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, home.path()));
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .header("Accept-Encoding", "zstd")
        .send()
        .expect("GET compressed index");
    assert_eq!(response.headers()["content-encoding"], "zstd");
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_rejects_zero_quality_zstd() {
    let home = seeded_home();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, home.path()));
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .header("Accept-Encoding", "zstd;q=0")
        .send()
        .expect("GET uncompressed index");
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_explicit_zero_zstd_overrides_wildcard() {
    let home = seeded_home();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, home.path()));
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .header("Accept-Encoding", "*;q=1, zstd;q=0")
        .send()
        .expect("GET identity index");
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_rejects_out_of_range_zstd_quality() {
    let home = seeded_home();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, home.path()));
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .header("Accept-Encoding", "zstd;q=2")
        .send()
        .expect("GET identity index");
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_without_accept_encoding_is_uncompressed() {
    let home = seeded_home();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, home.path()));
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .send()
        .expect("GET uncompressed index");
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}
