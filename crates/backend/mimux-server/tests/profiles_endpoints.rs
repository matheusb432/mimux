#![cfg(test)]

//! Drives profile endpoints through the real process and a migrated `SQLite` database.

use std::{
    path::Path,
    process::{Child, Command},
};

mod support;

fn spawn_server(port: u16, data_root: &Path, state_root: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(data_root)
        .env("XDG_DATA_HOME", data_root)
        .env("XDG_STATE_HOME", state_root)
        .spawn()
        .expect("spawn mimux-server")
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
    profile_name: &str,
) -> reqwest::blocking::Response {
    client
        .post(url(port, "/profiles"))
        .json(&mimux_wire::CreateProfileRequest {
            profile_name: profile_name.to_string(),
        })
        .send()
        .unwrap()
}

fn set_active(client: &reqwest::blocking::Client, port: u16, profile_name: &str) {
    let response = client
        .post(url(port, "/profiles/active"))
        .json(&mimux_wire::SetActiveProfileRequest {
            profile_name: profile_name.to_string(),
        })
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
}

fn add_projects(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_session_names: &[&str],
) -> reqwest::blocking::Response {
    client
        .post(url(port, &format!("/profiles/{profile_name}/projects")))
        .json(&mimux_wire::AddProfileProjectsRequest {
            project_session_names: project_session_names
                .iter()
                .map(|project_session_name| (*project_session_name).to_string())
                .collect(),
        })
        .send()
        .unwrap()
}

fn set_file_access(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    all_files_enabled: bool,
) -> reqwest::blocking::Response {
    client
        .patch(url(port, &format!("/profiles/{profile_name}/file-access")))
        .json(&mimux_wire::SetProfileFileAccessRequest { all_files_enabled })
        .send()
        .unwrap()
}

fn set_project_appearance(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_session_name: &str,
    icon: &str,
    color: &str,
) -> reqwest::blocking::Response {
    client
        .patch(url(
            port,
            &format!("/profiles/{profile_name}/projects/{project_session_name}/appearance"),
        ))
        .json(&mimux_wire::SetProfileProjectAppearanceRequest {
            icon: icon.to_string(),
            color: color.to_string(),
        })
        .send()
        .unwrap()
}

fn seed_projects(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_session_names: &[&str],
) {
    assert_eq!(
        add_projects(client, port, profile_name, project_session_names).status(),
        reqwest::StatusCode::NO_CONTENT
    );
}

fn get_profiles(client: &reqwest::blocking::Client, port: u16) -> mimux_wire::ProfilesDto {
    client
        .get(url(port, "/profiles"))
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

    let response = client.get(url(server.port(), "/profiles")).send().unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<mimux_wire::ProfilesDto>().unwrap(),
        mimux_wire::ProfilesDto::default()
    );
    assert!(data_root.path().join("mimux/mimux.db").is_file());
}

#[test]
fn post_profile_returns_400_for_blank_409_for_duplicate_and_204_for_trimmed_create() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    let blank = create_profile(&client, port, "   ");
    assert_eq!(blank.status(), reqwest::StatusCode::BAD_REQUEST);

    let created = create_profile(&client, port, "  work  ");
    assert_eq!(created.status(), reqwest::StatusCode::NO_CONTENT);
    assert_eq!(get_profiles(&client, port).profiles[0].profile_name, "work");

    let duplicate = create_profile(&client, port, "work");
    assert_eq!(duplicate.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(get_profiles(&client, port).profiles.len(), 1);
}

#[test]
fn reserved_profile_names_can_be_deleted_through_their_static_routes() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    for profile_name in ["active", "projects"] {
        assert_eq!(
            create_profile(&client, port, profile_name).status(),
            reqwest::StatusCode::NO_CONTENT
        );
    }

    for profile_name in ["active", "projects"] {
        let response = client
            .delete(url(port, &format!("/profiles/{profile_name}")))
            .send()
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
        assert!(
            get_profiles(&client, port)
                .profiles
                .iter()
                .all(|profile| profile.profile_name != profile_name)
        );
    }
}

