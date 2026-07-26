//! Drives tab-profile endpoints through the real process and a migrated `SQLite` database.

use std::{
    path::Path,
    process::{Child, Command},
};

mod support;

fn spawn_server(port: u16, data_root: &Path, state_root: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(data_root)
        .env("XDG_DATA_HOME", data_root)
        .env("XDG_STATE_HOME", state_root)
        .spawn()
        .expect("spawn sapp-serve")
}

fn start_server(
    data_root: &Path,
    state_root: &Path,
) -> (support::ServerProcess, reqwest::blocking::Client) {
    let server = support::spawn_on_free_port(|port| spawn_server(port, data_root, state_root));
    (server, reqwest::blocking::Client::new())
}

fn url(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn create_profile(
    client: &reqwest::blocking::Client,
    port: u16,
    name: &str,
) -> reqwest::blocking::Response {
    client
        .post(url(port, "/tab-profiles"))
        .json(&wire::CreateTabProfileRequest {
            name: name.to_string(),
        })
        .send()
        .unwrap()
}

fn set_active(client: &reqwest::blocking::Client, port: u16, profile: &str) {
    let response = client
        .post(url(port, "/tab-profiles/active"))
        .json(&wire::SetActiveTabProfileRequest {
            profile: profile.to_string(),
        })
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
}

fn add_tabs(
    client: &reqwest::blocking::Client,
    port: u16,
    profile: &str,
    tabs: &[&str],
) -> reqwest::blocking::Response {
    client
        .post(url(port, &format!("/tab-profiles/{profile}/tabs")))
        .json(&wire::AddProfileTabsRequest {
            tabs: tabs.iter().map(|tab| (*tab).to_string()).collect(),
        })
        .send()
        .unwrap()
}

fn set_file_access(
    client: &reqwest::blocking::Client,
    port: u16,
    profile: &str,
    all_files_enabled: bool,
) -> reqwest::blocking::Response {
    client
        .patch(url(port, &format!("/tab-profiles/{profile}/file-access")))
        .json(&wire::SetTabProfileFileAccessRequest { all_files_enabled })
        .send()
        .unwrap()
}

fn seed_tabs(client: &reqwest::blocking::Client, port: u16, profile: &str, tabs: &[&str]) {
    assert_eq!(
        add_tabs(client, port, profile, tabs).status(),
        reqwest::StatusCode::OK
    );
}

fn get_config(client: &reqwest::blocking::Client, port: u16) -> wire::TabProfilesDto {
    client
        .get(url(port, "/tab-profiles"))
        .send()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .unwrap()
}

#[test]
fn get_returns_200_with_an_empty_ordered_config_and_creates_the_application_database() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());

    let response = client
        .get(url(server.port(), "/tab-profiles"))
        .send()
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<wire::TabProfilesDto>().unwrap(),
        wire::TabProfilesDto::default()
    );
    assert!(
        data_root
            .path()
            .join("mimux/mimux.db")
            .is_file()
    );
}

#[test]
fn post_profile_returns_400_for_blank_409_for_duplicate_and_200_for_trimmed_create() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    let blank = create_profile(&client, port, "   ");
    assert_eq!(blank.status(), reqwest::StatusCode::BAD_REQUEST);

    let created = create_profile(&client, port, "  work  ");
    assert_eq!(created.status(), reqwest::StatusCode::OK);
    assert_eq!(
        created.json::<wire::TabProfilesDto>().unwrap().profiles[0].name,
        "work"
    );

    let duplicate = create_profile(&client, port, "work");
    assert_eq!(duplicate.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(get_config(&client, port).profiles.len(), 1);
}

#[test]
fn reserved_profile_names_can_be_deleted_through_their_static_routes() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    for profile in ["active", "tabs"] {
        assert_eq!(
            create_profile(&client, port, profile).status(),
            reqwest::StatusCode::OK
        );
    }

    for profile in ["active", "tabs"] {
        let response = client
            .delete(url(port, &format!("/tab-profiles/{profile}")))
            .send()
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert!(
            get_config(&client, port)
                .profiles
                .iter()
                .all(|row| row.name != profile)
        );
    }
}

