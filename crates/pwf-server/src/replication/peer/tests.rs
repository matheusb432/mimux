use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use pwf_application::replication::{
    get_replica_state::{self, GetReplicaState},
    merge::MergeOutcome,
    merge_peer_replica::{self, MergePeerReplica},
};
use pwf_infra::user_settings::TomlSettingsStore;
use pwf_models::{change::BoxName, project::HomeDirectory, replication::ReplicationConfig};
use pwf_wire::{
    pb,
    replication::{ReplicaEntries, ReplicaState},
};
use tokio::sync::{mpsc, watch};

use super::{Follower, Reported};
use crate::{AppState, replication::ReplicationTiming};

struct Fixture {
    root: tempfile::TempDir,
    follower: Follower,
    _shutdown: watch::Sender<bool>,
}

async fn fixture() -> anyhow::Result<Fixture> {
    let root = tempfile::tempdir()?;
    let database = root.path().join("pwf.sqlite3");
    pwf_migrator::run(&database).await?;
    let peer = BoxName::try_new("desktop")?;
    let config = Arc::new(ReplicationConfig::try_new(
        BoxName::try_new("gus")?,
        root.path().join("peers"),
        vec![peer.clone()],
        Some(peer.clone()),
    )?);
    let timing = ReplicationTiming {
        heartbeat: Duration::from_secs(60),
        ..ReplicationTiming::default()
    };
    let state = AppState::new(
        pwf_infra::database::build_pool(&database).await?,
        HomeDirectory::new(root.path().to_path_buf()),
        TomlSettingsStore::new(Some(root.path().join("config.toml"))),
    )
    .with_replication((*config).clone())
    .with_replication_timing(timing);
    let (shutdown, receiver) = watch::channel(false);
    Ok(Fixture {
        root,
        follower: Follower {
            state,
            config,
            peer,
            timing,
            shutdown: receiver,
            reported: Reported::Nothing,
            rejections: BTreeSet::new(),
            reported_seed_wait: false,
        },
        _shutdown: shutdown,
    })
}

fn empty_peer(follower: &Follower) -> ReplicaState {
    ReplicaState {
        box_name: follower.peer.clone(),
        seed_pending: false,
        entries: ReplicaEntries::default(),
        task_sequences: BTreeMap::new(),
    }
}

async fn served(follower: &Follower) -> anyhow::Result<ReplicaState> {
    Ok(get_replica_state::execute(
        GetReplicaState {
            requester: &follower.peer,
            config: Some(&follower.config),
        },
        &follower.state.replica,
    )
    .await?)
}

async fn merge(follower: &Follower, peer: &ReplicaState) -> anyhow::Result<MergeOutcome> {
    let _mutation_guard = follower.state.mutations.lock().await;
    Ok(merge_peer_replica::execute(
        MergePeerReplica {
            peer: &follower.peer,
            state: peer,
            config: &follower.config,
        },
        &follower.state.replica,
    )
    .await?)
}

async fn notice(
    events: &mut mpsc::Receiver<Result<pb::WatchReplicaChangesResponse, tonic::Status>>,
) -> anyhow::Result<pb::watch_replica_changes_response::Event> {
    tokio::time::timeout(Duration::from_secs(2), events.recv())
        .await?
        .context("replica watch ended")??
        .event
        .context("replica watch omitted its event")
}

/// Opens the follower's own change stream past its opening heartbeat and empty claim list.
async fn opened_watch(
    follower: &Follower,
) -> anyhow::Result<mpsc::Receiver<Result<pb::WatchReplicaChangesResponse, tonic::Status>>> {
    let mut events = crate::replication::watch(&follower.state.replica_hub)?;
    assert!(matches!(
        notice(&mut events).await?,
        pb::watch_replica_changes_response::Event::Heartbeat(_)
    ));
    assert!(matches!(
        notice(&mut events).await?,
        pb::watch_replica_changes_response::Event::Claims(claims) if claims.claims.is_empty()
    ));
    Ok(events)
}

async fn register_project(fixture: &Fixture, id: &str) -> anyhow::Result<()> {
    let directory = fixture.root.path().join(id);
    fs::create_dir(&directory)?;
    sqlx::query(
        "INSERT INTO projects (id, title, tasks_kind, tasks_path, last_task_number)
        VALUES (?, 'foo', 'directory', ?, 1)",
    )
    .bind(id)
    .bind(
        directory
            .to_str()
            .context("task directory is not Unicode")?,
    )
    .execute(&fixture.follower.state.pool)
    .await?;
    Ok(())
}

