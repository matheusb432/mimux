#![cfg(test)]

//! Drives file endpoints through a real server with an isolated `HOME` tree.

use std::{
    fs::File,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command},
};

mod support;

use mimux_wire::{FileListingV1Dto, FileListingV2Dto};

fn profile_name(value: &str) -> mimux_models::ProfileName {
    mimux_models::ProfileName::try_new(value).unwrap()
}

fn project_id(value: &str) -> mimux_models::ProjectId {
    mimux_models::ProjectId::try_new(value).unwrap()
}

mod common {
    use super::*;

    pub fn spawn_server(port: u16, home: &Path, workspace: &Path) -> Child {
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .env("HOME", home)
            .env("XDG_DATA_HOME", workspace.join("xdg-data"))
            .env("XDG_STATE_HOME", workspace.join("xdg-state"))
            .current_dir(workspace)
            .spawn()
            .expect("spawn mimux-server")
    }

    pub fn get(home: &Path, path: &str) -> (u16, String, String) {
        let workspace = tempfile::tempdir().expect("temporary server workspace");
        let server =
            super::support::spawn_on_free_port(|port| spawn_server(port, home, workspace.path()));
        let client = reqwest::blocking::Client::new();
        let url = |path: &str| format!("http://127.0.0.1:{}{path}", server.port());
        assert_eq!(
            client
                .post(url("/profiles"))
                .json(&mimux_wire::CreateProfileRequest {
                    profile_name: profile_name("files"),
                })
                .send()
                .unwrap()
                .status(),
            reqwest::StatusCode::NO_CONTENT
        );
        assert_eq!(
            client
                .post(url("/profiles/active"))
                .json(&mimux_wire::SetActiveProfileRequest {
                    profile_name: profile_name("files"),
                })
                .send()
                .unwrap()
                .status(),
            reqwest::StatusCode::NO_CONTENT
        );
        assert_eq!(
            client
                .patch(url("/profiles/files/file-access"))
                .json(&mimux_wire::SetProfileFileAccessRequest {
                    all_files_enabled: true,
                })
                .send()
                .unwrap()
                .status(),
            reqwest::StatusCode::NO_CONTENT
        );

        super::support::http_get(server.port(), path)
    }
}

fn seeded_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(home.path().join("zeta")).unwrap();
    std::fs::create_dir(home.path().join("alpha")).unwrap();
    std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
    std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
    home
}

fn stub_loom(projects: &[(&Path, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary loom fixture");
    let executable = directory.path().join("loom");
    let records = projects
        .iter()
        .map(|(path, id)| {
            serde_json::json!({
                "id": id,
                "title": path.file_name().and_then(|name| name.to_str()).unwrap(),
                "mux_session_name": id.to_ascii_lowercase(),
                "source": {"kind": "directory", "value": path},
                "is_paused": false,
                "color": null
            })
        })
        .collect::<Vec<_>>();
    std::fs::write(
        executable.with_extension("projects"),
        serde_json::to_vec(&records).expect("serialize Loom project rows"),
    )
    .expect("write Loom project rows");
    std::fs::write(
        &executable,
        "#!/bin/sh\n[ \"$*\" = \"project list --json\" ] || exit 64\ncat \"${0}.projects\"\n",
    )
    .expect("write loom fixture");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
        .expect("make loom fixture executable");
    directory
}

fn stub_failing_loom() -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary loom fixture");
    let executable = directory.path().join("loom");
    std::fs::write(&executable, "#!/bin/sh\nexit 7\n").expect("write failing loom fixture");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
        .expect("make failing loom fixture executable");
    directory
}

fn spawn_profile_server(port: u16, home: &Path, workspace: &Path, loom: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--loom",
            loom.to_str().expect("UTF-8 loom fixture path"),
        ])
        .env("HOME", home)
        .env("XDG_DATA_HOME", workspace.join("xdg-data"))
        .env("XDG_STATE_HOME", workspace.join("xdg-state"))
        .current_dir(workspace)
        .spawn()
        .expect("spawn profile-scoped mimux-server")
}

fn endpoint_url(port: u16, path: &str) -> String {
    format!("http://127.0.0.1:{port}{path}")
}

