#![cfg(test)]

//! Drives file endpoints through a real server with an isolated `HOME` tree.

use std::{
    fs::File,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Child, Command},
};

mod support;

use mimux_wire::{
    FileListingDto, ListFilesApiError, ReadFileApiError, UploadFileApiError,
    UploadFileConstraintsDto, UploadedFileDto,
};

const MULTIPART_BOUNDARY: &str = "mimux-file-upload-test-boundary";

fn profile_name(value: &str) -> mimux_models::ProfileName {
    mimux_models::ProfileName::try_new(value).unwrap()
}

fn project_id(value: &str) -> mimux_models::ProjectId {
    mimux_models::ProjectId::try_new(value).unwrap()
}

fn project_name(value: &str) -> mimux_models::ProjectName {
    mimux_models::ProjectName::try_new(value).unwrap()
}

fn project_mux_session_name(value: &str) -> mimux_models::ProjectMuxSessionName {
    mimux_models::ProjectMuxSessionName::try_new(value).unwrap()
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
                .patch(url("/profiles/files/file-filter"))
                .json(&mimux_wire::SetProfileFileFilterRequest {
                    file_filter: mimux_models::ProfileFileFilter::AllFiles,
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

fn stub_loom(home: &Path, projects: &[(&Path, &str)]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("temporary loom fixture");
    let executable = directory.path().join("loom");
    let records = projects
        .iter()
        .map(|(path, id)| {
            let relative = path
                .strip_prefix(home)
                .expect("fixture project belongs to HOME");
            serde_json::json!({
                "id": id,
                "title": path.file_name().and_then(|name| name.to_str()).unwrap(),
                "mux_session_name": id.to_ascii_lowercase(),
                "source": {"kind": "directory", "value": format!("~/{}", relative.display())},
                "git_remote": null,
                "is_paused": false,
                "affiliation": "personal",
                "color": null,
                "groups": []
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

fn set_all_files_filter(client: &reqwest::blocking::Client, port: u16) {
    assert_eq!(
        client
            .patch(endpoint_url(port, "/profiles/files/file-filter",))
            .json(&mimux_wire::SetProfileFileFilterRequest {
                file_filter: mimux_models::ProfileFileFilter::AllFiles,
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

fn assert_ok(response: &reqwest::blocking::Response) {
    assert_eq!(response.status(), reqwest::StatusCode::OK);
}

fn post_upload(
    client: &reqwest::blocking::Client,
    port: u16,
    directory: &Path,
    file_name: &str,
    bytes: &[u8],
) -> reqwest::blocking::Response {
    let directory = directory.to_string_lossy().into_owned();
    let mut url = reqwest::Url::parse(&endpoint_url(port, "/fs/upload")).unwrap();
    url.query_pairs_mut().append_pair("path", &directory);
    client
        .post(url)
        .header(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}"),
        )
        .body(multipart_body(file_name, bytes))
        .send()
        .expect("POST file upload")
}

fn multipart_body(file_name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = format!(
        "--{MULTIPART_BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(format!("\r\n--{MULTIPART_BOUNDARY}--\r\n").as_bytes());
    body
}

struct ProfileScopeFixture {
    server: support::ServerProcess,
    client: reqwest::blocking::Client,
    home: tempfile::TempDir,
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
    let projects = home.path().join("projects");
    let work = projects.join("work");
    let personal = projects.join("personal");
    let archived = projects.join("archived");
    let work_prefix_collision = projects.join("work-private");
    std::fs::create_dir(&projects).unwrap();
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

    let loom = stub_loom(
        home.path(),
        &[
            (work.as_path(), "WORK"),
            (personal.as_path(), "PERS"),
            (archived.as_path(), "ARCH"),
        ],
    );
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
fn profile_filter_sets_initial_roots_without_blocking_explicit_paths() {
    let ProfileScopeFixture {
        server,
        client,
        home,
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
        .get(endpoint_url(server.port(), "/fs/list"))
        .send()
        .unwrap();
    assert_ok(&response);
    let listing = response.json::<FileListingDto>().unwrap();
    let FileListingDto::ProfileFilter { roots } = &listing else {
        panic!("expected profile-filter listing");
    };
    let personal = personal.canonicalize().unwrap();
    assert!(
        roots
            .iter()
            .all(|root| root.project_name.as_ref() != "archived"),
        "inactive Loom project appeared in profile-filter roots"
    );
    assert_eq!(
        listing,
        FileListingDto::ProfileFilter {
            roots: vec![
                mimux_wire::ProfileFileFilterRootDto {
                    project_name: project_name("personal"),
                    path: personal.to_string_lossy().into_owned(),
                    project_mux_session_name: project_mux_session_name("pers"),
                },
                mimux_wire::ProfileFileFilterRootDto {
                    project_name: project_name("work"),
                    path: work.canonicalize().unwrap().to_string_lossy().into_owned(),
                    project_mux_session_name: project_mux_session_name("work"),
                },
            ],
        }
    );

    let response = get_path(&client, server.port(), "/fs/list", &work);
    assert_ok(&response);
    let listing = response.json::<FileListingDto>().unwrap();
    assert!(matches!(
        listing,
        FileListingDto::Directory {
            parent: None,
            filter_root: Some(mimux_wire::ProfileFileFilterRootDto { project_name, .. }),
            ..
        } if project_name.as_ref() == "work"
    ));
    let response = get_path(&client, server.port(), "/fs/read", &work_file);
    assert_ok(&response);
    for directory in [
        &archived,
        &work_prefix_collision,
        home.path(),
        &escape_directory,
    ] {
        let response = get_path(&client, server.port(), "/fs/list", directory);
        assert_ok(&response);
    }
    for file in [
        &archived_file,
        &work_prefix_collision_file,
        &outside_file,
        &escape_file,
    ] {
        let response = get_path(&client, server.port(), "/fs/read", file);
        assert_ok(&response);
    }
}

#[test]
fn upload_accepts_allowed_files_and_opaque_archives_despite_the_active_profile_filter() {
    let home = tempfile::tempdir().unwrap();
    let destination = home.path().join("uploads");
    std::fs::create_dir(&destination).unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
    let client = reqwest::blocking::Client::new();
    create_active_profile(&client, server.port(), &[]);

    for (file_name, bytes) in [
        ("main.RS", b"fn main() {}".as_slice()),
        ("bundle.zip", b"opaque zip bytes".as_slice()),
        ("bundle.tar", b"opaque tar bytes".as_slice()),
        ("bundle.gzip", b"opaque gzip bytes".as_slice()),
    ] {
        let response = post_upload(&client, server.port(), &destination, file_name, bytes);

        assert_eq!(response.status(), reqwest::StatusCode::CREATED);
        assert_eq!(
            response.json::<UploadedFileDto>().unwrap(),
            UploadedFileDto {
                path: destination.join(file_name).to_string_lossy().into_owned(),
                size: u64::try_from(bytes.len()).unwrap(),
            }
        );
        assert_eq!(std::fs::read(destination.join(file_name)).unwrap(), bytes);
    }
}

#[test]
fn upload_rejects_unlisted_extensions_and_existing_files_without_mutation() {
    let home = tempfile::tempdir().unwrap();
    let destination = home.path().join("uploads");
    std::fs::create_dir(&destination).unwrap();
    let existing = destination.join("notes.rs");
    std::fs::write(&existing, "original").unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
    let client = reqwest::blocking::Client::new();

    let response = post_upload(
        &client,
        server.port(),
        &destination,
        "installer.sh",
        b"echo unsafe",
    );
    assert_eq!(
        response.status(),
        reqwest::StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        response.json::<UploadFileApiError>().unwrap(),
        UploadFileApiError::ExtensionNotAllowed {
            extension: Some("sh".into()),
        }
    );
    assert!(!destination.join("installer.sh").exists());

    let response = post_upload(
        &client,
        server.port(),
        &destination,
        "notes.rs",
        b"replacement",
    );
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    assert_eq!(
        response.json::<UploadFileApiError>().unwrap(),
        UploadFileApiError::AlreadyExists {
            path: existing.to_string_lossy().into_owned(),
        }
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 1);
}

#[test]
fn upload_constraints_are_cacheable_and_match_server_validation() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, home.path(), workspace.path())
    });
    let client = reqwest::blocking::Client::new();
    let url = endpoint_url(server.port(), "/fs/upload-constraints");

    let response = client.get(&url).send().unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.headers()[reqwest::header::CACHE_CONTROL],
        "private, no-cache",
    );
    let etag = response.headers()[reqwest::header::ETAG].clone();
    assert_eq!(
        response.json::<UploadFileConstraintsDto>().unwrap(),
        UploadFileConstraintsDto {
            extensions_allowed: mimux_models::UploadFileName::EXTENSIONS_ALLOWED
                .iter()
                .map(|extension| (*extension).to_owned())
                .collect(),
            size_bytes_max: mimux_models::UploadFileBytes::SIZE_BYTES_MAX_U64,
        },
    );

    let response = client
        .get(url)
        .header(reqwest::header::IF_NONE_MATCH, etag)
        .send()
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::NOT_MODIFIED);
    assert_eq!(
        response.headers()[reqwest::header::CACHE_CONTROL],
        "private, no-cache",
    );
    assert_eq!(response.bytes().unwrap().len(), 0);
}

#[test]
fn all_files_filter_starts_at_home() {
    let fixture = profile_scope_fixture();
    let port = fixture.server.port();
    create_active_profile(&fixture.client, port, &["PERS", "WORK"]);
    set_all_files_filter(&fixture.client, port);
    let response = fixture
        .client
        .get(endpoint_url(port, "/fs/list"))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(matches!(
        response.json::<FileListingDto>().unwrap(),
        FileListingDto::Directory { .. }
    ));
    assert_eq!(
        get_path(&fixture.client, port, "/fs/read", &fixture.outside_file,).status(),
        reqwest::StatusCode::OK
    );
}

#[test]
fn profile_filter_failure_only_blocks_the_initial_listing() {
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
        .get(endpoint_url(server.port(), "/fs/list"))
        .send()
        .unwrap();

    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<ListFilesApiError>().unwrap(),
        ListFilesApiError::FilterUnavailable,
    );
    let response = get_path(&client, server.port(), "/fs/list", home.path());
    assert_ok(&response);
    let response = get_path(
        &client,
        server.port(),
        "/fs/read",
        &home.path().join("Apple.txt"),
    );
    assert_ok(&response);
}

#[test]
fn profile_without_projects_returns_empty_roots_and_allows_reads() {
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
        .get(endpoint_url(server.port(), "/fs/list"))
        .send()
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.json::<FileListingDto>().unwrap(),
        FileListingDto::ProfileFilter { roots: Vec::new() }
    );
    assert_eq!(
        get_path(
            &client,
            server.port(),
            "/fs/read",
            &home.path().join("Apple.txt"),
        )
        .status(),
        reqwest::StatusCode::OK
    );
}

#[test]
fn fs_list_defaults_to_home_dirs_first_case_insensitive() {
    let home = seeded_home();
    let (status, _, body) = common::get(home.path(), "/fs/list");
    assert_eq!(status, 200, "got {body}");
    let listing: FileListingDto = serde_json::from_str(&body).unwrap();
    let FileListingDto::Directory { entries, .. } = listing else {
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
    assert_eq!(
        serde_json::from_str::<ListFilesApiError>(&body).unwrap(),
        ListFilesApiError::PathMustBeAbsolute {
            path: "alpha".into(),
        },
    );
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
    assert_eq!(
        serde_json::from_str::<ListFilesApiError>(&body).unwrap(),
        ListFilesApiError::NotFound {
            path: missing.to_string_lossy().into_owned(),
        },
    );

    let file = home.path().join("Apple.txt");
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/list?path={}", file.to_str().unwrap()),
    );
    assert_eq!(status, 400, "got {body}");
    assert_eq!(
        serde_json::from_str::<ListFilesApiError>(&body).unwrap(),
        ListFilesApiError::NotDirectory {
            path: file.to_string_lossy().into_owned(),
        },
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
    assert_eq!(
        serde_json::from_str::<ReadFileApiError>(&body).unwrap(),
        ReadFileApiError::NotFile {
            path: dir.to_string_lossy().into_owned(),
        },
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
    File::create(&big).unwrap().set_len(104_857_601).unwrap();
    let (status, _, body) = common::get(
        home.path(),
        &format!("/fs/read?path={}", big.to_str().unwrap()),
    );
    assert_eq!(status, 413, "got {body}");
    assert_eq!(
        serde_json::from_str::<ReadFileApiError>(&body).unwrap(),
        ReadFileApiError::TooLarge {
            path: big.to_string_lossy().into_owned(),
            size: 104_857_601,
        },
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
