#![cfg(test)]

//! Drives profile endpoints through the real process and a migrated `SQLite` database.

use std::{
    path::Path,
    process::{Child, Command},
};

mod support;

fn profile_name(value: &str) -> mimux_models::ProfileName {
    mimux_models::ProfileName::try_new(value).unwrap()
}

fn project_id(value: &str) -> mimux_models::ProjectId {
    mimux_models::ProjectId::try_new(value).unwrap()
}

fn project_icon(value: &str) -> mimux_models::ProjectIcon {
    mimux_models::ProjectIcon::try_new(value).unwrap()
}

fn project_color(value: &str) -> mimux_models::ProjectColor {
    mimux_models::ProjectColor::try_new(value).unwrap()
}

fn response_project_ids(profile: &mimux_wire::ProfileDto) -> Vec<&str> {
    profile.project_ids.iter().map(AsRef::as_ref).collect()
}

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
            profile_name: self::profile_name(profile_name),
        })
        .send()
        .unwrap()
}

fn set_active(client: &reqwest::blocking::Client, port: u16, profile_name: &str) {
    let response = client
        .post(url(port, "/profiles/active"))
        .json(&mimux_wire::SetActiveProfileRequest {
            profile_name: self::profile_name(profile_name),
        })
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
}

fn add_projects(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_ids: &[&str],
) -> reqwest::blocking::Response {
    client
        .post(url(port, &format!("/profiles/{profile_name}/projects")))
        .json(&mimux_wire::AddProfileProjectsRequest {
            project_ids: project_ids.iter().map(|value| project_id(value)).collect(),
        })
        .send()
        .unwrap()
}

fn set_file_filter(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    file_filter: mimux_models::ProfileFileFilter,
) -> reqwest::blocking::Response {
    client
        .patch(url(port, &format!("/profiles/{profile_name}/file-filter")))
        .json(&mimux_wire::SetProfileFileFilterRequest { file_filter })
        .send()
        .unwrap()
}

fn set_project_appearance(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_id: &str,
    icon: &str,
    color_override: Option<&str>,
) -> reqwest::blocking::Response {
    client
        .patch(url(
            port,
            &format!("/profiles/{profile_name}/projects/{project_id}/appearance"),
        ))
        .json(&mimux_wire::SetProfileProjectAppearanceRequest {
            icon: project_icon(icon),
            color_override: color_override.map(project_color),
        })
        .send()
        .unwrap()
}

