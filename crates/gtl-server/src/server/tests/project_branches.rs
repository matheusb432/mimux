use std::{path::Path, sync::Arc, time::Duration};

use gtl_infra::testing::{LocalPeerCheckouts, TestRepository};
use gtl_models::{
    git::{AheadBehind, CommitCount, GitHead, RemoteName},
    projects::branches::{
        CheckoutHead, PeerSync, ProjectBranches, ProjectCheckout, RemoteDivergence, RemotePeerSync,
    },
    repository::{
        status::StatusChanges,
        worktree_status::{BaseDivergence, UpstreamDivergence},
    },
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
/// Well inside the status monitor's poll interval, so only the push itself can show its result.
const PUSHED_WATCH_DEADLINE: Duration = Duration::from_secs(10);

fn counts(ahead: u64, behind: u64) -> RemoteDivergence {
    RemoteDivergence::Counted(AheadBehind {
        ahead: CommitCount::new(ahead),
        behind: CommitCount::new(behind),
    })
}

async fn create_project(
    projects: &mut ProjectServiceClient<tonic::transport::Channel>,
    id: &str,
    title: &str,
    path: &Path,
) -> TestResult {
    projects
        .create_project(v1::CreateProjectRequest {
            project_id: id.into(),
            project: Some(v1::ProjectCreation {
                title: title.into(),
                source: Some(v1::ProjectSource {
                    source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                        path: path.to_string_lossy().into_owned(),
                    })),
                }),
                git_remote: None,
                color: None,
                groups: Vec::new(),
                include_in_full_export: None,
            }),
        })
        .await?;
    Ok(())
}

/// The project's branches once `matches` accepts them, from the snapshots the watch sends.
async fn await_project(
    stream: &mut Streaming<v1::WatchProjectBranchesResponse>,
    id: &str,
    matches: impl Fn(&ProjectBranches) -> bool,
) -> TestResult<ProjectBranches> {
    await_project_within(stream, id, WATCH_DEADLINE, matches).await
}