fn create_active_profile(client: &reqwest::blocking::Client, port: u16, project_ids: &[&str]) {
    assert_eq!(
        client
            .post(endpoint_url(port, "/profiles"))
            .json(&mimux_wire::CreateProfileRequest {
                profile_name: profile_name("files"),
            })
            .send()
            .unwrap()
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    assert_eq!(
        client
            .post(endpoint_url(port, "/profiles/files/projects"))
            .json(&mimux_wire::AddProfileProjectsRequest {
                project_ids: project_ids.iter().map(|value| project_id(value)).collect(),
            })
            .send()
            .unwrap()
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
    assert_eq!(
        client
            .post(endpoint_url(port, "/profiles/active"))
            .json(&mimux_wire::SetActiveProfileRequest {
                profile_name: profile_name("files"),
            })
            .send()
            .unwrap()
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
}

fn set_all_files(client: &reqwest::blocking::Client, port: u16) {
    assert_eq!(
        client
            .patch(endpoint_url(port, "/profiles/files/file-access",))
            .json(&mimux_wire::SetProfileFileAccessRequest {
                all_files_enabled: true,
            })
            .send()
            .unwrap()
            .status(),
        reqwest::StatusCode::NO_CONTENT
    );
}

fn get_path(
    client: &reqwest::blocking::Client,
    port: u16,
    endpoint: &str,
    path: &Path,
) -> reqwest::blocking::Response {
    client
        .get(endpoint_url(
            port,
            &format!("{endpoint}?path={}", path.display()),
        ))
        .send()
        .expect("GET file endpoint")
}

fn assert_api_version_v2(response: &reqwest::blocking::Response) {
    assert_eq!(
        response
            .headers()
            .get("x-mimux-files-api-version")
            .and_then(|value| value.to_str().ok()),
        Some("2")
    );
}

fn assert_v2_ok(response: &reqwest::blocking::Response) {
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_api_version_v2(response);
}

struct ProfileScopeFixture {
    server: support::ServerProcess,
    client: reqwest::blocking::Client,
    home: tempfile::TempDir,
    _projects: tempfile::TempDir,
    _loom: tempfile::TempDir,
    _workspace: tempfile::TempDir,
    work: PathBuf,
    personal: PathBuf,
    archived: PathBuf,
    work_prefix_collision: PathBuf,
    work_file: PathBuf,
    archived_file: PathBuf,
    work_prefix_collision_file: PathBuf,
    outside_file: PathBuf,
    escape_directory: PathBuf,
    escape_file: PathBuf,
}

fn profile_scope_fixture() -> ProfileScopeFixture {
    let home = seeded_home();
    let projects = tempfile::tempdir().unwrap();
    let work = projects.path().join("work");
    let personal = projects.path().join("personal");
    let archived = projects.path().join("archived");
    let work_prefix_collision = projects.path().join("work-private");
    std::fs::create_dir(&work).unwrap();
    std::fs::create_dir(&personal).unwrap();
    std::fs::create_dir(&archived).unwrap();
    std::fs::create_dir(&work_prefix_collision).unwrap();
    let work_file = work.join("inside.txt");
    let archived_file = archived.join("hidden.txt");
    let work_prefix_collision_file = work_prefix_collision.join("private.txt");
    std::fs::write(&work_file, "inside").unwrap();
    std::fs::write(&archived_file, "hidden").unwrap();
    std::fs::write(&work_prefix_collision_file, "private").unwrap();
    let outside_file = home.path().join("Apple.txt");
    let escape_directory = work.join("escape-dir");
    let escape_file = work.join("escape-file");
    symlink(home.path(), &escape_directory).unwrap();
    symlink(&outside_file, &escape_file).unwrap();

    let loom = stub_loom(&[(&work, "WORK"), (&personal, "PERS"), (&archived, "ARCH")]);
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_profile_server(
            port,
            home.path(),
            workspace.path(),
            &loom.path().join("loom"),
        )
    });
    let client = reqwest::blocking::Client::new();

    ProfileScopeFixture {
        server,
        client,
        home,
        _projects: projects,
        _loom: loom,
        _workspace: workspace,
        work,
        personal,
        archived,
        work_prefix_collision,
        work_file,
        archived_file,
        work_prefix_collision_file,
        outside_file,
        escape_directory,
        escape_file,
    }
}

#[test]
fn profile_scope_lists_only_active_project_roots_and_denies_other_paths() {
    let ProfileScopeFixture {
        server,
        client,
        home,
        _projects,
        _loom,
        _workspace,
        work,
        personal,
        archived,
        work_prefix_collision,
        work_file,
        archived_file,
        work_prefix_collision_file,
        outside_file,
        escape_directory,
        escape_file,
    } = profile_scope_fixture();
    create_active_profile(&client, server.port(), &["PERS", "WORK"]);

    let response = client
        .get(endpoint_url(server.port(), "/fs/v2/list"))
        .send()
        .unwrap();
    assert_v2_ok(&response);
    let listing = response.json::<FileListingV2Dto>().unwrap();
    let FileListingV2Dto::ProfileRoot { roots } = &listing else {
        panic!("expected profile root listing");
    };
    let personal = personal.canonicalize().unwrap();
    assert!(
        roots.iter().all(|root| root.label != "archived"),
        "inactive Loom project appeared in profile roots"
    );
    assert_eq!(
        listing,
        FileListingV2Dto::ProfileRoot {
            roots: vec![
                mimux_wire::FileAccessRootDto {
                    label: "personal".into(),
                    path: personal.to_string_lossy().into_owned(),
                    project_session_name: Some("pers".into()),
                },
                mimux_wire::FileAccessRootDto {
                    label: "work".into(),
                    path: work.canonicalize().unwrap().to_string_lossy().into_owned(),
                    project_session_name: Some("work".into()),
                },
            ],
        }
    );

    assert_eq!(
        get_path(&client, server.port(), "/fs/v2/list", &work).status(),
        reqwest::StatusCode::OK
    );
    let response = get_path(&client, server.port(), "/fs/v2/read", &work_file);
    assert_v2_ok(&response);
    assert_eq!(
        get_path(&client, server.port(), "/fs/v2/list", &archived).status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(&client, server.port(), "/fs/v2/read", &archived_file).status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(
            &client,
            server.port(),
            "/fs/v2/list",
            &work_prefix_collision,
        )
        .status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(
            &client,
            server.port(),
            "/fs/v2/read",
            &work_prefix_collision_file,
        )
        .status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(&client, server.port(), "/fs/v2/list", home.path()).status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(&client, server.port(), "/fs/v2/list", &escape_directory,).status(),
        reqwest::StatusCode::FORBIDDEN
    );
    for denied in [&outside_file, &escape_directory, &escape_file] {
        assert_eq!(
            get_path(&client, server.port(), "/fs/v2/read", denied).status(),
            reqwest::StatusCode::FORBIDDEN
        );
    }
}

#[test]
fn legacy_listing_keeps_v1_shape_without_broadening_restricted_access() {
    let fixture = profile_scope_fixture();
    let port = fixture.server.port();
    create_active_profile(&fixture.client, port, &["work"]);

    let response = fixture
        .client
        .get(endpoint_url(port, "/fs/list"))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let listing = response.json::<FileListingV1Dto>().unwrap();
    assert_eq!(
        listing,
        FileListingV1Dto {
            path: "/".into(),
            parent: None,
            entries: Vec::new(),
        }
    );

    let response = get_path(&fixture.client, port, "/fs/list", &fixture.work);
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let listing = response.json::<FileListingV1Dto>().unwrap();
    assert_eq!(
        listing.path,
        fixture
            .work
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert_eq!(listing.parent, None);

    assert_eq!(
        get_path(&fixture.client, port, "/fs/list", fixture.home.path()).status(),
        reqwest::StatusCode::FORBIDDEN
    );
    assert_eq!(
        get_path(&fixture.client, port, "/fs/read", &fixture.outside_file,).status(),
        reqwest::StatusCode::FORBIDDEN
    );
}

#[test]
fn v2_compatibility_route_identifies_the_file_protocol() {
    let fixture = profile_scope_fixture();

    let response = fixture
        .client
        .get(endpoint_url(fixture.server.port(), "/fs/v2/compatibility"))
        .send()
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NO_CONTENT);
    assert_api_version_v2(&response);
    assert_eq!(response.text().unwrap(), "");
}

#[test]
fn all_files_override_restores_home_listing_and_outside_reads() {
    let fixture = profile_scope_fixture();
    let port = fixture.server.port();
    create_active_profile(&fixture.client, port, &["PERS", "WORK"]);
    set_all_files(&fixture.client, port);

    let response = fixture
        .client
        .get(endpoint_url(port, "/fs/v2/list"))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(matches!(
        response.json::<FileListingV2Dto>().unwrap(),
        FileListingV2Dto::Directory { .. }
    ));
    assert_eq!(
        get_path(&fixture.client, port, "/fs/v2/read", &fixture.outside_file,).status(),
        reqwest::StatusCode::OK
    );
}

#[test]
fn profile_scope_reports_project_source_failure_as_service_unavailable() {
    let home = seeded_home();
    let loom = stub_failing_loom();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_profile_server(
            port,
            home.path(),
            workspace.path(),
            &loom.path().join("loom"),
        )
    });
    let client = reqwest::blocking::Client::new();
    create_active_profile(&client, server.port(), &["work"]);

    let response = client
        .get(endpoint_url(server.port(), "/fs/v2/list"))
        .send()
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        get_path(
            &client,
            server.port(),
            "/fs/v2/read",
            &home.path().join("Apple.txt"),
        )
        .status(),
        reqwest::StatusCode::SERVICE_UNAVAILABLE
    );
}