fn seed_projects(
    client: &reqwest::blocking::Client,
    port: u16,
    profile_name: &str,
    project_ids: &[&str],
) {
    assert_eq!(
        add_projects(client, port, profile_name, project_ids).status(),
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
fn post_profile_validates_during_deserialization_and_creates_typed_names() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();

    let blank = client
        .post(url(port, "/profiles"))
        .header("content-type", "application/json")
        .body(r#"{"profile_name":"   "}"#)
        .send()
        .unwrap();
    assert_eq!(blank.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);

    let created = create_profile(&client, port, "  work  ");
    assert_eq!(created.status(), reqwest::StatusCode::NO_CONTENT);
    assert_eq!(
        get_profiles(&client, port).profiles[0]
            .profile_name
            .as_str(),
        "work"
    );

    let duplicate = create_profile(&client, port, "work");
    assert_eq!(duplicate.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(
        duplicate
            .json::<mimux_wire::CreateProfileApiError>()
            .unwrap(),
        mimux_wire::CreateProfileApiError::AlreadyExists {
            profile_name: mimux_models::ProfileName::try_new("work").unwrap(),
        },
    );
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
                .all(|profile| profile.profile_name.as_str() != profile_name)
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
            profile_name: profile_name("ghost"),
        })
        .send()
        .unwrap();
    assert_eq!(unknown_active.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_profile = client.delete(url(port, "/profiles/ghost")).send().unwrap();
    assert_eq!(unknown_profile.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_tab = client
        .delete(url(port, "/profiles/work/projects/GHO"))
        .send()
        .unwrap();
    assert_eq!(unknown_tab.status(), reqwest::StatusCode::NOT_FOUND);

    let unknown_move_target = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: profile_name("work"),
            project_id: project_id("GHO"),
            position: 0,
            direction: mimux_wire::ProjectMoveDirection::Down,
            adjacent_project_id: project_id("OTHR"),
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
    seed_projects(&client, port, "work", &["PRA", "PRB"]);

    let stale = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: profile_name("work"),
            project_id: project_id("PRB"),
            position: 8,
            direction: mimux_wire::ProjectMoveDirection::Up,
            adjacent_project_id: project_id("PRA"),
        })
        .send()
        .unwrap();
    assert_eq!(stale.status(), reqwest::StatusCode::CONFLICT);

    let boundary = client
        .patch(url(port, "/profiles/projects"))
        .json(&mimux_wire::MoveProfileProjectRequest {
            profile_name: profile_name("work"),
            project_id: project_id("PRA"),
            position: 0,
            direction: mimux_wire::ProjectMoveDirection::Up,
            adjacent_project_id: project_id("PRB"),
        })
        .send()
        .unwrap();
    assert_eq!(boundary.status(), reqwest::StatusCode::CONFLICT);

    let command = mimux_wire::MoveProfileProjectRequest {
        profile_name: profile_name("work"),
        project_id: project_id("PRB"),
        position: 1,
        direction: mimux_wire::ProjectMoveDirection::Up,
        adjacent_project_id: project_id("PRA"),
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
        response_project_ids(&get_profiles(&client, port).profiles[0]),
        ["PRB", "PRA"]
    );
}

#[test]
fn percent_encoded_profile_segments_reach_the_named_rows() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::NO_CONTENT
    );
    set_active(&client, port, "work/focus");
    seed_projects(&client, port, "work%2Ffocus", &["PONE"]);

    let deleted_project = client
        .delete(url(port, "/profiles/work%2Ffocus/projects/PONE"))
        .send()
        .unwrap();
    assert_eq!(deleted_project.status(), reqwest::StatusCode::NO_CONTENT);
    assert!(
        get_profiles(&client, port).profiles[0]
            .project_ids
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

    let response = add_projects(&client, port, "work%2Ffocus", &["PRA", "PRB"]);
    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(response_project_ids(&profiles.profiles[0]), ["PRA", "PRB"]);

    let missing = add_projects(&client, port, "ghost", &["PRA"]);
    assert_eq!(missing.status(), reqwest::StatusCode::NOT_FOUND);
}