#[test]
fn unknown_profiles_and_tabs_return_404_without_mutating_rows() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work").status(),
        reqwest::StatusCode::OK
    );

    let unknown_active = client
        .post(url(port, "/tab-profiles/active"))
        .json(&wire::SetActiveTabProfileRequest {
            profile: "ghost".into(),
        })
        .send()
        .unwrap();
    assert_eq!(unknown_active.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_profile = client
        .delete(url(port, "/tab-profiles/ghost"))
        .send()
        .unwrap();
    assert_eq!(unknown_profile.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_tab = client
        .delete(url(port, "/tab-profiles/work/tabs/ghost"))
        .send()
        .unwrap();
    assert_eq!(unknown_tab.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_move_target = client
        .patch(url(port, "/tab-profiles/tabs"))
        .json(&wire::MoveTabProfileTabRequest {
            profile: "work".into(),
            tab: "ghost".into(),
            position: 0,
            direction: wire::TabMoveDirection::Down,
            adjacent_tab: "other".into(),
        })
        .send()
        .unwrap();
    assert_eq!(unknown_move_target.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(get_config(&client, port).profiles.len(), 1);
}

#[test]
fn patch_move_returns_409_for_stale_and_boundary_requests_and_200_for_exact_retries() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work").status(),
        reqwest::StatusCode::OK
    );
    set_active(&client, port, "work");
    seed_tabs(&client, port, "work", &["proj-a", "proj-b"]);

    let stale = client
        .patch(url(port, "/tab-profiles/tabs"))
        .json(&wire::MoveTabProfileTabRequest {
            profile: "work".into(),
            tab: "proj-b".into(),
            position: 8,
            direction: wire::TabMoveDirection::Up,
            adjacent_tab: "proj-a".into(),
        })
        .send()
        .unwrap();
    assert_eq!(stale.status(), reqwest::StatusCode::CONFLICT);

    let boundary = client
        .patch(url(port, "/tab-profiles/tabs"))
        .json(&wire::MoveTabProfileTabRequest {
            profile: "work".into(),
            tab: "proj-a".into(),
            position: 0,
            direction: wire::TabMoveDirection::Up,
            adjacent_tab: "proj-b".into(),
        })
        .send()
        .unwrap();
    assert_eq!(boundary.status(), reqwest::StatusCode::CONFLICT);

    let command = wire::MoveTabProfileTabRequest {
        profile: "work".into(),
        tab: "proj-b".into(),
        position: 1,
        direction: wire::TabMoveDirection::Up,
        adjacent_tab: "proj-a".into(),
    };
    for _ in 0..2 {
        let response = client
            .patch(url(port, "/tab-profiles/tabs"))
            .json(&command)
            .send()
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.json::<wire::TabProfilesDto>().unwrap().profiles[0].tabs,
            ["proj-b", "proj-a"]
        );
    }
}

#[test]
fn percent_encoded_profile_and_canonical_tab_segments_reach_the_named_rows() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::OK
    );
    set_active(&client, port, "work/focus");
    seed_tabs(&client, port, "work%2Ffocus", &["project/one"]);

    let deleted_tab = client
        .delete(url(port, "/tab-profiles/work%2Ffocus/tabs/project_one"))
        .send()
        .unwrap();
    assert_eq!(deleted_tab.status(), reqwest::StatusCode::OK);
    assert!(
        deleted_tab.json::<wire::TabProfilesDto>().unwrap().profiles[0]
            .tabs
            .is_empty()
    );

    let deleted_profile = client
        .delete(url(port, "/tab-profiles/work%2Ffocus"))
        .send()
        .unwrap();
    assert_eq!(deleted_profile.status(), reqwest::StatusCode::OK);
    let config = deleted_profile.json::<wire::TabProfilesDto>().unwrap();
    assert_eq!(config.active_profile, None);
    assert!(config.profiles.is_empty());
}

#[test]
fn post_profile_tabs_appends_in_order_and_404s_for_an_unknown_profile() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::OK
    );

    let response = add_tabs(&client, port, "work%2Ffocus", &["proj-a", "proj-b"]);
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let config = response.json::<wire::TabProfilesDto>().unwrap();
    assert_eq!(config.profiles[0].tabs, ["proj-a", "proj-b"]);

    let missing = add_tabs(&client, port, "ghost", &["proj-a"]);
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);
}

