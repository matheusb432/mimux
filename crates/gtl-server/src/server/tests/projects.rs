use std::time::Duration;

use gtl_infra::{app_state::SqliteAppState, testing::TestRepository};
use gtl_models::{
    paths::RepositoryRoot,
    repository::status::{RepositoryStatus, StatusHead},
};
use gtl_wire::{
    proto::viewer::projects::decode_status_update,
    v1::{
        self, project_service_client::ProjectServiceClient,
        repository_service_client::RepositoryServiceClient,
    },
    viewer::projects::ViewerProjectStatusUpdate,
};
use serial_test::serial;

use super::{ServerHarness, TestResult};

#[tokio::test]
#[serial(server_tracing)]
async fn viewer_discovers_and_imports_repositories_with_independent_row_results() -> TestResult {
    let directory = tempfile::tempdir()?;
    let root = directory.path().join("projects");
    for name in ["active", "paused", "unmanaged", "new", "bad"] {
        std::fs::create_dir_all(root.join(name).join(".git"))?;
    }
    let root = RepositoryRoot::try_new(root.canonicalize()?)?.to_path_buf();
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    for (id, name) in [("ACT", "active"), ("PAU", "paused"), ("UNM", "unmanaged")] {
        let mut request = creation(id, name);
        request.project.as_mut().unwrap().source = Some(v1::ProjectSource {
            source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                path: root.join(name).to_string_lossy().into_owned(),
            })),
        });
        projects.create_project(request).await?;
    }
    projects
        .pause_project(v1::PauseProjectRequest {
            project_id: "PAU".into(),
            mode: v1::ProjectOperationMode::Apply as i32,
        })
        .await?;
    forget_settings(directory.path(), "UNM").await?;

    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let discover = || v1::DiscoverProjectRepositoriesRequest {
        root: root.to_string_lossy().into_owned(),
    };
    let found = viewer
        .discover_project_repositories(discover())
        .await?
        .into_inner();
    assert_eq!(found.root, root.canonicalize()?.to_string_lossy());
    assert_eq!(found.repositories.len(), 5);
    for (name, state, id) in [
        ("active", v1::ProjectDiscoveryState::Active, Some("ACT")),
        ("paused", v1::ProjectDiscoveryState::Paused, Some("PAU")),
        (
            "unmanaged",
            v1::ProjectDiscoveryState::Unmanaged,
            Some("UNM"),
        ),
        ("new", v1::ProjectDiscoveryState::New, None),
    ] {
        let repository = found
            .repositories
            .iter()
            .find(|repository| repository.label == name)
            .ok_or("missing discovered repository")?;
        assert_eq!(repository.state, state as i32);
        assert_eq!(repository.existing_project_id.as_deref(), id);
    }
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    {
        let mut connection = database.connection().await?;
        sqlx::query(
            "INSERT INTO git_render_sources (id, kind, value, created_at) VALUES (1, 'directory', ?1, '2026-01-01T00:00:00Z')",
        )
        .bind(root.join("new").to_string_lossy().into_owned())
        .execute(&mut *connection)
        .await?;
        sqlx::raw_sql(
            "INSERT INTO git_recent_renders
             (id, source_id, operation_id, target_id, recipe_name, repo_name, range_label, rendered_at)
             VALUES (1, 1, 1, 1, 'Snapshot', 'new', 'main..HEAD', '2026-01-01T00:00:00Z')",
        )
        .execute(&mut *connection)
        .await?;
    }
    let results = viewer
        .import_project_repositories(v1::ImportProjectRepositoriesRequest {
            selections: vec![
                v1::ProjectImportSelection {
                    path: root.join("new").to_string_lossy().into_owned(),
                    project_id: "NEW".into(),
                    title: "New project".into(),
                },
                v1::ProjectImportSelection {
                    path: root.join("unmanaged").to_string_lossy().into_owned(),
                    project_id: "UNM".into(),
                    title: String::new(),
                },
                v1::ProjectImportSelection {
                    path: root.join("bad").to_string_lossy().into_owned(),
                    project_id: "bad".into(),
                    title: "Bad project".into(),
                },
            ],
        })
        .await?
        .into_inner()
        .results;
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].outcome, v1::ProjectImportOutcome::Created as i32);
    assert_eq!(
        results[1].outcome,
        v1::ProjectImportOutcome::Restored as i32
    );
    assert_eq!(results[2].outcome, v1::ProjectImportOutcome::Failed as i32);
    assert_eq!(
        results[2]
            .failure
            .clone()
            .and_then(gtl_wire::proto::failure::decode_failure),
        Some(gtl_models::failure::Failure::InvalidRequest {
            field: "project_id".into()
        })
    );
    let created = projects
        .get_project(v1::GetProjectRequest {
            project_id: "NEW".into(),
        })
        .await?
        .into_inner();
    assert_eq!(created.git_remote, None);
    assert_eq!(created.title, "New project");
    assert_eq!(
        sqlx::query_scalar::<_, Option<String>>(
            "SELECT project_id FROM git_recent_renders WHERE id = 1"
        )
        .fetch_one(&mut *database.connection().await?)
        .await?,
        Some("NEW".to_owned())
    );
    assert_eq!(
        created.source.unwrap().source.unwrap(),
        v1::project_source::Source::Directory(v1::DirectorySource {
            path: root.join("new").to_string_lossy().into_owned(),
        })
    );
    projects
        .get_project(v1::GetProjectRequest {
            project_id: "UNM".into(),
        })
        .await?;
    assert_eq!(
        projects
            .get_project(v1::GetProjectRequest {
                project_id: "BAD".into(),
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    assert_eq!(
        viewer
            .discover_project_repositories(v1::DiscoverProjectRepositoriesRequest {
                root: "relative/folder".into(),
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_status_watch_coalesces_edits_and_ignores_builds() -> TestResult {
    let (_directory, repository) = watched_repository()?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    for ids in [
        vec!["TST".into(), "TST".into()],
        vec!["bad".into()],
        vec!["TST".into(); 101],
    ] {
        assert_eq!(
            viewer
                .watch_viewer(v1::WatchViewerRequest {
                    live_tab_id: None,
                    project_ids: ids
                })
                .await
                .unwrap_err()
                .code(),
            tonic::Code::InvalidArgument
        );
    }
    let mut stream = viewer
        .watch_viewer(watch_request("TST"))
        .await?
        .into_inner();
    let ViewerProjectStatusUpdate::Status(initial) = next_status_update(&mut stream).await? else {
        return Err("initial status unavailable".into());
    };
    let before = server.project_status_observations();
    assert!(before.0 >= 1);
    assert!(before.1 > 0);
    for index in 0..500 {
        repository.write(&format!("target/debug/deps/{index}"), "build");
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(
        server.project_status_observations().0,
        before.0,
        "ignored builds must not run status"
    );
    for index in 0..20 {
        repository.write("file", format!("edit {index}\n"));
    }
    let ViewerProjectStatusUpdate::Status(changed) = next_status_update(&mut stream).await? else {
        return Err("changed status unavailable".into());
    };
    assert_ne!(initial.status, changed.status);
    assert_eq!(
        server.project_status_observations().0,
        before.0 + 1,
        "save burst must coalesce"
    );
    repository.git(&["checkout", "-qb", "feature"]);
    let ViewerProjectStatusUpdate::Status(branch) = next_status_update(&mut stream).await? else {
        return Err("branch status unavailable".into());
    };
    assert!(
        matches!(branch.status, RepositoryStatus::Present { head: StatusHead::Branch { name, .. }, .. } if name.as_str() == "feature")
    );
    drop(stream);
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn warm_statuses_skip_unchanged_reads_and_watch_paused_projects_only_while_visible()
-> TestResult {
    let (_directory, repository) = watched_repository()?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    wait_until_warm(&server, &mut projects).await?;
    let warm = server.project_status_observations();
    for _ in 0..3 {
        repository_statuses(&mut projects).await?;
    }
    assert_eq!(server.project_status_observations(), warm);
    repository.write("staged", "staged\n");
    repository.git(&["add", "staged"]);
    let staged = repository_statuses(&mut projects).await?;
    assert!(matches!(
        &staged[..],
        [v1::RepositoryStatusResult { state: Some(v1::repository_status_result::State::Present(present)), .. }]
            if matches!(present.changes.as_ref().and_then(|changes| changes.state.as_ref()), Some(v1::repository_status_changes::State::Changed(counts)) if counts.tracked_paths == 1)
    ));
    assert_eq!(server.project_status_observations().0, warm.0 + 1);
    projects
        .pause_project(v1::PauseProjectRequest {
            project_id: "TST".into(),
            mode: v1::ProjectOperationMode::Apply.into(),
        })
        .await?;
    wait_for_registrations(&server, |registrations| registrations == 0).await?;
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let mut stream = viewer
        .watch_viewer(watch_request("TST"))
        .await?
        .into_inner();
    next_status_update(&mut stream).await?;
    wait_for_registrations(&server, |registrations| registrations > 0).await?;
    wait_for_settled_checks(&server).await?;
    drop(stream);
    wait_for_registrations(&server, |registrations| registrations == 0).await?;
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn repository_status_inside_a_project_reads_its_warm_status() -> TestResult {
    let (directory, repository) = watched_repository()?;
    let nested = repository.path().join("src");
    std::fs::create_dir_all(&nested)?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    let mut repositories = RepositoryServiceClient::new(server.native_channel());
    wait_until_warm(&server, &mut projects).await?;
    let warm = server.project_status_observations();
    let directory_name = directory
        .path()
        .file_name()
        .ok_or("repository has no directory name")?
        .to_string_lossy()
        .into_owned();
    for _ in 0..3 {
        let result = repository_status_at(&mut repositories, &nested).await?;
        assert_eq!(result.project_name, directory_name);
        assert_eq!(has_tracked_changes(&result), Some(false));
    }
    assert_eq!(server.project_status_observations(), warm);
    repository.write("staged", "staged\n");
    repository.git(&["add", "staged"]);
    let staged = repository_status_at(&mut repositories, &nested).await?;
    assert_eq!(has_tracked_changes(&staged), Some(true));
    assert_eq!(server.project_status_observations().0, warm.0 + 1);
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn idle_monitor_ticks_only_at_due_deadlines_and_events_still_wake_it() -> TestResult {
    let (_directory, repository) = watched_repository()?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    wait_for_registrations(&server, |registrations| registrations > 0).await?;
    let settled = wait_for_settled_checks(&server).await?;
    let ticks = server.project_status_monitor_ticks();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let idle_ticks = server.project_status_monitor_ticks() - ticks;
    assert!(idle_ticks <= 1, "idle monitor ticked {idle_ticks} times");
    repository.write("file", "edited\n");
    tokio::time::timeout(Duration::from_secs(10), async {
        while server.project_status_observations().0 == settled {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn subscribed_monitor_ticks_only_at_due_deadlines_and_edits_still_reach_the_stream()
-> TestResult {
    let (_directory, repository) = watched_repository()?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let mut stream = viewer
        .watch_viewer(watch_request("TST"))
        .await?
        .into_inner();
    let ViewerProjectStatusUpdate::Status(initial) = next_status_update(&mut stream).await? else {
        return Err("initial status unavailable".into());
    };
    wait_for_settled_checks(&server).await?;
    let ticks = server.project_status_monitor_ticks();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let subscribed_ticks = server.project_status_monitor_ticks() - ticks;
    assert!(
        subscribed_ticks <= 1,
        "subscribed monitor ticked {subscribed_ticks} times"
    );
    repository.write("file", "edited\n");
    let ViewerProjectStatusUpdate::Status(edited) = next_status_update(&mut stream).await? else {
        return Err("edited status unavailable".into());
    };
    assert_ne!(initial.status, edited.status);
    drop(stream);
    server.stop().await?;
    Ok(())
}

/// Waits until status reads stop for 300 ms, and returns how many ran.
async fn wait_for_settled_checks(
    server: &ServerHarness,
) -> Result<u64, Box<dyn std::error::Error>> {
    Ok(tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let checks = server.project_status_observations().0;
            tokio::time::sleep(Duration::from_millis(300)).await;
            if checks > 0 && server.project_status_observations().0 == checks {
                return checks;
            }
        }
    })
    .await?)
}

#[tokio::test]
#[serial(server_tracing)]
async fn natively_watched_status_turns_clean_after_each_undone_edit() -> TestResult {
    let (_directory, repository) = watched_repository()?;
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    wait_for_registrations(&server, |registrations| registrations > 0).await?;
    assert_status_follows_undone_edits(&server, &repository).await?;
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn polled_status_turns_clean_after_each_undone_edit() -> TestResult {
    let (_directory, repository) = watched_repository()?;
    for index in 0..2_100 {
        std::fs::create_dir(repository.path().join(format!("source-{index}")))?;
    }
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    register(&server, "TST", &repository).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    wait_for_tracked_changes(&mut projects, false).await?;
    assert_eq!(
        server.project_status_observations().1,
        0,
        "the project must fall back to polling"
    );
    assert_status_follows_undone_edits(&server, &repository).await?;
    server.stop().await?;
    Ok(())
}

async fn assert_status_follows_undone_edits(
    server: &ServerHarness,
    repository: &TestRepository,
) -> TestResult {
    let mut projects = ProjectServiceClient::new(server.native_channel());
    for round in 1..=3 {
        repository.write("file", "size-changing edit\n");
        wait_for_tracked_changes(&mut projects, true)
            .await
            .map_err(|error| format!("edit {round}: {error}"))?;
        repository.write("file", "initial\n");
        wait_for_tracked_changes(&mut projects, false)
            .await
            .map_err(|error| format!("undo {round}: {error}"))?;
    }
    assert_eq!(
        repository.git(&["--no-optional-locks", "status", "--porcelain"]),
        ""
    );
    Ok(())
}

async fn wait_for_tracked_changes(
    projects: &mut ProjectServiceClient<tonic::transport::Channel>,
    expected: bool,
) -> TestResult {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if repository_statuses(projects)
                .await?
                .iter()
                .any(|result| has_tracked_changes(result) == Some(expected))
            {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .map_err(|_| format!("status never reached tracked changes = {expected}"))??;
    Ok(())
}

fn has_tracked_changes(result: &v1::RepositoryStatusResult) -> Option<bool> {
    let Some(v1::repository_status_result::State::Present(present)) = &result.state else {
        return None;
    };
    match present.changes.as_ref()?.state.as_ref()? {
        v1::repository_status_changes::State::Changed(counts) => Some(counts.tracked_paths > 0),
        v1::repository_status_changes::State::Clean(_) => Some(false),
        v1::repository_status_changes::State::Unavailable(_) => None,
    }
}

fn watched_repository() -> Result<(tempfile::TempDir, TestRepository), Box<dyn std::error::Error>> {
    let home = directories::BaseDirs::new().ok_or("home unavailable")?;
    let directory = tempfile::Builder::new()
        .prefix(".gtl-watch-")
        .tempdir_in(home.home_dir())?;
    let repository = TestRepository::init(directory.path());
    repository.write(".gitignore", "/target/\n");
    repository.write("file", "initial\n");
    repository.commit_all("initial");
    std::fs::create_dir_all(repository.path().join("target/debug/deps"))?;
    Ok((directory, repository))
}

async fn register(server: &ServerHarness, id: &str, repository: &TestRepository) -> TestResult {
    let mut create = creation(id, "Status watch");
    create
        .project
        .as_mut()
        .ok_or("creation has no project")?
        .source = Some(v1::ProjectSource {
        source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
            path: repository.path().to_string_lossy().into_owned(),
        })),
    });
    ProjectServiceClient::new(server.native_channel())
        .create_project(create)
        .await?;
    Ok(())
}

fn watch_request(id: &str) -> v1::WatchViewerRequest {
    v1::WatchViewerRequest {
        live_tab_id: None,
        project_ids: vec![id.into()],
    }
}

async fn next_status_update(
    stream: &mut tonic::Streaming<v1::WatchViewerResponse>,
) -> Result<ViewerProjectStatusUpdate, Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = stream.message().await?.ok_or("watch ended")?;
            if let Some(update) = event.project_status {
                return Ok(decode_status_update(update)?);
            }
        }
    })
    .await?
}

async fn repository_statuses(
    projects: &mut ProjectServiceClient<tonic::transport::Channel>,
) -> Result<Vec<v1::RepositoryStatusResult>, Box<dyn std::error::Error>> {
    Ok(projects
        .get_project_repository_statuses(v1::GetProjectRepositoryStatusesRequest {
            scope_filter: v1::ProjectScopeFilter::All.into(),
        })
        .await?
        .into_inner()
        .results)
}

async fn wait_until_warm(
    server: &ServerHarness,
    projects: &mut ProjectServiceClient<tonic::transport::Channel>,
) -> TestResult {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let checks = server.project_status_observations().0;
            repository_statuses(projects).await?;
            if server.project_status_observations().0 == checks {
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await??;
    Ok(())
}

async fn repository_status_at(
    repositories: &mut RepositoryServiceClient<tonic::transport::Channel>,
    path: &std::path::Path,
) -> Result<v1::RepositoryStatusResult, Box<dyn std::error::Error>> {
    let mut results = repositories
        .get_repository_status(v1::GetRepositoryStatusRequest {
            repository_path: path.to_string_lossy().into_owned(),
        })
        .await?
        .into_inner()
        .results;
    match (results.pop(), results.is_empty()) {
        (Some(result), true) => Ok(result),
        _ => Err("expected exactly one repository status".into()),
    }
}

async fn wait_for_registrations(
    server: &ServerHarness,
    expected: impl Fn(usize) -> bool,
) -> TestResult {
    tokio::time::timeout(Duration::from_secs(10), async {
        while !expected(server.project_status_observations().1) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await?;
    Ok(())
}

/// Drops the module's settings for the project `id`, as a peer's deletion would, so the project
/// stays in core's list but leaves the git module.
async fn forget_settings(directory: &std::path::Path, id: &str) -> TestResult {
    let database = SqliteAppState::open_for_test(directory).await?;
    sqlx::query("DELETE FROM git_project_settings WHERE project_id = ?1")
        .bind(id)
        .execute(&mut *database.connection().await?)
        .await?;
    Ok(())
}

fn creation(id: &str, title: &str) -> v1::CreateProjectRequest {
    v1::CreateProjectRequest {
        project_id: id.into(),
        project: Some(v1::ProjectCreation {
            title: title.into(),
            source: Some(v1::ProjectSource {
                source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                    path: std::env::temp_dir()
                        .join("projects")
                        .join(id)
                        .to_string_lossy()
                        .into_owned(),
                })),
            }),
            git_remote: Some(format!("git@example.test:tools/{id}.git")),
            color: Some("#112233".into()),
            groups: vec!["tools".into()],
            include_in_full_export: None,
        }),
    }
}

#[tokio::test]
#[serial(server_tracing)]
async fn updates_project_comparison_with_validation_and_a_revision_precondition() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    projects
        .create_project(creation("TST", "Comparison test"))
        .await?;
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let project = viewer
        .list_viewer_projects(page_request(
            15,
            v1::list_viewer_projects_request::Cursor::First(v1::Empty {}),
        ))
        .await?
        .into_inner()
        .projects
        .remove(0);
    assert_eq!(project.comparison_branch, "main");
    let request = |branch: &str| v1::UpdateViewerProjectRequest {
        path: project.path.clone(),
        expected_comparison_branch: "main".into(),
        comparison_branch: Some(v1::ComparisonBranchFieldUpdate {
            operation: Some(v1::comparison_branch_field_update::Operation::Update(
                branch.into(),
            )),
        }),
    };
    assert_eq!(
        viewer
            .update_viewer_project(request("main~1"))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    viewer.update_viewer_project(request("develop")).await?;
    assert_eq!(
        viewer
            .update_viewer_project(request("release"))
            .await
            .unwrap_err()
            .code(),
        tonic::Code::Aborted
    );
    let updated = viewer
        .list_viewer_projects(page_request(
            15,
            v1::list_viewer_projects_request::Cursor::First(v1::Empty {}),
        ))
        .await?
        .into_inner()
        .projects
        .remove(0);
    assert_eq!(updated.comparison_branch, "develop");
    viewer
        .update_viewer_project(v1::UpdateViewerProjectRequest {
            path: project.path,
            expected_comparison_branch: "develop".into(),
            comparison_branch: Some(v1::ComparisonBranchFieldUpdate {
                operation: Some(v1::comparison_branch_field_update::Operation::Clear(
                    v1::ClearSetting {},
                )),
            }),
        })
        .await?;
    let updated = viewer
        .list_viewer_projects(page_request(
            15,
            v1::list_viewer_projects_request::Cursor::First(v1::Empty {}),
        ))
        .await?
        .into_inner()
        .projects
        .remove(0);
    assert_eq!(updated.comparison_branch, "main");
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn manages_its_own_projects_through_private_grpc() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    let response = client
        .create_project(creation("GTL", "Git Tools"))
        .await?
        .into_inner();
    assert_eq!(response.project_id, "GTL");
    client
        .create_project(creation("APP", "Example App"))
        .await?;
    let projects = client
        .list_active_projects(v1::ListActiveProjectsRequest {})
        .await?
        .into_inner()
        .projects;
    assert_eq!(
        projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>(),
        ["APP", "GTL"]
    );
    let project = client
        .get_project(v1::GetProjectRequest {
            project_id: "GTL".into(),
        })
        .await?
        .into_inner();
    assert_eq!(project.title, "Git Tools");
    assert_eq!(project.groups, ["tools"]);
    assert_eq!(project.color.as_deref(), Some("#112233"));
    assert_eq!(
        project.git_remote.as_deref(),
        Some("git@example.test:tools/GTL.git")
    );
    assert_eq!(project.status(), v1::ProjectStatus::Active);
    let pause = |mode: v1::ProjectOperationMode| v1::PauseProjectRequest {
        project_id: "GTL".into(),
        mode: mode.into(),
    };
    let preview = client
        .pause_project(pause(v1::ProjectOperationMode::Preview))
        .await?
        .into_inner();
    assert_eq!(preview.outcome(), v1::ProjectMutationOutcome::Changed);
    assert_eq!(preview.target_status(), v1::ProjectStatus::Paused);
    assert_eq!(
        client
            .list_active_projects(v1::ListActiveProjectsRequest {})
            .await?
            .into_inner()
            .projects
            .len(),
        2
    );
    let paused = client
        .pause_project(pause(v1::ProjectOperationMode::Apply))
        .await?
        .into_inner();
    assert_eq!(paused.outcome(), v1::ProjectMutationOutcome::Changed);
    assert_eq!(paused.target_status(), v1::ProjectStatus::Paused);
    let unchanged = client
        .pause_project(pause(v1::ProjectOperationMode::Apply))
        .await?
        .into_inner();
    assert_eq!(unchanged.outcome(), v1::ProjectMutationOutcome::Unchanged);
    assert_eq!(unchanged.target_status(), v1::ProjectStatus::Paused);
    assert_eq!(
        client
            .list_active_projects(v1::ListActiveProjectsRequest {})
            .await?
            .into_inner()
            .projects
            .len(),
        1
    );
    assert_eq!(
        client
            .get_project(v1::GetProjectRequest {
                project_id: "GTL".into()
            })
            .await?
            .into_inner()
            .status(),
        v1::ProjectStatus::Paused
    );
    for error in [
        client
            .unmanage_projects(v1::UnmanageProjectsRequest {
                project_ids: vec!["GTL".into()],
                mode: v1::ProjectOperationMode::Apply.into(),
            })
            .await
            .unwrap_err(),
        client
            .manage_projects(v1::ManageProjectsRequest {
                project_ids: vec!["GTL".into()],
                mode: v1::ProjectOperationMode::Apply.into(),
            })
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.code(), tonic::Code::Unimplemented);
        assert!(error.message().contains("mimux project"), "{error:?}");
    }
    let resumed = client
        .resume_project(v1::ResumeProjectRequest {
            project_id: "GTL".into(),
            mode: v1::ProjectOperationMode::Apply.into(),
        })
        .await?
        .into_inner();
    assert_eq!(resumed.outcome(), v1::ProjectMutationOutcome::Changed);
    assert_eq!(resumed.target_status(), v1::ProjectStatus::Active);
    let catalogue = server.project_catalogue().clone();
    server.stop().await?;
    let restarted = ServerHarness::start_with_catalogue(
        directory.path(),
        None,
        crate::GitPeers::default(),
        catalogue,
    )
    .await?;
    let mut client = ProjectServiceClient::new(restarted.native_channel());
    assert_eq!(
        client
            .list_active_projects(v1::ListActiveProjectsRequest {})
            .await?
            .into_inner()
            .projects
            .len(),
        2
    );
    restarted.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn rejects_invalid_project_requests_and_rolls_back_duplicate_creation() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    client.create_project(creation("GTL", "Git Tools")).await?;
    for request in [creation("GTL", "Another"), creation("APP", "git tools")] {
        let error = client.create_project(request).await.unwrap_err();
        assert_eq!(error.code(), tonic::Code::AlreadyExists);
    }
    let missing = v1::CreateProjectRequest {
        project_id: "APP".into(),
        project: None,
    };
    assert_eq!(
        client.create_project(missing).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    let mut request = creation("APP", "Example App");
    request.project.as_mut().unwrap().source = Some(v1::ProjectSource {
        source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
            path: "~/../outside".into(),
        })),
    });
    assert_eq!(
        client.create_project(request).await.unwrap_err().code(),
        tonic::Code::InvalidArgument
    );
    assert_eq!(
        client
            .pause_project(v1::PauseProjectRequest {
                project_id: "GTL".into(),
                mode: 99
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    assert_eq!(server.project_catalogue().projects().len(), 1);
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = database.connection().await?;
    let settings: i64 = sqlx::query_scalar("SELECT count(*) FROM git_project_settings")
        .fetch_one(&mut *connection)
        .await?;
    assert_eq!(settings, 1);
    let foreign_key_failures: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&mut *connection)
            .await?;
    assert_eq!(foreign_key_failures, 0);
    drop(connection);
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn resolves_managed_project_sources_including_paused_projects() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    client
        .create_project(creation("DEMO", "Example project"))
        .await?;
    let request = || v1::GetProjectRepositoryRequest {
        project_id: "DEMO".into(),
    };
    let expected = std::env::temp_dir()
        .join("projects")
        .join("DEMO")
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        client
            .get_project_repository(request())
            .await?
            .into_inner()
            .repository_root,
        expected
    );

    client
        .pause_project(v1::PauseProjectRequest {
            project_id: "DEMO".into(),
            mode: v1::ProjectOperationMode::Apply.into(),
        })
        .await?;
    assert_eq!(
        client
            .get_project_repository(request())
            .await?
            .into_inner()
            .repository_root,
        expected
    );
    assert_eq!(
        client
            .list_active_projects(v1::ListActiveProjectsRequest {})
            .await?
            .into_inner()
            .projects,
        Vec::<v1::Project>::new()
    );

    forget_settings(directory.path(), "DEMO").await?;
    assert_eq!(
        client
            .get_project_repository(request())
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    assert_eq!(
        client
            .get_project_repository(v1::GetProjectRepositoryRequest {
                project_id: "invalid-id".into()
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::InvalidArgument
    );
    server.stop().await?;
    Ok(())
}

fn page_request(
    page_size: u32,
    cursor: v1::list_viewer_projects_request::Cursor,
) -> v1::ListViewerProjectsRequest {
    v1::ListViewerProjectsRequest {
        sort: None,
        status: v1::ProjectStatusFilter::Active.into(),
        scope_filter: v1::ProjectScopeFilter::DefaultScope.into(),
        page_size,
        cursor: Some(cursor),
    }
}

#[tokio::test]
#[serial(server_tracing)]
async fn viewer_projects_require_id_cursors_and_fetch_status_independently() -> TestResult {
    use v1::list_viewer_projects_request::Cursor;

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let first = || page_request(2, Cursor::First(v1::Empty {}));
    let empty = viewer.list_viewer_projects(first()).await?.into_inner();
    assert_eq!(empty.projects, Vec::<v1::ViewerProject>::new());
    assert_eq!(empty.total, 0);
    for (id, name) in [
        ("EE", "First title"),
        ("AA", "Last title"),
        ("DD", "Fourth"),
        ("BB", "Second"),
        ("CC", "Third"),
    ] {
        projects.create_project(creation(id, name)).await?;
    }
    let ids = |page: &v1::ListViewerProjectsResponse| {
        page.projects
            .iter()
            .map(|project| project.id.clone())
            .collect::<Vec<_>>()
    };
    let page = viewer.list_viewer_projects(first()).await?.into_inner();
    assert_eq!(ids(&page), ["AA", "BB"]);
    assert_eq!((page.total, page.count_before), (5, 0));
    let named = viewer
        .list_viewer_projects(v1::ListViewerProjectsRequest {
            sort: Some(v1::ProjectsSort::Name as i32),
            ..first()
        })
        .await?
        .into_inner();
    assert_eq!(ids(&named), ["EE", "DD"]);
    let named_next = viewer
        .list_viewer_projects(v1::ListViewerProjectsRequest {
            sort: Some(v1::ProjectsSort::Name as i32),
            ..page_request(2, Cursor::AfterProjectId("DD".into()))
        })
        .await?
        .into_inner();
    assert_eq!(ids(&named_next), ["AA", "BB"]);
    assert_eq!(named_next.count_before, 2);
    let page = viewer
        .list_viewer_projects(page_request(2, Cursor::AfterProjectId("BB".into())))
        .await?
        .into_inner();
    assert_eq!(ids(&page), ["CC", "DD"]);
    assert_eq!(page.count_before, 2);
    let last = viewer
        .list_viewer_projects(page_request(2, Cursor::Last(v1::Empty {})))
        .await?
        .into_inner();
    assert_eq!(ids(&last), ["EE"]);
    assert_eq!(last.count_before, 4);
    let previous = viewer
        .list_viewer_projects(page_request(2, Cursor::BeforeProjectId("EE".into())))
        .await?
        .into_inner();
    assert_eq!(ids(&previous), ["CC", "DD"]);
    let previous = viewer
        .list_viewer_projects(page_request(2, Cursor::BeforeProjectId("CC".into())))
        .await?
        .into_inner();
    assert_eq!(ids(&previous), ["AA", "BB"]);
    assert_eq!(
        viewer
            .list_viewer_projects(page_request(2, Cursor::AfterProjectId("EE".into())))
            .await?
            .into_inner()
            .projects,
        Vec::<v1::ViewerProject>::new()
    );
    for request in [
        page_request(0, Cursor::First(v1::Empty {})),
        page_request(101, Cursor::First(v1::Empty {})),
        page_request(u32::MAX, Cursor::First(v1::Empty {})),
        page_request(2, Cursor::AfterProjectId(String::new())),
        page_request(2, Cursor::BeforeProjectId("invalid".into())),
        v1::ListViewerProjectsRequest {
            sort: None,
            status: v1::ProjectStatusFilter::Active.into(),
            scope_filter: v1::ProjectScopeFilter::DefaultScope.into(),
            page_size: 2,
            cursor: None,
        },
        v1::ListViewerProjectsRequest {
            status: v1::ProjectStatusFilter::Unspecified.into(),
            ..first()
        },
        v1::ListViewerProjectsRequest {
            scope_filter: v1::ProjectScopeFilter::Unspecified.into(),
            ..first()
        },
    ] {
        assert_eq!(
            viewer
                .list_viewer_projects(request)
                .await
                .unwrap_err()
                .code(),
            tonic::Code::InvalidArgument
        );
    }
    let workers = server
        .project_status_workers()
        .acquire_many_owned(4)
        .await?;
    let mut status_client = viewer.clone();
    let mut pending = tokio::spawn(async move {
        status_client
            .get_viewer_project_status(v1::GetViewerProjectStatusRequest {
                project_id: "AA".into(),
            })
            .await
    });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), &mut pending)
            .await
            .is_err()
    );
    let page = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        viewer.list_viewer_projects(first()),
    )
    .await??
    .into_inner();
    assert_eq!(ids(&page), ["AA", "BB"]);
    drop(workers);
    assert_eq!(pending.await??.into_inner().project_id, "AA");
    let status = viewer
        .get_viewer_project_status(v1::GetViewerProjectStatusRequest {
            project_id: "AA".into(),
        })
        .await?
        .into_inner();
    assert_eq!(status.project_id, "AA");
    assert!(matches!(
        status.status,
        Some(v1::get_viewer_project_status_response::Status::Absent(_))
    ));
    for (id, code) in [
        ("invalid", tonic::Code::InvalidArgument),
        ("ZZ", tonic::Code::NotFound),
    ] {
        assert_eq!(
            viewer
                .get_viewer_project_status(v1::GetViewerProjectStatusRequest {
                    project_id: id.into()
                })
                .await
                .unwrap_err()
                .code(),
            code
        );
    }
    projects
        .pause_project(v1::PauseProjectRequest {
            project_id: "CC".into(),
            mode: v1::ProjectOperationMode::Apply.into(),
        })
        .await?;
    forget_settings(directory.path(), "BB").await?;
    let page = viewer
        .list_viewer_projects(page_request(2, Cursor::AfterProjectId("BB".into())))
        .await?
        .into_inner();
    assert_eq!(ids(&page), ["DD", "EE"]);
    assert_eq!(page.total, 3);
    for (status, expected) in [
        (v1::ProjectStatusFilter::Paused, &["CC"][..]),
        (v1::ProjectStatusFilter::All, &["AA", "CC", "DD", "EE"]),
    ] {
        for sort in [None, Some(v1::ProjectsSort::Changes as i32)] {
            let page = viewer
                .list_viewer_projects(v1::ListViewerProjectsRequest {
                    sort,
                    status: status.into(),
                    ..page_request(10, Cursor::First(v1::Empty {}))
                })
                .await?
                .into_inner();
            let mut listed = ids(&page);
            listed.sort();
            assert_eq!(listed, expected);
            assert_eq!(
                page.projects
                    .iter()
                    .find(|project| project.id == "CC")
                    .map(v1::ViewerProject::project_status),
                Some(v1::ProjectStatus::Paused)
            );
        }
    }
    let paused = viewer
        .get_viewer_project_status(v1::GetViewerProjectStatusRequest {
            project_id: "CC".into(),
        })
        .await?
        .into_inner();
    viewer
        .update_viewer_project(v1::UpdateViewerProjectRequest {
            path: std::env::temp_dir()
                .join("projects")
                .join("CC")
                .to_string_lossy()
                .into_owned(),
            comparison_branch: Some(v1::ComparisonBranchFieldUpdate {
                operation: Some(v1::comparison_branch_field_update::Operation::Update(
                    "release".into(),
                )),
            }),
            expected_comparison_branch: paused.comparison_branch,
        })
        .await?;
    assert_eq!(
        viewer
            .get_viewer_project_status(v1::GetViewerProjectStatusRequest {
                project_id: "BB".into()
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_status_watch_bounds_waiting_pages_and_cancels_the_previous_page() -> TestResult {
    let data = tempfile::tempdir()?;
    let server = ServerHarness::start(data.path(), None).await?;
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let request = v1::WatchViewerRequest {
        live_tab_id: None,
        project_ids: vec!["TST".into()],
    };
    let first = viewer.watch_viewer(request.clone()).await?.into_inner();
    let mut waiting = viewer.watch_viewer(request.clone()).await?.into_inner();
    assert_eq!(
        viewer.watch_viewer(request).await.unwrap_err().code(),
        tonic::Code::ResourceExhausted
    );
    drop(first);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let event = waiting.message().await?.ok_or("watch ended")?;
            if let Some(update) = event.project_status {
                assert_eq!(update.project_id, "TST");
                return Ok::<_, Box<dyn std::error::Error>>(());
            }
        }
    })
    .await??;
    drop(waiting);
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_favorites_persist_and_update_only_the_selected_project() -> TestResult {
    use v1::list_viewer_projects_request::Cursor;

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    for id in ["AA", "ZZ"] {
        projects.create_project(creation(id, id)).await?;
    }
    let first = || page_request(10, Cursor::First(v1::Empty {}));
    assert!(
        viewer
            .list_viewer_projects(first())
            .await?
            .into_inner()
            .projects
            .iter()
            .all(|project| !project.favorite)
    );
    for favorite in [Some(true), Some(true), None] {
        projects
            .update_project_favorite(v1::UpdateProjectFavoriteRequest {
                project_id: "ZZ".into(),
                favorite,
            })
            .await?;
        let page = viewer.list_viewer_projects(first()).await?.into_inner();
        assert_eq!(
            page.projects
                .iter()
                .map(|project| (project.id.as_str(), project.favorite))
                .collect::<Vec<_>>(),
            [("ZZ", true), ("AA", false)]
        );
    }
    projects
        .pause_project(v1::PauseProjectRequest {
            project_id: "ZZ".into(),
            mode: v1::ProjectOperationMode::Apply.into(),
        })
        .await?;
    projects
        .update_project_favorite(v1::UpdateProjectFavoriteRequest {
            project_id: "ZZ".into(),
            favorite: Some(false),
        })
        .await?;
    projects
        .update_project_favorite(v1::UpdateProjectFavoriteRequest {
            project_id: "ZZ".into(),
            favorite: Some(true),
        })
        .await?;
    let catalogue = server.project_catalogue().clone();
    server.stop().await?;

    let server = ServerHarness::start_with_catalogue(
        directory.path(),
        None,
        crate::GitPeers::default(),
        catalogue,
    )
    .await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    let all = || v1::ListViewerProjectsRequest {
        status: v1::ProjectStatusFilter::All.into(),
        ..first()
    };
    let page = viewer.list_viewer_projects(all()).await?.into_inner();
    assert_eq!(page.projects[0].id, "ZZ");
    assert!(page.projects[0].favorite);
    assert_eq!(
        page.projects[0].project_status,
        i32::from(v1::ProjectStatus::Paused)
    );
    projects
        .update_project_favorite(v1::UpdateProjectFavoriteRequest {
            project_id: "ZZ".into(),
            favorite: Some(false),
        })
        .await?;
    let page = viewer.list_viewer_projects(all()).await?.into_inner();
    assert_eq!(page.projects[0].id, "AA");
    assert!(page.projects.iter().all(|project| !project.favorite));
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_favorites_reject_invalid_or_unavailable_projects() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    for (id, code) in [
        ("invalid", tonic::Code::InvalidArgument),
        ("NO", tonic::Code::NotFound),
    ] {
        assert_eq!(
            projects
                .update_project_favorite(v1::UpdateProjectFavoriteRequest {
                    project_id: id.into(),
                    favorite: Some(true),
                })
                .await
                .unwrap_err()
                .code(),
            code
        );
    }
    projects.create_project(creation("ZZ", "Zulu")).await?;
    forget_settings(directory.path(), "ZZ").await?;
    assert_eq!(
        projects
            .update_project_favorite(v1::UpdateProjectFavoriteRequest {
                project_id: "ZZ".into(),
                favorite: Some(true),
            })
            .await
            .unwrap_err()
            .code(),
        tonic::Code::NotFound
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_box_sync_distinguishes_explicit_choices_from_inheritance() -> TestResult {
    use gtl_application::projects::box_sync::overrides;
    use gtl_models::projects::catalogue::ProjectId;

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    projects.create_project(creation("ALP", "Alpha")).await?;
    projects.create_project(creation("BET", "Beta")).await?;
    let database = SqliteAppState::open_for_test(directory.path()).await?;
    let mut connection = database.connection().await?;
    assert!(overrides(&mut connection).await?.is_empty());

    let alpha = ProjectId::try_new("ALP")?;
    let beta = ProjectId::try_new("BET")?;
    projects
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: beta.to_string(),
            enabled: Some(true),
        })
        .await?;
    for enabled in [Some(false), Some(true), None, None] {
        projects
            .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
                project_id: alpha.to_string(),
                enabled,
            })
            .await?;
        let stored = overrides(&mut connection).await?;
        assert_eq!(stored.get(&alpha).copied(), enabled);
        assert_eq!(stored.get(&beta), Some(&true));
    }
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_box_sync_rejects_invalid_and_unknown_projects() -> TestResult {
    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    for (id, enabled, code) in [
        ("invalid", Some(true), tonic::Code::InvalidArgument),
        ("NO", Some(true), tonic::Code::NotFound),
        ("NO", None, tonic::Code::NotFound),
    ] {
        let error = projects
            .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
                project_id: id.into(),
                enabled,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code);
    }
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_scope_reads_the_active_profile_and_refuses_changes() -> TestResult {
    use gtl_models::{
        failure::{Failure, ProjectFailure},
        projects::{catalogue::ProjectId, scope::ProjectScope},
    };
    use gtl_wire::proto::failure::{StatusFailure, decode_status};
    use v1::update_project_scope_request::Update;

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    let scope = |client: &mut ProjectServiceClient<_>| {
        let mut client = client.clone();
        async move {
            client
                .get_project_scope(v1::GetProjectScopeRequest {})
                .await
                .map(|response| response.into_inner().scope)
        }
    };
    assert_eq!(scope(&mut client).await?, None);

    server
        .project_catalogue()
        .set_default_scope(Some(ProjectScope::try_new(
            ["WEB", "API", "ZZZ"]
                .into_iter()
                .map(ProjectId::try_new)
                .collect::<Result<_, _>>()?,
        )?));
    assert_eq!(
        scope(&mut client).await?.map(|scope| scope.project_ids),
        Some(vec!["API".into(), "WEB".into(), "ZZZ".into()])
    );

    for update in [
        Some(Update::Scope(v1::ProjectScope {
            project_ids: vec!["API".into()],
        })),
        Some(Update::Clear(v1::Empty {})),
    ] {
        let error = client
            .update_project_scope(v1::UpdateProjectScopeRequest { update })
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::FailedPrecondition);
        assert!(matches!(
            decode_status(&error),
            StatusFailure::Decoded(Failure::Project(ProjectFailure::ScopeFollowsProfile))
        ));
        assert!(error.message().contains("mimux profile activate"));
    }
    assert_eq!(
        scope(&mut client)
            .await?
            .map(|scope| scope.project_ids.len()),
        Some(3)
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn project_batches_cover_the_default_scope_unless_a_caller_asks_for_all() -> TestResult {
    use gtl_models::{
        failure::{Failure, ProjectFailure},
        projects::{catalogue::ProjectId, scope::ProjectScope},
    };
    use gtl_wire::proto::failure::{StatusFailure, decode_status};
    use v1::ProjectScopeFilter;

    async fn status_names(
        client: &mut ProjectServiceClient<tonic::transport::Channel>,
        filter: ProjectScopeFilter,
    ) -> Result<Vec<String>, tonic::Status> {
        let results = client
            .get_project_repository_statuses(v1::GetProjectRepositoryStatusesRequest {
                scope_filter: filter.into(),
            })
            .await?
            .into_inner()
            .results;
        Ok(results
            .into_iter()
            .map(|result| result.project_name)
            .collect())
    }

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    for (id, title) in [("API", "api"), ("WEB", "web"), ("DOCS", "docs")] {
        client.create_project(creation(id, title)).await?;
    }
    let everything = ["api", "docs", "web"];
    assert_eq!(
        status_names(&mut client, ProjectScopeFilter::DefaultScope).await?,
        everything
    );
    let push_scope_only = v1::PushProjectRepositoriesRequest {
        dry_run: true,
        scope_filter: ProjectScopeFilter::DefaultScopeOnly.into(),
    };
    let error = client
        .push_project_repositories(push_scope_only)
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::FailedPrecondition);
    assert!(matches!(
        decode_status(&error),
        StatusFailure::Decoded(Failure::Project(ProjectFailure::ScopeUnset))
    ));

    server
        .project_catalogue()
        .set_default_scope(Some(ProjectScope::try_new(
            ["WEB", "API", "ZZZ"]
                .into_iter()
                .map(ProjectId::try_new)
                .collect::<Result<_, _>>()?,
        )?));
    assert_eq!(
        status_names(&mut client, ProjectScopeFilter::DefaultScope).await?,
        ["api", "web"]
    );
    assert_eq!(
        status_names(&mut client, ProjectScopeFilter::All).await?,
        everything
    );
    let pulled = client
        .pull_project_repositories(v1::PullProjectRepositoriesRequest {
            dry_run: true,
            scope_filter: ProjectScopeFilter::DefaultScope.into(),
        })
        .await?
        .into_inner()
        .results;
    assert_eq!(
        pulled
            .iter()
            .map(|result| result.project_name.as_str())
            .collect::<Vec<_>>(),
        ["api", "web"]
    );
    let pushed = client
        .push_project_repositories(v1::PushProjectRepositoriesRequest {
            dry_run: true,
            scope_filter: ProjectScopeFilter::All.into(),
        })
        .await?
        .into_inner()
        .selected;
    assert_eq!(pushed.len(), everything.len());
    let pushed = client
        .push_project_repositories(push_scope_only)
        .await?
        .into_inner()
        .selected;
    assert_eq!(
        pushed
            .iter()
            .map(|result| result.project_name.as_str())
            .collect::<Vec<_>>(),
        ["api", "web"]
    );
    let mut viewer = v1::viewer_service_client::ViewerServiceClient::new(server.native_channel());
    for (filter, ids, scoped) in [
        (ProjectScopeFilter::DefaultScope, &["API", "WEB"][..], true),
        (ProjectScopeFilter::All, &["API", "DOCS", "WEB"], false),
    ] {
        let page = viewer
            .list_viewer_projects(v1::ListViewerProjectsRequest {
                scope_filter: filter.into(),
                ..page_request(
                    1,
                    v1::list_viewer_projects_request::Cursor::Last(v1::Empty {}),
                )
            })
            .await?
            .into_inner();
        assert_eq!(page.total, u32::try_from(ids.len())?);
        assert_eq!(page.scoped, scoped);
        assert_eq!(
            page.projects
                .iter()
                .map(|project| project.id.as_str())
                .collect::<Vec<_>>(),
            ids[ids.len() - 1..]
        );
    }

    let error = status_names(&mut client, ProjectScopeFilter::Unspecified)
        .await
        .unwrap_err();
    assert!(matches!(
        decode_status(&error),
        StatusFailure::Decoded(Failure::InvalidRequest { field }) if field == "scope_filter"
    ));

    server
        .project_catalogue()
        .set_default_scope(Some(ProjectScope::try_new(Vec::new())?));
    assert_eq!(
        status_names(&mut client, ProjectScopeFilter::DefaultScope).await?,
        Vec::<String>::new()
    );
    assert_eq!(
        status_names(&mut client, ProjectScopeFilter::All).await?,
        everything
    );
    server.stop().await?;
    Ok(())
}