#[test]
fn profile_without_projects_returns_empty_roots_and_denies_reads_when_loom_is_unavailable() {
    let home = seeded_home();
    let loom = stub_failing_loom();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_profile_server(
            port,
            home.path(),
            workspace.path(),
            &loom.path().join("loom"),
        )
    });
    let client = reqwest::blocking::Client::new();
    create_active_profile(&client, server.port(), &[]);

    let response = client
        .get(endpoint_url(server.port(), "/fs/v2/list"))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<FileListingV2Dto>().unwrap(),
        FileListingV2Dto::ProfileRoot { roots: Vec::new() }
    );
    assert_eq!(
        get_path(
            &client,
            server.port(),
            "/fs/v2/read",
            &home.path().join("Apple.txt"),
        )
        .status(),
        reqwest::StatusCode::FORBIDDEN
    );
}

#[test]
fn fs_list_defaults_to_home_dirs_first_case_insensitive() {
    let home = seeded_home();
    let (status, _, body) = common::get(home.path(), "/fs/v2/list");
    assert_eq!(status, 200, "got {body}");
    let listing: FileListingV2Dto = serde_json::from_str(&body).unwrap();
    let FileListingV2Dto::Directory { entries, .. } = listing else {
        panic!("expected directory listing");
    };
    let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["alpha", "zeta", "Apple.txt", "beta.md"]);
    assert_eq!(entries[0].kind, mimux_wire::FileEntryKindDto::Dir);
    assert_eq!(entries[2].kind, mimux_wire::FileEntryKindDto::File);
    assert!(entries[2].size.is_some());
}