#[tokio::test]
async fn completing_an_empty_seed_sync_notifies_after_the_served_flag_changes() -> anyhow::Result<()>
{
    let mut fixture = fixture().await?;
    let before = served(&fixture.follower).await?;
    assert!(before.seed_pending);
    let mut events = opened_watch(&fixture.follower).await?;

    let outcome = merge(&fixture.follower, &empty_peer(&fixture.follower)).await?;
    assert_eq!(
        (
            outcome.adopted,
            outcome.dropped,
            outcome.raised_task_sequences
        ),
        (0, 0, 0)
    );
    assert!(outcome.first_sync);
    fixture.follower.apply(outcome);
    let mut expected = before;
    expected.seed_pending = false;
    assert_eq!(served(&fixture.follower).await?, expected);
    assert!(matches!(
        notice(&mut events).await?,
        pb::watch_replica_changes_response::Event::Changed(_)
    ));
    drop(events);
    fixture.follower.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn counter_only_merges_notify_and_identical_repeats_stay_quiet() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    let outcome = merge(&fixture.follower, &empty_peer(&fixture.follower)).await?;
    fixture.follower.apply(outcome);
    register_project(&fixture, "FOO").await?;
    let before = served(&fixture.follower).await?;
    let mut peer = before.clone();
    peer.box_name = fixture.follower.peer.clone();
    peer.task_sequences.insert("FOO".parse()?, 42);
    let mut events = opened_watch(&fixture.follower).await?;

    let outcome = merge(&fixture.follower, &peer).await?;
    assert_eq!(
        (
            outcome.adopted,
            outcome.dropped,
            outcome.raised_task_sequences
        ),
        (0, 0, 1)
    );
    assert!(!outcome.first_sync);
    fixture.follower.apply(outcome);
    let mut expected = before;
    expected.task_sequences.insert("FOO".parse()?, 42);
    assert_eq!(served(&fixture.follower).await?, expected);
    assert!(matches!(
        notice(&mut events).await?,
        pb::watch_replica_changes_response::Event::Changed(_)
    ));

    let repeated = merge(&fixture.follower, &peer).await?;
    assert_eq!(repeated, MergeOutcome::default());
    fixture.follower.apply(repeated);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), events.recv())
            .await
            .is_err()
    );
    drop(events);
    fixture.follower.state.pool.close().await;
    Ok(())
}

#[tokio::test]
async fn rejected_project_counters_do_not_announce_unchanged_served_state() -> anyhow::Result<()> {
    let mut fixture = fixture().await?;
    let outcome = merge(&fixture.follower, &empty_peer(&fixture.follower)).await?;
    fixture.follower.apply(outcome);
    register_project(&fixture, "FOO").await?;
    let before = served(&fixture.follower).await?;
    let mut peer = before.clone();
    peer.box_name = fixture.follower.peer.clone();
    let project = peer
        .entries
        .projects
        .remove(&"FOO".parse()?)
        .context("project missing")?;
    peer.entries.projects.insert("BAR".parse()?, project);
    peer.entries.project_pauses.clear();
    peer.entries.project_snapshots.clear();
    peer.task_sequences = BTreeMap::from([("BAR".parse()?, 42)]);
    let mut events = opened_watch(&fixture.follower).await?;

    for _ in 0..2 {
        let outcome = merge(&fixture.follower, &peer).await?;
        assert_eq!(outcome.adopted, 0);
        assert_eq!(outcome.raised_task_sequences, 0);
        assert_eq!(outcome.rejected_projects.len(), 1);
        fixture.follower.apply(outcome);
        assert_eq!(served(&fixture.follower).await?, before);
        assert!(
            tokio::time::timeout(Duration::from_millis(100), events.recv())
                .await
                .is_err()
        );
    }
    let relocated = fixture.root.path().join("local");
    fs::create_dir(&relocated)?;
    sqlx::query("UPDATE projects SET title = 'local', tasks_path = ? WHERE id = 'FOO'")
        .bind(
            relocated
                .to_str()
                .context("task directory is not Unicode")?,
        )
        .execute(&fixture.follower.state.pool)
        .await?;
    let accepted = merge(&fixture.follower, &peer).await?;
    assert_eq!(accepted.raised_task_sequences, 1);
    fixture.follower.apply(accepted);
    assert_eq!(
        served(&fixture.follower).await?.task_sequences[&"BAR".parse()?],
        42
    );
    assert!(matches!(
        notice(&mut events).await?,
        pb::watch_replica_changes_response::Event::Changed(_)
    ));
    drop(events);
    fixture.follower.state.pool.close().await;
    Ok(())
}