#[test]
fn patch_file_filter_updates_one_profile_idempotently_and_404s_for_an_unknown_profile() {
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

    let updated = set_file_filter(
        &client,
        port,
        "work%2Ffocus",
        mimux_models::ProfileFileFilter::AllFiles,
    );
    assert_eq!(updated.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(profiles.profiles.len(), 2);
    assert_eq!(profiles.profiles[0].profile_name.as_str(), "work/focus");
    assert_eq!(
        profiles.profiles[0].file_filter,
        mimux_models::ProfileFileFilter::AllFiles
    );
    assert_eq!(profiles.profiles[1].profile_name.as_str(), "personal");
    assert_eq!(
        profiles.profiles[1].file_filter,
        mimux_models::ProfileFileFilter::ProfileProjects
    );

    assert_eq!(
        set_file_filter(
            &client,
            port,
            "work%2Ffocus",
            mimux_models::ProfileFileFilter::AllFiles,
        )
        .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    assert_eq!(
        set_file_filter(
            &client,
            port,
            "ghost",
            mimux_models::ProfileFileFilter::AllFiles,
        )
        .status(),
        reqwest::StatusCode::NOT_FOUND
    );
}

#[test]
fn patch_file_filter_rejects_invalid_json_with_bad_request() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let path = url(server.port(), "/profiles/work/file-filter");

    let malformed = client
        .patch(&path)
        .header("content-type", "application/json")
        .body(r#"{"file_filter":"all_files""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let trailing = client
        .patch(&path)
        .header("content-type", "application/json")
        .body(r#"{"file_filter":"all_files"} trailing"#)
        .send()
        .unwrap();
    assert_eq!(trailing.status(), reqwest::StatusCode::BAD_REQUEST);

    let missing_field = client
        .patch(&path)
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .unwrap();
    assert_eq!(
        missing_field.status(),
        reqwest::StatusCode::UNPROCESSABLE_ENTITY
    );

    let wrong_type = client
        .patch(path)
        .header("content-type", "application/json")
        .body(r#"{"file_filter":"restricted"}"#)
        .send()
        .unwrap();
    assert_eq!(
        wrong_type.status(),
        reqwest::StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[test]
fn patch_project_appearance_sets_and_clears_the_override_and_validates_input() {
    let data_root = tempfile::tempdir().unwrap();
    let state_root = tempfile::tempdir().unwrap();
    let (server, client) = start_server(data_root.path(), state_root.path());
    let port = server.port();
    assert_eq!(
        create_profile(&client, port, "work/focus").status(),
        reqwest::StatusCode::NO_CONTENT
    );
    seed_projects(&client, port, "work%2Ffocus", &["PONE"]);

    let updated = set_project_appearance(
        &client,
        port,
        "work%2Ffocus",
        "PONE",
        "database",
        Some("#39a89f"),
    );
    assert_eq!(updated.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(
        profiles.profiles[0].project_appearances,
        [mimux_wire::ProjectAppearanceDto {
            project_id: project_id("PONE"),
            icon: project_icon("database"),
            color: project_color("#39a89f"),
            color_override: Some(project_color("#39a89f")),
        }]
    );

    let cleared = set_project_appearance(&client, port, "work%2Ffocus", "PONE", "database", None);
    assert_eq!(cleared.status(), reqwest::StatusCode::NO_CONTENT);
    let profiles = get_profiles(&client, port);
    assert_eq!(
        profiles.profiles[0].project_appearances,
        [mimux_wire::ProjectAppearanceDto {
            project_id: project_id("PONE"),
            icon: project_icon("database"),
            color: project_color("#f47700"),
            color_override: None,
        }]
    );

    let invalid_icon = client
        .patch(url(port, "/profiles/work%2Ffocus/projects/PONE/appearance"))
        .header("content-type", "application/json")
        .body(r##"{"icon":"not a lucide icon","color_override":"#39a89f"}"##)
        .send()
        .unwrap();
    assert_eq!(
        invalid_icon.status(),
        reqwest::StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        set_project_appearance(
            &client,
            port,
            "work%2Ffocus",
            "GHO",
            "database",
            Some("#39a89f"),
        )
        .status(),
        reqwest::StatusCode::NOT_FOUND
    );

    let malformed = client
        .patch(url(port, "/profiles/work%2Ffocus/projects/PONE/appearance"))
        .header("content-type", "application/json")
        .body(r#"{"icon":"database""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let omitted_override = client
        .patch(url(port, "/profiles/work%2Ffocus/projects/PONE/appearance"))
        .header("content-type", "application/json")
        .body(r#"{"icon":"database"}"#)
        .send()
        .unwrap();
    assert_eq!(omitted_override.status(), reqwest::StatusCode::NO_CONTENT);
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
        .body(r#"{"profile_name":"work""#)
        .send()
        .unwrap();
    assert_eq!(malformed.status(), reqwest::StatusCode::BAD_REQUEST);

    let trailing = client
        .patch(url(port, "/profiles/projects"))
        .header("content-type", "application/json")
        .body(
            r#"{"profile_name":"work","project_id":"PRB","position":1,"direction":"Up","adjacent_project_id":"PRA"} trailing"#,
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
        seed_projects(&client, port, "work", &["PRA"]);
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let profiles = get_profiles(&client, server.port());

    assert_eq!(
        profiles
            .active_profile_name
            .as_ref()
            .map(mimux_models::ProfileName::as_str),
        Some("work")
    );
    assert_eq!(profiles.profiles[0].profile_name.as_str(), "work");
    assert_eq!(response_project_ids(&profiles.profiles[0]), ["PRA"]);
}

#[test]
fn file_filter_survives_a_process_restart_against_the_same_data_root() {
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
            set_file_filter(
                &client,
                port,
                "work",
                mimux_models::ProfileFileFilter::AllFiles,
            )
            .status(),
            reqwest::StatusCode::NO_CONTENT
        );
    }

    let (server, client) = start_server(data_root.path(), state_root.path());
    let profiles = get_profiles(&client, server.port());

    assert_eq!(profiles.profiles.len(), 1);
    assert_eq!(profiles.profiles[0].profile_name.as_str(), "work");
    assert_eq!(
        profiles.profiles[0].file_filter,
        mimux_models::ProfileFileFilter::AllFiles
    );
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