#[test]
fn unknown_profiles_and_projects_return_404_without_mutating_rows() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work").status(),
        reqwest::StatusCode::NO_CONTENT
    );

    let unknown_active = client
        .post(url(port, "/profiles/active"))
        .json(&mimux_wire::SetActiveProfileRequest {
            profile_name: "ghost".into(),
        })
        .send()
        .unwrap();
    assert_eq!(unknown_active.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_profile = client.delete(url(port, "/profiles/ghost")).send().unwrap();
    assert_eq!(unknown_profile.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_tab = client
        .delete(url(port, "/profiles/work/projects/ghost"))
        .send()
        .unwrap();
    assert_eq!(unknown_tab.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_move_target = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: "work".into(),
            project_session_name: "ghost".into(),
            position: 0,
            direction: mimux_wire::ProjectMoveDirection::Down,
            adjacent_project_session_name: "other".into(),
        })
        .send()
        .unwrap();
    assert_eq!(unknown_move_target.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(get_profiles(&client, port).profiles.len(), 1);
}

#[test]
fn patch_move_returns_409_for_stale_and_boundary_requests_and_204_for_exact_retries() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work").status(),
        reqwest::StatusCode::NO_CONTENT
    );
    set_active(&client, port, "work");
    seed_projects(&client, port, "work", &["proj-a", "proj-b"]);

    let stale = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: "work".into(),
            project_session_name: "proj-b".into(),
            position: 8,
            direction: mimux_wire::ProjectMoveDirection::Up,
            adjacent_project_session_name: "proj-a".into(),
        })
        .send()
        .unwrap();
    assert_eq!(stale.status(), reqwest::StatusCode::CONFLICT);

    let boundary = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: "work".into(),
            project_session_name: "proj-a".into(),
            position: 0,
            direction: mimux_wire::ProjectMoveDirection::Up,
            adjacent_project_session_name: "proj-b".into(),
        })
        .send()
        .unwrap();
    assert_eq!(boundary.status(), reqwest::StatusCode::CONFLICT);

    let command = mimux_wire::MoveProfileProjectRequest {
        profile_name: "work".into(),
        project_session_name: "proj-b".into(),
        position: 1,
        direction: mimux_wire::ProjectMoveDirection::Up,
        adjacent_project_session_name: "proj-a".into(),
    };
    for _ in 0..2 {
        let response = client
            .patch(url(port, "/profiles/projects"))
            .json(&command)
            .send()
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    }
    assert_eq!(
        get_profiles(&client, port).profiles[0].project_session_names,
        ["proj-b", "proj-a"]
    );
}

