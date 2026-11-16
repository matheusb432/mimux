//! Lists, searches, and reads files: hidden-file visibility, paging, highlighting, and Git-ignored
//! folders.

use super::*;

async fn verify_hidden_directory_pages(
    client: &mut FileServiceClient<Channel>,
    show_hidden_files: bool,
) {
    let request = ListDirectoryRequest {
        target: Some(list_directory_request::Target::Home(
            mimux_wire::pb::HomeDirectory {},
        )),
        page_size: 1,
        show_hidden_files,
        ..Default::default()
    };
    let first = client
        .list_directory(request.clone())
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        first.entries[0].name,
        if show_hidden_files {
            ".cache"
        } else {
            "needle.txt"
        }
    );
    let token = first.next_page_token.unwrap();
    let mismatch = client
        .list_directory(ListDirectoryRequest {
            page_token: Some(token.clone()),
            show_hidden_files: !show_hidden_files,
            ..request.clone()
        })
        .await
        .unwrap_err();
    assert_eq!(mismatch.code(), Code::InvalidArgument);
    let second = client
        .list_directory(ListDirectoryRequest {
            page_token: Some(token),
            ..request
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        second.entries[0].name,
        if show_hidden_files {
            ".needle.txt"
        } else {
            "second.txt"
        }
    );
}

async fn verify_hidden_search(client: &mut FileServiceClient<Channel>, show_hidden_files: bool) {
    for folder_only in [true, false] {
        let result = client
            .search_files(SearchFilesRequest {
                query: "needle".into(),
                target: Some(search_files_request::Target::Home(
                    mimux_wire::pb::HomeDirectory {},
                )),
                folder_only,
                show_hidden_files,
            })
            .await
            .unwrap()
            .into_inner();
        let mut paths = result
            .entries
            .iter()
            .map(|entry| entry.relative_path.as_str())
            .collect::<Vec<_>>();
        paths.sort_unstable();
        let expected = match (show_hidden_files, folder_only) {
            (false, _) => vec!["needle.txt"],
            (true, true) => vec![".needle.txt", "needle.txt"],
            (true, false) => vec![".cache/needle.txt", ".needle.txt", "needle.txt"],
        };
        assert_eq!(paths, expected);
    }
}