#[test]
fn patch_file_access_updates_one_profile_idempotently_and_404s_for_an_unknown_profile() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        create_profile(&client, port, "personal").status(),
        reqwest::StatusCode::OK
    );

    let updated = set_file_access(&client, port, "work%2Ffocus", true);
    assert_eq!(updated.status(), reqwest::StatusCode::OK);
    let config = updated.json::<wire::TabProfilesDto>().unwrap();
    assert_eq!(config.profiles.len(), 2);
    assert_eq!(config.profiles[0].name, "work/focus");
    assert!(config.profiles[0].all_files_enabled);
    assert_eq!(config.profiles[1].name, "personal");
    assert!(!config.profiles[1].all_files_enabled);

    assert_eq!(
        set_file_access(&client, port, "work%2Ffocus", true).status(),
        reqwest::StatusCode::OK
    );
    assert_eq!(
        set_file_access(&client, port, "ghost", true).status(),
        reqwest::StatusCode::NOT_FOUND
    );
}

#[test]
fn patch_file_access_rejects_invalid_json_with_bad_request() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let path = url(server.port(), "/tab-profiles/work/file-access");

    let malformed = client
        .patch(&path)
        .header("content-type", "application/json")
        .body(r#"{"all_files_enabled":true"#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let trailing = client
        .patch(&path)
        .header("content-type", "application/json")
        .body(r#"{"all_files_enabled":true} trailing"#)
        .send()
        .unwrap();
    assert_eq!(trailing.status(), reqwest::StatusCode::BAD_REQUEST);

    let missing_field = client
        .patch(&path)
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .unwrap();
    assert_eq!(missing_field.status(), reqwest::StatusCode::BAD_REQUEST);

    let wrong_type = client
        .patch(path)
        .header("content-type", "application/json")
        .body(r#"{"all_files_enabled":"true"}"#)
        .send()
        .unwrap();
    assert_eq!(wrong_type.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[test]
fn mutation_routes_reject_malformed_and_trailing_json_and_put_is_not_registered() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    let malformed = client
        .post(url(port, "/tab-profiles"))
        .header("content-type", "application/json")
        .body(r#"{"name":"work""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let trailing = client
        .patch(url(port, "/tab-profiles/tabs"))
        .header("content-type", "application/json")
        .body(
            r#"{"profile":"work","tab":"b","position":1,"move":"up","adjacent_tab":"a"} trailing"#,
        )
        .send()
        .unwrap();
    assert_eq!(trailing.status(), reqwest::StatusCode::BAD_REQUEST);

    let put = client
        .put(url(port, "/tab-profiles"))
        .json(&wire::TabProfilesDto::default())
        .send()
        .unwrap();
    assert_eq!(put.status(), reqwest::StatusCode::METHOD_NOT_ALLOWED);
}

#[test]
fn rows_survive_a_process_restart_against_the_same_data_root() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();

    {
        let (server, client) = start_server(data_root.path(), state_root.path());
        let port = server.port();
        assert_eq!(
            create_profile(&client, port, "work").status(),
            reqwest::StatusCode::OK
        );
        set_active(&client, port, "work");
        seed_tabs(&client, port, "work", &["proj-a"]);
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let config = get_config(&client, server.port());

    assert_eq!(config.active_profile.as_deref(), Some("work"));
    assert_eq!(config.profiles[0].name, "work");
    assert_eq!(config.profiles[0].tabs, ["proj-a"]);
}

#[test]
fn file_access_survives_a_process_restart_against_the_same_data_root() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();

    {
        let (server, client) = start_server(data_root.path(), state_root.path());
        let port = server.port();
        assert_eq!(
            create_profile(&client, port, "work").status(),
            reqwest::StatusCode::OK
        );
        assert_eq!(
            set_file_access(&client, port, "work", true).status(),
            reqwest::StatusCode::OK
        );
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let config = get_config(&client, server.port());

    assert_eq!(config.profiles.len(), 1);
    assert_eq!(config.profiles[0].name, "work");
    assert!(config.profiles[0].all_files_enabled);
}

#[test]
fn unexpected_database_failure_after_startup_returns_500() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let database_path = data_root
        .path()
        .join("mimux/mimux.db");

    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let pool = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&database_path))
                .await
                .unwrap();
            sqlx::query("DROP TABLE tab_profile_state")
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        });

    let response = client
        .get(url(server.port(), "/tab-profiles"))
        .send()
        .unwrap();
    assert_eq!(
        response.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    );
}
