//! Integration: the four /tab-profiles routes round-trip through a real
//! sapp-serve binary against a tempdir `XDG_CONFIG_HOME`, so it never touches
//! the real machine's `tab_profiles.toml`.

use std::process::{Child, Command};

mod support;

fn spawn_server(port: u16, xdg_config: &std::path::Path, xdg_state: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .env("XDG_CONFIG_HOME", xdg_config)
        .env("XDG_STATE_HOME", xdg_state)
        .spawn()
        .expect("spawn sapp-serve")
}

#[test]
fn get_returns_an_empty_default_config_when_nothing_is_stored() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();

    let body = reqwest::blocking::get(format!("http://127.0.0.1:{port}/tab-profiles"))
        .unwrap()
        .text()
        .unwrap();
    let cfg: wire::TabProfilesConfig = serde_json::from_str(&body).unwrap();
    assert_eq!(cfg, wire::TabProfilesConfig::default());
}

#[test]
fn put_replaces_the_whole_config_and_persists_it() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();

    let cfg = wire::TabProfilesConfig {
        active_profile: None,
        profiles: vec![wire::TabProfile {
            name: "work".into(),
            tabs: vec!["proj-a".into()],
        }],
    };
    let client = reqwest::blocking::Client::new();
    let resp = client
        .put(format!("http://127.0.0.1:{port}/tab-profiles"))
        .json(&cfg)
        .send()
        .unwrap();
    assert!(resp.status().is_success());

    let body = reqwest::blocking::get(format!("http://127.0.0.1:{port}/tab-profiles"))
        .unwrap()
        .text()
        .unwrap();
    let back: wire::TabProfilesConfig = serde_json::from_str(&body).unwrap();
    assert_eq!(back, cfg);
}

#[test]
fn put_rejects_an_active_profile_naming_nothing() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();

    let cfg = wire::TabProfilesConfig {
        active_profile: Some("ghost".into()),
        profiles: vec![],
    };
    let client = reqwest::blocking::Client::new();
    let resp = client
        .put(format!("http://127.0.0.1:{port}/tab-profiles"))
        .json(&cfg)
        .send()
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[test]
fn put_rejects_trailing_json_after_valid_body() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let response = reqwest::blocking::Client::new()
        .put(format!("http://127.0.0.1:{}/tab-profiles", server.port()))
        .header("content-type", "application/json")
        .body(r#"{"active_profile":null,"profiles":[]} trailing"#)
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[test]
fn set_active_then_add_tab_persists_both_steps() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();

    let client = reqwest::blocking::Client::new();
    let cfg = wire::TabProfilesConfig {
        active_profile: None,
        profiles: vec![wire::TabProfile {
            name: "work".into(),
            tabs: vec![],
        }],
    };
    client
        .put(format!("http://127.0.0.1:{port}/tab-profiles"))
        .json(&cfg)
        .send()
        .unwrap();

    let resp = client
        .post(format!("http://127.0.0.1:{port}/tab-profiles/active"))
        .json(&wire::SetActiveProfile {
            profile: "work".into(),
        })
        .send()
        .unwrap();
    assert!(resp.status().is_success());

    let resp = client
        .post(format!("http://127.0.0.1:{port}/tab-profiles/active/tabs"))
        .json(&wire::AddActiveTab {
            tab: "proj-a".into(),
        })
        .send()
        .unwrap();
    assert!(resp.status().is_success());

    let body = reqwest::blocking::get(format!("http://127.0.0.1:{port}/tab-profiles"))
        .unwrap()
        .text()
        .unwrap();
    let back: wire::TabProfilesConfig = serde_json::from_str(&body).unwrap();
    assert_eq!(back.active_profile.as_deref(), Some("work"));
    assert_eq!(back.profiles[0].tabs, vec!["proj-a"]);
}

#[test]
fn put_rejects_duplicate_profile_names_with_400() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));

    let cfg = wire::TabProfilesConfig {
        active_profile: None,
        profiles: vec![
            wire::TabProfile {
                name: "work".into(),
                tabs: vec![],
            },
            wire::TabProfile {
                name: "work".into(),
                tabs: vec![],
            },
        ],
    };
    let resp = reqwest::blocking::Client::new()
        .put(format!("http://127.0.0.1:{}/tab-profiles", server.port()))
        .json(&cfg)
        .send()
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::BAD_REQUEST);
    let body = resp.text().unwrap();
    assert!(
        body.contains("duplicate profile name: work"),
        "error body must name the duplicate; got: {body}"
    );
}

#[test]
fn post_active_rejects_an_unknown_profile_with_404() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();
    let client = reqwest::blocking::Client::new();

    let cfg = wire::TabProfilesConfig {
        active_profile: None,
        profiles: vec![wire::TabProfile {
            name: "work".into(),
            tabs: vec![],
        }],
    };
    assert!(
        client
            .put(format!("http://127.0.0.1:{port}/tab-profiles"))
            .json(&cfg)
            .send()
            .unwrap()
            .status()
            .is_success()
    );

    let resp = client
        .post(format!("http://127.0.0.1:{port}/tab-profiles/active"))
        .json(&wire::SetActiveProfile {
            profile: "ghost".into(),
        })
        .send()
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);
}

#[test]
fn add_tab_appends_once_on_duplicates() {
    let xdg_config = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, xdg_config.path(), xdg_state.path()));
    let port = server.port();
    let client = reqwest::blocking::Client::new();

    let cfg = wire::TabProfilesConfig {
        active_profile: Some("work".into()),
        profiles: vec![wire::TabProfile {
            name: "work".into(),
            tabs: vec!["a".into()],
        }],
    };
    assert!(
        client
            .put(format!("http://127.0.0.1:{port}/tab-profiles"))
            .json(&cfg)
            .send()
            .unwrap()
            .status()
            .is_success()
    );

    for _ in 0..2 {
        assert!(
            client
                .post(format!("http://127.0.0.1:{port}/tab-profiles/active/tabs"))
                .json(&wire::AddActiveTab { tab: "b".into() })
                .send()
                .unwrap()
                .status()
                .is_success()
        );
    }

    let back: wire::TabProfilesConfig = serde_json::from_str(
        &reqwest::blocking::get(format!("http://127.0.0.1:{port}/tab-profiles"))
            .unwrap()
            .text()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        back.profiles[0].tabs,
        vec!["a".to_string(), "b".to_string()]
    );
}