#[test]
fn percent_encoded_profile_and_project_segments_reach_the_named_rows() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::NO_CONTENT
    );
    set_active(&client, port, "work/focus");
    seed_projects(&client, port, "work%2Ffocus", &["project/one"]);

    let deleted_project = client
        .delete(url(port, "/profiles/work%2Ffocus/projects/project_one"))
        .send()
        .unwrap();
    assert_eq!(deleted_project.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(
        get_profiles(&client, port).profiles[0]
            .project_session_names
            .is_empty()
    );

    let deleted_profile = client
        .delete(url(port, "/profiles/work%2Ffocus"))
        .send()
        .unwrap();
    assert_eq!(deleted_profile.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(profiles.active_profile_name, None);
    assert!(profiles.profiles.is_empty());
}

#[test]
fn post_profile_projects_appends_in_order_and_404s_for_an_unknown_profile() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::NO_CONTENT
    );

    let response = add_projects(&client, port, "work%2Ffocus", &["proj-a", "proj-b"]);
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(
        profiles.profiles[0].project_session_names,
        ["proj-a", "proj-b"]
    );

    let missing = add_projects(&client, port, "ghost", &["proj-a"]);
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
        reqwest::StatusCode::NO_CONTENT
    );
    assert_eq!(
        create_profile(&client, port, "personal").status(),
        reqwest::StatusCode::NO_CONTENT
    );

    let updated = set_file_access(&client, port, "work%2Ffocus", true);
    assert_eq!(updated.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(profiles.profiles.len(), 2);
    assert_eq!(profiles.profiles[0].profile_name, "work/focus");
    assert!(profiles.profiles[0].all_files_enabled);
    assert_eq!(profiles.profiles[1].profile_name, "personal");
    assert!(!profiles.profiles[1].all_files_enabled);

    assert_eq!(
        set_file_access(&client, port, "work%2Ffocus", true).status(),
        reqwest::StatusCode::NO_CONTENT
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
    let path = url(server.port(), "/profiles/work/file-access");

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
fn patch_project_appearance_updates_the_encoded_member_and_validates_input() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::NO_CONTENT
    );
    seed_projects(&client, port, "work%2Ffocus", &["project/one"]);

    let updated = set_project_appearance(
        &client,
        port,
        "work%2Ffocus",
        "project_one",
        "database",
        "teal",
    );
    assert_eq!(updated.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(
        profiles.profiles[0].project_appearances,
        [mimux_wire::ProjectAppearanceDto {
            project_session_name: "project_one".into(),
            icon: "database".into(),
            color: "teal".into(),
        }]
    );

    assert_eq!(
        set_project_appearance(
            &client,
            port,
            "work%2Ffocus",
            "project_one",
            "not a lucide icon",
            "teal",
        )
        .status(),
        reqwest::StatusCode::BAD_REQUEST
    );
    assert_eq!(
        set_project_appearance(&client, port, "work%2Ffocus", "ghost", "database", "teal",)
            .status(),
        reqwest::StatusCode::NOT_FOUND
    );

    let malformed = client
        .patch(url(
            port,
            "/profiles/work%2Ffocus/projects/project_one/appearance",
        ))
        .header("content-type", "application/json")
        .body(r#"{"icon":"database""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[test]
fn mutation_routes_reject_malformed_and_trailing_json_and_put_is_not_registered() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    let malformed = client
        .post(url(port, "/profiles"))
        .header("content-type", "application/json")
        .body(r#"{"name":"work""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let trailing = client
        .patch(url(port, "/profiles/projects"))
        .header("content-type", "application/json")
        .body(
            r#"{"profile":"work","project":"b","position":1,"move":"up","adjacent_project":"a"} trailing"#,
        )
        .send()
        .unwrap();
    assert_eq!(trailing.status(), reqwest::StatusCode::BAD_REQUEST);

    let put = client
        .put(url(port, "/profiles"))
        .json(&mimux_wire::ProfilesDto::default())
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
            reqwest::StatusCode::NO_CONTENT
        );
        set_active(&client, port, "work");
        seed_projects(&client, port, "work", &["proj-a"]);
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let profiles = get_profiles(&client, server.port());

    assert_eq!(profiles.active_profile_name.as_deref(), Some("work"));
    assert_eq!(profiles.profiles[0].profile_name, "work");
    assert_eq!(profiles.profiles[0].project_session_names, ["proj-a"]);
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
            reqwest::StatusCode::NO_CONTENT
        );
        assert_eq!(
            set_file_access(&client, port, "work", true).status(),
            reqwest::StatusCode::NO_CONTENT
        );
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let profiles = get_profiles(&client, server.port());

    assert_eq!(profiles.profiles.len(), 1);
    assert_eq!(profiles.profiles[0].profile_name, "work");
    assert!(profiles.profiles[0].all_files_enabled);
}

#[test]
fn unexpected_database_failure_after_startup_returns_500() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let database_path = data_root.path().join("mimux/mimux.db");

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
            sqlx::query("DROP TABLE profile_state")
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        });

    let response = client.get(url(server.port(), "/profiles")).send().unwrap();
    assert_eq!(
        response.status(),
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    );
}
