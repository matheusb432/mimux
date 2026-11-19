use std::fs;

use crate::support::{
    ProjectFixture, assert_failure, assert_project, project_id, success_json,
    write_project_rename_fixture,
};

#[test]
#[cfg(unix)]
fn rename_commit_failure_rolls_back_and_allows_retry() {
    let fixture = ProjectFixture::new().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    let source = directory.path().join("projects/sample-app");
    let destination_source = directory.path().join("projects/renamed-app");
    let tasks = directory.path().join("project-notes/projects/sample-app");
    let destination_tasks = directory.path().join("missing-parent/renamed-app");
    fs::create_dir_all(&source).unwrap();
    write_project_rename_fixture(&tasks).unwrap();
    let source_project_id = project_id("OLD").unwrap();
    let destination_project_id = project_id("NEW").unwrap();
    fixture
        .add_with_home(
            &source_project_id,
            "sample-app",
            source.to_str().unwrap(),
            tasks.to_str().unwrap(),
            &home,
        )
        .unwrap();
    let enabled = fixture
        .run(&["project", "edit", "OLD", "--snapshot-enabled", "true"])
        .unwrap();
    assert!(enabled.status.success());
    let created = success_json(fixture.run(&["project", "get", "OLD"]).unwrap()).unwrap();
    assert_eq!(created["snapshot_enabled"], true);
    let rename_arguments = [
        "project",
        "rename",
        "--json",
        "OLD",
        destination_project_id.as_ref(),
        "--title",
        "renamed-app",
        "--source",
        destination_source.to_str().unwrap(),
        "--tasks",
        destination_tasks.to_str().unwrap(),
    ];

    // A read-only source parent lets staging succeed but fails moving the source to its backup.
    let source_parent = tasks.parent().unwrap();
    set_mode(source_parent, 0o555);
    let failed = fixture.run_with_home(&rename_arguments, &home).unwrap();
    set_mode(source_parent, 0o755);
    assert_failure(failed, &["rename", "rollback"]).unwrap();
    assert_eq!(
        success_json(fixture.run(&["project", "get", "OLD"]).unwrap()).unwrap(),
        created
    );
    assert_failure(fixture.run(&["project", "get", "NEW"]).unwrap(), &["NEW"]).unwrap();
    assert!(fixture.run(&["get", "OLD-0079"]).unwrap().status.success());

    let retried = success_json(fixture.run_with_home(&rename_arguments, &home).unwrap()).unwrap();
    assert_eq!(retried["snapshot_enabled"], true);

    assert_project(
        &retried,
        &destination_project_id,
        "renamed-app",
        destination_source.to_str().unwrap(),
        destination_tasks.to_str().unwrap(),
        false,
    );
    assert!(fixture.run(&["get", "NEW-0079"]).unwrap().status.success());
}

#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;

    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}
