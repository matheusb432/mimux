//! Covers the file service: uploads, reads, listings, and searches, with and without a project's
//! ignore rules.

use super::*;

#[tokio::test(flavor = "multi_thread")]
#[expect(
    clippy::too_many_lines,
    reason = "one server exercises every file RPC, including project-scoped listings and searches"
)]
async fn file_service_rpcs_upload_read_list_and_search() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let upload_directory = home.path().join("uploads");
    std::fs::create_dir(&upload_directory).unwrap();
    let project_one_directory = home.path().join("one");
    std::fs::create_dir(&project_one_directory).unwrap();
    std::fs::create_dir(project_one_directory.join(".git")).unwrap();
    std::fs::create_dir(project_one_directory.join("target")).unwrap();
    std::fs::create_dir(project_one_directory.join("source")).unwrap();
    std::fs::write(
        project_one_directory.join(".gitignore"),
        "target/\n*.log\n.ignored.env\n",
    )
    .unwrap();
    std::fs::write(project_one_directory.join("source/.gitignore"), "*.tmp\n").unwrap();
    std::fs::write(project_one_directory.join("source/hidden.tmp"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join("debug.log"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join(".ignored.env"), "ignored\n").unwrap();
    std::fs::write(project_one_directory.join("visible.rs"), "visible\n").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;

    let mut files = FileServiceClient::new(channel.clone())
        .max_decoding_message_size(101 * 1024 * 1024)
        .max_encoding_message_size(101 * 1024 * 1024);
    let constraints = files
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(constraints.size_bytes_max > 0);
    let uploaded = files
        .upload_file(UploadFileRequest {
            directory_path: upload_directory.to_string_lossy().into_owned(),
            file_name: "video.MOV".to_owned(),
            data: b"gRPC file body".to_vec(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(uploaded.size_bytes, 14);
    let read = files
        .read_file(ReadFileRequest {
            path: uploaded.path,
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read.data, b"gRPC file body");
    let listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                upload_directory.to_string_lossy().into_owned(),
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 1);
    let relative_path = files
        .read_file(ReadFileRequest {
            path: "notes.txt".to_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(relative_path.code(), Code::InvalidArgument);
    assert_eq!(
        detail(&relative_path).reason(),
        ErrorReason::PathMustBeAbsolute
    );

    let mut projects = ProjectServiceClient::new(channel);
    create_projects_one_and_two(&mut projects, home.path()).await;
    let filtered_listing = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: true,
            target: Some(list_directory_request::Target::Project(
                mimux_wire::pb::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    let filtered_names = filtered_listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert!(filtered_names.contains(&".gitignore"));
    assert!(!filtered_names.contains(&".git"));
    assert!(!filtered_names.contains(&"target"));
    assert!(!filtered_names.contains(&"debug.log"));
    assert!(filtered_names.contains(&"visible.rs"));
    let recursive = files
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "VIS RS".to_owned(),
            target: Some(search_files_request::Target::Project(ProjectDirectory {
                project_id: "ONE".to_owned(),
                path: project_one_directory.to_string_lossy().into_owned(),
            })),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(recursive.entries.len(), 1);
    assert!(recursive.entries[0].relative_path.ends_with("visible.rs"));
    let root = &recursive.roots[recursive.entries[0].root_index as usize];
    assert_eq!(root.project_id.as_deref(), Some("ONE"));
    assert_eq!(recursive.incomplete_reasons, Vec::<i32>::new());
    for ignored_query in ["target", "hidden", "ignored.env"] {
        let ignored = files
            .search_files(SearchFilesRequest {
                query: ignored_query.to_owned(),
                show_hidden_files: true,
                target: Some(search_files_request::Target::Project(ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                })),
                ..Default::default()
            })
            .await
            .unwrap()
            .into_inner();
        assert_eq!(
            ignored.entries,
            Vec::<mimux_wire::pb::SearchFileEntry>::new()
        );
        assert_eq!(ignored.incomplete_reasons, Vec::<i32>::new());
    }
    let blank_search = files
        .search_files(SearchFilesRequest {
            query: "   ".to_owned(),
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
            ..Default::default()
        })
        .await
        .unwrap_err();
    assert_eq!(blank_search.code(), Code::InvalidArgument);
    let absolute_listing = files
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                project_one_directory.to_string_lossy().into_owned(),
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(
        absolute_listing
            .entries
            .iter()
            .any(|entry| entry.name == "debug.log")
    );
    projects
        .update_project(UpdateProjectRequest {
            project_id: "ONE".to_owned(),
            changes: Some(ProjectChanges {
                file_ignore_mode: Some(mimux_wire::pb::ProjectFileIgnoreMode::ShowAll.into()),
                ..ProjectChanges::default()
            }),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    let unfiltered_project_listing = files
        .list_directory(ListDirectoryRequest {
            show_hidden_files: true,
            target: Some(list_directory_request::Target::Project(
                mimux_wire::pb::ProjectDirectory {
                    project_id: "ONE".to_owned(),
                    path: project_one_directory.to_string_lossy().into_owned(),
                },
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert!(
        unfiltered_project_listing
            .entries
            .iter()
            .any(|entry| entry.name == ".git")
    );
    assert!(
        unfiltered_project_listing
            .entries
            .iter()
            .any(|entry| entry.name == "debug.log")
    );
}