async fn await_project_within(
    stream: &mut Streaming<v1::WatchProjectBranchesResponse>,
    id: &str,
    within: Duration,
    matches: impl Fn(&ProjectBranches) -> bool,
) -> TestResult<ProjectBranches> {
    let deadline = tokio::time::Instant::now() + within;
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
    create_project(&mut projects, "BRN", "branchy", repository.path()).await?;
    let mut stream = projects
        .watch_project_branches(v1::WatchProjectBranchesRequest::default())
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
    assert_eq!(linked.base.label(), "main");
    assert_eq!(linked.worktrees.len(), 1);
    assert_eq!(
        linked.worktrees[0].head,
        Some(GitHead::try_from("feature".to_owned())?)
    );
    assert_eq!(
        linked.worktrees[0].base,
        BaseDivergence::Counted(AheadBehind {
            ahead: CommitCount::new(1),
            behind: CommitCount::new(0),
        })
    );
    assert_eq!(
        linked.worktrees[0].upstream,
        UpstreamDivergence::NoUpstream {
            local_only: CommitCount::new(3),
        }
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

#[tokio::test]
#[serial(server_tracing)]
async fn a_push_shows_in_the_watch_before_the_status_monitor_reads_the_checkout_again() -> TestResult
{
    let directory = tempfile::tempdir()?;
    let repository = TestRepository::init(directory.path().join("projects").join("polled"));
    repository.commit_all("base");
    repository.add_bare_origin(directory.path().join("origin.git"));
    repository.commit_all("ahead");
    for index in 0..2_100 {
        std::fs::create_dir(repository.path().join(format!("source-{index}")))?;
    }
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    create_project(&mut projects, "POL", "polled", repository.path()).await?;
    let mut stream = projects
        .watch_project_branches(v1::WatchProjectBranchesRequest::default())
        .await?
        .into_inner();
    await_project(&mut stream, "POL", |project| {
        remote_divergences(project) == [("origin".to_owned(), counts(1, 0))]
    })
    .await?;
    assert_eq!(
        server.project_status_observations().1,
        0,
        "the checkout must be too large to watch, so its status is only polled"
    );

    let pushed = projects
        .push_project_branch(v1::PushProjectBranchRequest {
            project_id: "POL".into(),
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
    await_project_within(&mut stream, "POL", PUSHED_WATCH_DEADLINE, |project| {
        remote_divergences(project) == [("origin".to_owned(), counts(0, 0))]
    })
    .await?;
    drop(stream);
    server.stop().await?;
    Ok(())
}

/// A project checked out here and, one commit ahead, on the `tower` box below `tower_root`.
fn checkout_behind_tower(
    projects: &Path,
    tower_root: &Path,
    name: &str,
) -> (TestRepository, TestRepository) {
    let local = TestRepository::init(projects.join(name));
    local.commit_all("base");
    let tower = TestRepository::init(LocalPeerCheckouts::checkout_below(tower_root, local.path()));
    tower.git(&[
        "pull",
        "-q",
        local.path().to_str().unwrap_or_default(),
        "main",
    ]);
    tower.commit_all("landed on the tower");
    (local, tower)
}

fn peer_syncs(project: &ProjectBranches) -> Vec<RemotePeerSync> {
    project.checkout.peer_syncs()
}

#[tokio::test]
#[serial(server_tracing)]
async fn a_fetch_round_converges_box_remotes_and_fast_forwards_only_clean_checkouts_behind_a_peer()
-> TestResult {
    let directory = tempfile::tempdir()?;
    let projects = directory.path().join("projects");
    let tower_root = directory.path().join("tower");
    let gus_root = directory.path().join("gus");
    let (clean, clean_on_tower) = checkout_behind_tower(&projects, &tower_root, "clean");
    let (dirty, dirty_on_tower) = checkout_behind_tower(&projects, &tower_root, "dirty");
    dirty.write("draft.txt", "unsaved\n");
    let dirty_head = dirty.git(&["rev-parse", "HEAD"]);
    let (diverged, _) = checkout_behind_tower(&projects, &tower_root, "diverged");
    let diverged_head = diverged.commit_all("only on this box");
    let solo = TestRepository::init(projects.join("solo"));
    solo.commit_all("base");
    let clean_on_gus =
        TestRepository::init(LocalPeerCheckouts::checkout_below(&gus_root, clean.path()));
    clean_on_gus.git(&["pull", "-q", clean.path().to_str().ok_or("path")?, "main"]);

    let tower = RemoteName::try_new("tower")?;
    let gus = RemoteName::try_new("gus")?;
    let server = ServerHarness::start_with_peer_checkouts(
        directory.path(),
        None,
        GitPeers::from_box_names(["tower", "gus"]).with_upstream(Some("tower")),
        Arc::new(LocalPeerCheckouts::new([
            (tower.clone(), tower_root.clone()),
            (gus.clone(), gus_root.clone()),
        ])),
        Arc::default(),
        true,
    )
    .await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    for (id, repository) in [
        ("CLN", &clean),
        ("DRT", &dirty),
        ("DIV", &diverged),
        ("SOL", &solo),
    ] {
        let title = repository
            .path()
            .file_name()
            .ok_or("name")?
            .to_string_lossy();
        create_project(&mut client, id, &title, repository.path()).await?;
    }

    client
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: "CLN".into(),
            enabled: Some(false),
        })
        .await?;
    server.run_fetch_round().await;
    assert_eq!(clean.git(&["remote"]), "");
    client
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: "CLN".into(),
            enabled: None,
        })
        .await?;
    server.run_fetch_round().await;

    let peer_url = |root: &Path, repository: &TestRepository| {
        LocalPeerCheckouts::checkout_below(root, repository.path())
            .to_string_lossy()
            .into_owned()
    };
    for repository in [&clean, &dirty, &diverged] {
        assert_eq!(
            repository.git(&["config", "--local", "remote.tower.url"]),
            peer_url(&tower_root, repository)
        );
        assert_eq!(
            repository.git(&["config", "--local", "receive.denyCurrentBranch"]),
            "updateInstead"
        );
        assert_eq!(
            repository.git(&["config", "--local", "branch.main.remote"]),
            "tower"
        );
        assert_eq!(
            repository.git(&["config", "--local", "branch.main.merge"]),
            "refs/heads/main"
        );
    }
    assert_eq!(
        clean.git(&["config", "--local", "remote.gus.url"]),
        peer_url(&gus_root, &clean)
    );
    assert_eq!(
        dirty.git(&["remote"]),
        "tower",
        "only peers holding it get a remote"
    );
    assert_eq!(solo.git(&["remote"]), "", "no peer holds it");

    assert_eq!(
        clean.git(&["rev-parse", "HEAD"]),
        clean_on_tower.git(&["rev-parse", "HEAD"])
    );
    assert_eq!(dirty.git(&["rev-parse", "HEAD"]), dirty_head);
    assert!(dirty.path().join("draft.txt").exists());
    assert_eq!(diverged.git(&["rev-parse", "HEAD"]), diverged_head);

    let mut stream = client
        .watch_project_branches(v1::WatchProjectBranchesRequest::default())
        .await?
        .into_inner();
    let one = CommitCount::new(1);
    let expected = [
        (
            "CLN",
            vec![
                RemotePeerSync {
                    remote: tower.clone(),
                    sync: PeerSync::Idle,
                },
                RemotePeerSync {
                    remote: gus.clone(),
                    sync: PeerSync::Idle,
                },
            ],
        ),
        (
            "DRT",
            vec![RemotePeerSync {
                remote: tower.clone(),
                sync: PeerSync::HeldByChanges { behind: one },
            }],
        ),
        (
            "DIV",
            vec![RemotePeerSync {
                remote: tower.clone(),
                sync: PeerSync::HeldByDivergence {
                    ahead: one,
                    behind: one,
                },
            }],
        ),
    ];
    let deadline = tokio::time::Instant::now() + WATCH_DEADLINE;
    let mut last = Vec::new();
    while last != expected {
        let response = tokio::time::timeout_at(deadline, stream.message())
            .await
            .map_err(|_| format!("the watch never showed the expected syncs; last: {last:?}"))??
            .ok_or("the watch ended")?;
        let snapshot = decode_snapshot(response)?;
        last = expected
            .iter()
            .filter_map(|(id, _)| {
                let project = snapshot
                    .projects()
                    .iter()
                    .find(|project| project.id.as_ref() == *id)?;
                Some((*id, peer_syncs(project)))
            })
            .collect();
    }
    drop(stream);

    dirty_on_tower.git(&["branch", "-m", "replacement"]);
    std::fs::remove_file(dirty.path().join("draft.txt"))?;
    server.run_fetch_round().await;
    assert_eq!(
        dirty.git(&["rev-parse", "HEAD"]),
        dirty_head,
        "a cached tip cannot stand in for a deleted peer branch"
    );

    dirty_on_tower.git(&["branch", "-m", "main"]);
    dirty_on_tower.git(&["branch", "another"]);
    dirty.git(&[
        "config",
        "--add",
        "remote.tower.fetch",
        "refs/heads/missing:refs/remotes/tower/missing",
    ]);
    server.run_fetch_round().await;
    assert_eq!(
        dirty.git(&["rev-parse", "HEAD"]),
        dirty_head,
        "a failed fetch holds the checkout even with a matching cached tip"
    );
    dirty.git(&["config", "--unset", "remote.tower.fetch", "missing"]);

    dirty.git(&["branch", "tower/main"]);
    server.run_fetch_round().await;
    assert_eq!(
        dirty.git(&["rev-parse", "HEAD"]),
        dirty_on_tower.git(&["rev-parse", "HEAD"]),
        "a local branch cannot shadow the peer's branch"
    );

    dirty.write(".git/info/exclude", "settings.local\n");
    dirty.write("settings.local", "private");
    dirty_on_tower.write("settings.local", "shared");
    dirty_on_tower.commit_all("start tracking settings");
    let previous = dirty.git(&["rev-parse", "HEAD"]);
    server.run_fetch_round().await;
    assert_eq!(dirty.git(&["rev-parse", "HEAD"]), previous);
    assert_eq!(
        std::fs::read_to_string(dirty.path().join("settings.local"))?,
        "private"
    );
    server.stop().await?;
    Ok(())
}

