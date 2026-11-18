use std::time::Duration;

use gtl_infra::testing::TestRepository;
use gtl_models::{
    git::{AheadBehind, CommitCount, GitHead},
    projects::branches::{CheckoutHead, ProjectBranches, ProjectCheckout, RemoteDivergence},
    repository::status::StatusChanges,
};
use gtl_wire::{
    proto::project_branches::decode_snapshot,
    v1::{self, project_service_client::ProjectServiceClient},
};
use serial_test::serial;
use tonic::Streaming;

use super::{ServerHarness, TestResult};
use crate::GitPeers;

const WATCH_DEADLINE: Duration = Duration::from_secs(20);

fn counts(ahead: u64, behind: u64) -> RemoteDivergence {
    RemoteDivergence::Counted(AheadBehind {
        ahead: CommitCount::new(ahead),
        behind: CommitCount::new(behind),
    })
}

/// The project's branches once `matches` accepts them, from the snapshots the watch sends.
async fn await_project(
    stream: &mut Streaming<v1::WatchProjectBranchesResponse>,
    id: &str,
    matches: impl Fn(&ProjectBranches) -> bool,
) -> TestResult<ProjectBranches> {
    let deadline = tokio::time::Instant::now() + WATCH_DEADLINE;
    let mut last = None;
    loop {
        let response = tokio::time::timeout_at(deadline, stream.message())
            .await
            .map_err(|_| format!("the watch never showed the expected {id}; last: {last:?}"))??
            .ok_or("the watch ended")?;
        let project = decode_snapshot(response)?
            .into_projects()
            .into_iter()
            .find(|project| project.id.as_ref() == id);
        match project {
            Some(project) if matches(&project) => return Ok(project),
            Some(project) => last = Some(project),
            None => {}
        }
    }
}

fn remote_divergences(project: &ProjectBranches) -> Vec<(String, RemoteDivergence)> {
    match &project.checkout {
        ProjectCheckout::Present {
            head: CheckoutHead::Branch { remotes, .. },
            ..
        } => remotes
            .iter()
            .map(|remote| (remote.remote.to_string(), remote.divergence))
            .collect(),
        _ => Vec::new(),
    }
}

#[tokio::test]
#[serial(server_tracing)]
async fn the_watch_compares_branches_with_github_and_the_other_box_and_push_catches_up()
-> TestResult {
    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(directory.path().join("projects").join("branchy"));
    repository.commit_all("base");
    repository.add_bare_origin(directory.path().join("origin.git"));
    let peer = TestRepository::init_bare(directory.path().join("gus.git"));
    repository.git(&["remote", "add", "gus", peer.path().to_str().ok_or("path")?]);
    repository.git(&["push", "-q", "gus", "main"]);
    let elsewhere = TestRepository::init(directory.path().join("elsewhere"));
    elsewhere.git(&["pull", "-q", peer.path().to_str().ok_or("path")?, "main"]);
    elsewhere.commit_all("on the other box");
    elsewhere.git(&["push", "-q", peer.path().to_str().ok_or("path")?, "main"]);
    repository.git(&["fetch", "-q", "gus"]);
    repository.commit_all("first");
    repository.commit_all("second");
    repository.write("notes.txt", "draft\n");
    let worktree_path = directory.path().join("projects").join("branchy-feature");
    repository.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "feature",
        worktree_path.to_str().ok_or("path")?,
    ]);
    let worktree = TestRepository::open(&worktree_path);
    worktree.git(&["commit", "-q", "--allow-empty", "-m", "agent work"]);

    let server =
        ServerHarness::start_with_peers(directory.path(), None, GitPeers::from_box_names(["gus"]))
            .await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    projects
        .create_project(v1::CreateProjectRequest {
            project_id: "BRN".into(),
            project: Some(v1::ProjectCreation {
                title: "branchy".into(),
                source: Some(v1::ProjectSource {
                    source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                        path: repository.path().to_string_lossy().into_owned(),
                    })),
                }),
                git_remote: None,
                color: None,
                groups: Vec::new(),
                include_in_full_export: None,
            }),
        })
        .await?;
    let mut stream = projects
        .watch_project_branches(v1::WatchProjectBranchesRequest {})
        .await?
        .into_inner();

    let project = await_project(&mut stream, "BRN", |project| {
        matches!(
            &project.checkout,
            ProjectCheckout::Present {
                linked: Some(_),
                changes: StatusChanges::Changed { .. },
                ..
            }
        ) && remote_divergences(project).len() == 2
    })
    .await?;
    assert_eq!(
        remote_divergences(&project),
        vec![
            ("origin".to_owned(), counts(2, 0)),
            ("gus".to_owned(), counts(2, 1))
        ]
    );
    let ProjectCheckout::Present {
        head: CheckoutHead::Branch { name, .. },
        linked: Some(linked),
        ..
    } = &project.checkout
    else {
        return Err(format!("unexpected checkout: {project:?}").into());
    };
    assert_eq!(name.as_ref(), "main");
    assert_eq!(linked.comparison.as_ref(), "main");
    assert_eq!(linked.worktrees.len(), 1);
    assert_eq!(
        linked.worktrees[0].head,
        Some(GitHead::try_from("feature".to_owned())?)
    );
    assert_eq!(
        linked.worktrees[0].divergence,
        Some(AheadBehind {
            ahead: CommitCount::new(1),
            behind: CommitCount::new(0),
        })
    );

    let pushed = projects
        .push_project_branch(v1::PushProjectBranchRequest {
            project_id: "BRN".into(),
        })
        .await?
        .into_inner()
        .result
        .ok_or("push result")?;
    assert_eq!(
        pushed.status,
        v1::RepositorySyncStatus::Pushed as i32,
        "{pushed:?}"
    );
    let project = await_project(&mut stream, "BRN", |project| {
        remote_divergences(project).first() == Some(&("origin".to_owned(), counts(0, 0)))
    })
    .await?;
    assert_eq!(
        remote_divergences(&project)[1],
        ("gus".to_owned(), counts(2, 1))
    );

    let missing = projects
        .push_project_branch(v1::PushProjectBranchRequest {
            project_id: "NOPE".into(),
        })
        .await;
    assert_eq!(
        missing.err().map(|status| status.code()),
        Some(tonic::Code::NotFound)
    );
    drop(stream);
    server.stop().await?;
    Ok(())
}
