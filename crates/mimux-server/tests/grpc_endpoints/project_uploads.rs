//! Uploads files into projects and round-trips each project's upload directory setting.

use super::*;

#[tokio::test]
async fn project_uploads_create_ignored_directories_and_number_collisions() {
    use mimux_wire::pb::UploadProjectFileRequest;

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = home.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "UP", "Uploads", &root, "uploads",
        )))
        .await
        .unwrap();
    let destination = root.join(".mimux/uploaded");
    let mut files = FileServiceClient::new(channel);
    let listing_request = ListDirectoryRequest {
        target: Some(list_directory_request::Target::ProjectUploads(
            ProjectDirectory {
                project_id: "UP".into(),
                path: destination.to_string_lossy().into_owned(),
            },
        )),
        ..Default::default()
    };
    let empty = files
        .list_directory(listing_request.clone())
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(empty.entries, Vec::<mimux_wire::pb::FileEntry>::new());
    assert!(!root.join(".mimux").exists());
    let upload = UploadProjectFileRequest {
        project_id: "UP".into(),
        directory_path: Some(destination.to_string_lossy().into_owned()),
        file_name: "note.md".into(),
        data: b"original".to_vec(),
        host: None,
    };
    let first = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner()
        .path;
    assert_eq!(Path::new(&first), destination.join("note.md"));
    assert_eq!(
        std::fs::read_to_string(root.join(".mimux/.gitignore")).unwrap(),
        "*\n"
    );
    let mut concurrent = files.clone();
    let (second, third) = tokio::join!(
        files.upload_project_file(upload.clone()),
        concurrent.upload_project_file(upload)
    );
    let mut names = [
        second.unwrap().into_inner().path,
        third.unwrap().into_inner().path,
    ];
    names.sort();
    assert_eq!(
        names,
        [
            mimux_models::host_path::to_text(&destination.join("note (1).md")),
            mimux_models::host_path::to_text(&destination.join("note (2).md"))
        ]
    );
    assert_eq!(std::fs::read(&first).unwrap(), b"original");
    let listing = files
        .list_directory(listing_request)
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 3);
    let normal = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: false,
            target: Some(list_directory_request::Target::Project(ProjectDirectory {
                project_id: "UP".into(),
                path: root.to_string_lossy().into_owned(),
            })),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(!normal.entries.iter().any(|entry| entry.name == ".mimux"));
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey verifies a destination change across settings and file operations"
)]
async fn project_upload_settings_round_trip_and_reject_an_outdated_confirmation() {
    use mimux_wire::pb::{
        ProjectUploadDirectory, UploadProjectFileRequest, project_upload_directory::Source,
    };

    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "UP",
            "Uploads",
            home.path(),
            "uploads",
        )))
        .await
        .unwrap();
    let project = projects
        .get_project(GetProjectRequest {
            project_id: "UP".into(),
        })
        .await
        .unwrap()
        .into_inner()
        .project
        .unwrap();
    assert_eq!(
        project.upload_directory.unwrap().source,
        Some(Source::RelativePath(".mimux/uploaded".into()))
    );
    let destination = workspace.path().join("external/inbox");
    let configured = ProjectUploadDirectory {
        source: Some(Source::AbsolutePath(
            destination.to_string_lossy().into_owned(),
        )),
    };
    projects
        .update_project(UpdateProjectRequest {
            project_id: "UP".into(),
            changes: Some(ProjectChanges {
                upload_directory: Some(configured.clone()),
                ..Default::default()
            }),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    let catalog = projects
        .list_projects(ListProjectsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert_eq!(catalog.projects[0].upload_directory, Some(configured));
    assert!(!destination.exists());
    let mut files = FileServiceClient::new(channel);
    let mut upload = UploadProjectFileRequest {
        project_id: "UP".into(),
        directory_path: Some(
            home.path()
                .join(".mimux/uploaded")
                .to_string_lossy()
                .into_owned(),
        ),
        file_name: "note.md".into(),
        data: b"outside".to_vec(),
        host: None,
    };
    let error = files.upload_project_file(upload.clone()).await.unwrap_err();
    assert_eq!(error.code(), Code::FailedPrecondition);
    assert_eq!(
        detail(&error).reason,
        ErrorReason::UploadDestinationChanged as i32
    );
    assert!(!destination.exists());
    upload.directory_path = Some(destination.to_string_lossy().into_owned());
    let uploaded = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(Path::new(&uploaded.path), destination.join("note.md"));
    assert!(!destination.join(".gitignore").exists());
    // Omitting the confirmation accepts the current destination.
    upload.directory_path = None;
    upload.file_name = "sketch.md".into();
    let unconfirmed = files
        .upload_project_file(upload.clone())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(Path::new(&unconfirmed.path), destination.join("sketch.md"));
    upload.host = Some("notebook".into());
    let unknown_host = files.upload_project_file(upload).await.unwrap_err();
    assert_eq!(unknown_host.code(), Code::InvalidArgument);
    let listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::ProjectUploads(
                ProjectDirectory {
                    project_id: "UP".into(),
                    path: destination.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries[0].name, "note.md");
    #[cfg(unix)]
    {
        let alias = workspace.path().join("inbox-alias");
        std::os::unix::fs::symlink(&destination, &alias).unwrap();
        let alias = alias.to_string_lossy().into_owned();
        projects
            .update_project(UpdateProjectRequest {
                project_id: "UP".into(),
                changes: Some(ProjectChanges {
                    upload_directory: Some(ProjectUploadDirectory {
                        source: Some(Source::AbsolutePath(alias.clone())),
                    }),
                    ..Default::default()
                }),
                acknowledged_warnings: Vec::new(),
            })
            .await
            .unwrap();
        let listing = files
            .list_directory(ListDirectoryRequest {
                target: Some(list_directory_request::Target::ProjectUploads(
                    ProjectDirectory {
                        project_id: "UP".into(),
                        path: alias.clone(),
                    },
                )),
                ..Default::default()
            })
            .await
            .unwrap()
            .into_inner()
            .directory
            .unwrap();
        assert_eq!(listing.path, alias);
        assert_eq!(listing.entries[0].name, "note.md");
    }
}