#[tokio::test]
#[serial(server_tracing)]
async fn a_fetch_round_fetches_a_peer_only_while_its_copy_holds_something_new_and_never_one_that_does_not_answer()
-> TestResult {
    let directory = tempfile::tempdir()?;
    let projects = directory.path().join("projects");
    let tower_root = directory.path().join("tower");
    let (local, on_tower) = checkout_behind_tower(&projects, &tower_root, "shared");
    let on_gus = TestRepository::init(directory.path().join("gus-copy"));
    on_gus.commit_all("only on the gus");
    local.git(&[
        "remote",
        "add",
        "gus",
        on_gus.path().to_str().ok_or("path")?,
    ]);
    let server = ServerHarness::start_with_peer_checkouts(
        directory.path(),
        None,
        GitPeers::from_box_names(["tower", "gus"]),
        Arc::new(LocalPeerCheckouts::new([(
            RemoteName::try_new("tower")?,
            tower_root.clone(),
        )])),
        Arc::default(),
        false,
    )
    .await?;
    let mut client = ProjectServiceClient::new(server.native_channel());
    create_project(&mut client, "SHR", "shared", local.path()).await?;
    let head = |repository: &TestRepository| repository.git(&["rev-parse", "HEAD"]);
    // Git writes this file on each fetch, and the checkout has no `origin` to fetch.
    let fetch_record = local.path().join(".git/FETCH_HEAD");

    let mut stream = client
        .watch_project_branches(v1::WatchProjectBranchesRequest::default())
        .await?
        .into_inner();
    let inherited = await_project(&mut stream, "SHR", |_| true).await?;
    assert_eq!(inherited.box_sync, None);
    assert!(!inherited.box_sync_default);

    let original = head(&local);
    server.run_fetch_round().await;
    assert_eq!(head(&local), original);
    assert_eq!(local.git(&["remote"]), "gus");
    assert!(!fetch_record.exists());

    client
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: "SHR".into(),
            enabled: Some(true),
        })
        .await?;
    await_project(&mut stream, "SHR", |project| project.box_sync == Some(true)).await?;
    server.run_fetch_round().await;
    assert_eq!(head(&local), head(&on_tower));
    assert_eq!(
        local.git(&["for-each-ref", "refs/remotes/gus"]),
        "",
        "a box that does not answer the probe is not fetched from"
    );

    std::fs::remove_file(&fetch_record)?;
    server.run_fetch_round().await;
    assert!(
        !fetch_record.exists(),
        "the tower's copy holds nothing this box has not fetched"
    );

    let previous = head(&local);
    client
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: "SHR".into(),
            enabled: None,
        })
        .await?;
    await_project(&mut stream, "SHR", |project| project.box_sync.is_none()).await?;
    drop(stream);
    let landed = on_tower.commit_all("landed later");
    server.run_fetch_round().await;
    assert_eq!(head(&local), previous);
    assert!(!fetch_record.exists());
    client
        .update_project_box_sync(v1::UpdateProjectBoxSyncRequest {
            project_id: "SHR".into(),
            enabled: Some(true),
        })
        .await?;
    server.run_fetch_round().await;
    assert_eq!(head(&local), landed);
    server.stop().await?;
    Ok(())
}