#[test]
fn fs_list_explicit_path_reports_canonical_path_and_parent() {
    let home = seeded_home();
    let canonical = home.path().canonicalize().unwrap();
    let sub = canonical.join("alpha");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/v2/list?path={}", sub.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    let listing: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(listing["path"], sub.to_str().unwrap());
    assert_eq!(listing["parent"], canonical.to_str().unwrap());
}

#[test]
fn fs_list_rejects_relative_path_with_400() {
    let home = seeded_home();
    let (status, _, body) = common::get(home.path(), "/fs/v2/list?path=alpha");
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
        &format!("/fs/v2/list?path={}", missing.to_str().unwrap()),
    );
    assert_eq!(status, 404, "got {body}");

    let file = home.path().join("Apple.txt");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/v2/list?path={}", file.to_str().unwrap()),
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
        &format!("/fs/v2/read?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    assert!(ctype.starts_with("text/"), "got content-type {ctype}");
    assert_eq!(body, "# beta\n");

    let dir = home.path().join("alpha");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/v2/read?path={}", dir.to_str().unwrap()),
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
        &format!("/fs/v2/read?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 200, "got {body}");
    assert!(ctype.starts_with("text/plain"), "got content-type {ctype}");
}

#[test]
fn fs_read_caps_oversized_files_with_413() {
    let home = seeded_home();
    let big = home.path().join("big.txt");
    File::create(&big).unwrap().set_len(104_857_601).unwrap();
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/v2/read?path={}", big.to_str().unwrap()),
    );
    assert_eq!(status, 413, "got {body}");
    let err: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        err["error"].as_str().unwrap().contains("too large"),
        "got {body}"
    );
    assert!(
        err["error"]
            .as_str()
            .unwrap()
            .contains("viewer cap is 104857600"),
        "got {body}"
    );
}

#[cfg(not(debug_assertions))]
#[test]
fn static_index_uses_zstd_when_accepted() {
    let home = seeded_home();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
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
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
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
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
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
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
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
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
    let response = reqwest::blocking::Client::new()
        .get(format!("http://127.0.0.1:{}/", server.port()))
        .send()
        .expect("GET uncompressed index");
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.headers()["vary"], "Accept-Encoding");
}