#[tokio::test]
async fn hidden_file_visibility_binds_directory_pages_and_search_traversal() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".cache")).unwrap();
    for name in [
        "needle.txt",
        "second.txt",
        ".needle.txt",
        ".cache/needle.txt",
        ".cache/.private.txt",
    ] {
        std::fs::write(home.path().join(name), "hidden fixture").unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);
    for show_hidden_files in [false, true] {
        verify_hidden_directory_pages(&mut client, show_hidden_files).await;
        verify_hidden_search(&mut client, show_hidden_files).await;
    }
    let directory = home.path().join(".cache").to_string_lossy().into_owned();
    let listing = client
        .list_directory(ListDirectoryRequest {
            target: Some(list_directory_request::Target::AbsolutePath(
                directory.clone(),
            )),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].name, "needle.txt");
    let search = client
        .search_files(SearchFilesRequest {
            query: "needle".into(),
            target: Some(search_files_request::Target::AbsolutePath(directory)),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(search.entries.len(), 1);
    assert_eq!(search.entries[0].relative_path, "needle.txt");
    let read = client
        .read_file(ReadFileRequest {
            path: home
                .path()
                .join(".needle.txt")
                .to_string_lossy()
                .into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read.data, b"hidden fixture");
}

#[tokio::test]
async fn read_file_highlights_only_supported_source() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let source = home.path().join("main.rs");
    let plain = home.path().join("notes.txt");
    for path in [&source, &plain] {
        std::fs::write(path, "fn main() {}\n").unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);

    let highlighted = client
        .read_file(ReadFileRequest {
            path: source.to_string_lossy().into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .syntax_highlight
        .unwrap();
    let plain = client
        .read_file(ReadFileRequest {
            path: plain.to_string_lossy().into_owned(),
            host: None,
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner();

    assert_eq!(highlighted.token_byte_gaps[0], 0);
    assert_eq!(highlighted.token_byte_lengths[0], 2);
    assert_eq!(
        highlighted.token_classes[0],
        i32::from(SyntaxTokenClass::Keyword)
    );
    assert_eq!(plain.syntax_highlight, None);
}

#[tokio::test]
async fn directory_pages_and_folder_search_cover_entries_beyond_the_first_page() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join(".entry-secret.txt"), "").unwrap();
    std::fs::create_dir(home.path().join(".entry-cache")).unwrap();
    std::fs::write(home.path().join(".entry-cache/entry-404.txt"), "").unwrap();
    for index in 0..405 {
        std::fs::write(home.path().join(format!("entry-{index:03}.txt")), "").unwrap();
    }
    std::fs::create_dir(home.path().join("child")).unwrap();
    std::fs::write(home.path().join("child/entry-404.txt"), "").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let mut client = FileServiceClient::new(connect(server.port()).await);
    let target = Some(list_directory_request::Target::Home(
        mimux_wire::pb::HomeDirectory {},
    ));
    let mut page_token = None;
    let mut names = Vec::new();
    for expected_size in [200, 200, 6] {
        let page = client
            .list_directory(ListDirectoryRequest {
                show_hidden_files: false,
                target: target.clone(),
                page_token,
                page_size: 0,
            })
            .await
            .unwrap()
            .into_inner()
            .directory
            .unwrap();
        assert_eq!(page.entries.len(), expected_size);
        names.extend(page.entries.into_iter().map(|entry| entry.name));
        page_token = page.next_page_token;
    }
    assert!(page_token.is_none());
    assert_eq!(names.len(), 406);
    assert_eq!(names[0], "child");
    assert_eq!(names[405], "entry-404.txt");
    assert_eq!(
        names
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        406
    );
    for (page_size, page_token) in [(501, None), (200, Some("broken".into()))] {
        let error = client
            .list_directory(ListDirectoryRequest {
                show_hidden_files: false,
                target: target.clone(),
                page_size,
                page_token,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), Code::InvalidArgument);
    }
    let search = client
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "entry-404.txt".into(),
            folder_only: true,
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(search.entries.len(), 1);
    assert_eq!(search.entries[0].relative_path, "entry-404.txt");
    assert_eq!(search.incomplete_reasons, Vec::<i32>::new());
    let partial = client
        .search_files(SearchFilesRequest {
            show_hidden_files: false,
            query: "entry".into(),
            folder_only: true,
            target: Some(search_files_request::Target::Home(
                mimux_wire::pb::HomeDirectory {},
            )),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(partial.entries.len(), 200);
    assert_eq!(
        partial.incomplete_reasons,
        [i32::from(
            mimux_wire::pb::SearchFilesIncompleteReason::ResultLimit
        )]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn list_directory_hides_directories_with_only_git_ignored_descendants() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let self_ignored = project.path().join("self-ignored");
    let proxy_ignored_leaf = project.path().join("proxy-ignored").join("leaf");
    let source = project.path().join("source");
    std::fs::create_dir(project.path().join(".git")).unwrap();
    std::fs::create_dir(&self_ignored).unwrap();
    std::fs::create_dir_all(&proxy_ignored_leaf).unwrap();
    std::fs::create_dir(&source).unwrap();
    std::fs::write(self_ignored.join(".gitignore"), "*\n").unwrap();
    std::fs::write(self_ignored.join("entry.bin"), "ignored\n").unwrap();
    std::fs::write(proxy_ignored_leaf.join(".gitignore"), "*\n").unwrap();
    std::fs::write(proxy_ignored_leaf.join("entry.bin"), "ignored\n").unwrap();
    std::fs::write(source.join("main.rs"), "visible\n").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_hermetic_server(port, home.path(), workspace.path())
    });
    let channel = connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "IGN",
            "ignore fixture",
            project.path(),
            "ignore_fixture",
        )))
        .await
        .unwrap();

    let listing = FileServiceClient::new(channel)
        .list_directory(ListDirectoryRequest {
            show_hidden_files: false,
            target: Some(list_directory_request::Target::Project(ProjectDirectory {
                project_id: "IGN".to_owned(),
                path: project.path().to_string_lossy().into_owned(),
            })),
            ..Default::default()
        })
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();

    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["source"]
    );
}