/// The project IDs of the first snapshot the watch sends that lists `expected`.
async fn await_ids(
    stream: &mut Streaming<v1::WatchProjectBranchesResponse>,
    expected: &[&str],
) -> TestResult {
    let deadline = tokio::time::Instant::now() + WATCH_DEADLINE;
    let mut last = None;
    loop {
        let response = tokio::time::timeout_at(deadline, stream.message())
            .await
            .map_err(|_| format!("the watch never listed {expected:?}; last: {last:?}"))??
            .ok_or("the watch ended")?;
        let ids = response
            .projects
            .into_iter()
            .map(|project| project.project_id)
            .collect::<Vec<_>>();
        if ids == expected {
            return Ok(());
        }
        last = Some(ids);
    }
}

#[tokio::test]
#[serial(server_tracing)]
async fn the_watch_covers_the_default_scope_unless_the_request_asks_for_all() -> TestResult {
    use gtl_models::{
        failure::{Failure, ProjectFailure},
        projects::{catalogue::ProjectId, scope::ProjectScope},
    };
    use gtl_wire::proto::failure::{StatusFailure, decode_status};
    use v1::ProjectScopeFilter;

    let directory = tempfile::tempdir()?;
    let server = ServerHarness::start(directory.path(), None).await?;
    let mut projects = ProjectServiceClient::new(server.native_channel());
    for (id, title) in [("API", "api"), ("DOCS", "docs"), ("WEB", "web")] {
        create_project(&mut projects, id, title, &directory.path().join(title)).await?;
    }
    server
        .project_catalogue()
        .set_default_scope(Some(ProjectScope::try_new(vec![
            ProjectId::try_new("WEB")?,
            ProjectId::try_new("API")?,
        ])?));
    let mut watch = async |filter: ProjectScopeFilter| {
        projects
            .watch_project_branches(v1::WatchProjectBranchesRequest {
                scope_filter: filter.into(),
            })
            .await
            .map(tonic::Response::into_inner)
    };
    let mut unspecified = watch(ProjectScopeFilter::Unspecified).await?;
    await_ids(&mut unspecified, &["API", "WEB"]).await?;
    let mut all = watch(ProjectScopeFilter::All).await?;
    await_ids(&mut all, &["API", "DOCS", "WEB"]).await?;

    server.project_catalogue().set_default_scope(None);
    let mut scope_only = watch(ProjectScopeFilter::DefaultScopeOnly).await?;
    await_ids(&mut unspecified, &["API", "DOCS", "WEB"]).await?;
    let failure = loop {
        match tokio::time::timeout(WATCH_DEADLINE, scope_only.message()).await? {
            Ok(Some(_)) => {}
            Ok(None) => return Err("the scope-only watch ended without failing".into()),
            Err(status) => break status,
        }
    };
    assert!(matches!(
        decode_status(&failure),
        StatusFailure::Decoded(Failure::Project(ProjectFailure::ScopeUnset))
    ));
    drop((unspecified, all, scope_only));
    server.stop().await?;
    Ok(())
}
