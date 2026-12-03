//! The SSH peer-checkouts adapter against a stand-in `ssh` that runs the remote command on this
//! machine, with the peer's checkouts below a directory of their own, and the Git configuration
//! the box sync converges.

#![cfg(test)]
#![cfg(unix)]

use std::{
    collections::BTreeMap,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use gtl_application::ports::{
    GitClient as _, GitEffect, LfsCopy, PeerCheckouts as _, PeerProbeError,
};
use gtl_infra::{
    git_client::HybridGitClient, peer_checkouts::SshPeerCheckouts, testing::TestRepository,
};
use gtl_models::{
    git::{GitConfigKey, RemoteName, RemoteUrl},
    paths::RepositoryRoot,
    projects::branches::CheckoutRefs,
};

/// A box whose checkouts sit below `peer/` at the paths this box's have below `local/`.
struct LoopbackPeer {
    directory: tempfile::TempDir,
    adapter: SshPeerCheckouts,
}

impl LoopbackPeer {
    /// Only `tower` answers; any other host fails as SSH does when it cannot connect.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let local = directory.path().join("local");
        let peer = directory.path().join("peer");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::create_dir_all(&peer).unwrap();
        let ssh = directory.path().join("ssh");
        std::fs::write(
            &ssh,
            format!(
                r#"#!/bin/sh
while [ "$1" = "-o" ]; do shift 2; done
host=$1
shift
if [ "$host" != tower ]; then
  echo "ssh: Could not resolve hostname $host: Name or service not known" >&2
  exit 255
fi
command=$(printf '%s' "$*" | sed "s#{}#{}#g")
exec sh -c "$command"
"#,
                local.display(),
                peer.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self {
            adapter: SshPeerCheckouts::with_programs(ssh, "rsync"),
            directory,
        }
    }

    fn local(&self, name: &str) -> PathBuf {
        self.directory.path().join("local").join(name)
    }

    fn peer(&self, name: &str) -> PathBuf {
        self.directory.path().join("peer").join(name)
    }
}

fn root(path: &Path) -> RepositoryRoot {
    RepositoryRoot::try_new(path.to_path_buf()).unwrap()
}

fn remote(name: &str) -> RemoteName {
    RemoteName::try_new(name).unwrap()
}

#[test]
fn a_probe_finds_the_checkouts_the_peer_holds_whatever_their_paths_spell_and_lists_their_refs() {
    let peer = LoopbackPeer::new();
    let names = ["two words", "it's quoted", "absent"];
    let listed = TestRepository::init(peer.peer(names[0]));
    let tip = listed.commit_all("base");
    listed.git(&["tag", "v1"]);
    std::fs::create_dir_all(peer.peer(names[1]).join(".git")).unwrap();
    let checkouts = names.map(|name| root(&peer.local(name)));

    let held = peer.adapter.probe(&remote("tower"), &checkouts).unwrap();

    assert_eq!(
        held,
        BTreeMap::from([
            (
                checkouts[0].clone(),
                Some(CheckoutRefs {
                    branches: [("main".parse().unwrap(), tip.parse().unwrap())].into(),
                    tags: ["v1".parse().unwrap()].into(),
                })
            ),
            (checkouts[1].clone(), None),
        ]),
        "a directory whose Git cannot list its refs is held with none listed"
    );
}

#[test]
fn a_fetch_from_the_peer_leaves_this_box_lacking_none_of_the_refs_a_probe_lists_until_the_peer_moves()
 {
    let peer = LoopbackPeer::new();
    let on_tower = TestRepository::init(peer.peer("repo"));
    on_tower.commit_all("base");
    on_tower.git(&["tag", "v1"]);
    let local = TestRepository::init(peer.local("repo"));
    let checkout = local.root();
    let tower = remote("tower");
    local.git(&["remote", "add", "tower", on_tower.path().to_str().unwrap()]);
    let lacks = || {
        let listed = peer
            .adapter
            .probe(&tower, std::slice::from_ref(&checkout))
            .unwrap()
            .remove(&checkout)
            .unwrap()
            .unwrap();
        HybridGitClient
            .fetched_refs(&checkout, &tower)
            .unwrap()
            .lacks_any_of(&listed)
    };
    let fetch = || local.git(&["fetch", "-q", "tower"]);

    assert!(lacks(), "nothing was fetched yet");
    fetch();
    assert!(!lacks());

    on_tower.commit_all("landed on the tower");
    assert!(lacks(), "the peer's branch moved");
    fetch();
    assert!(!lacks());

    on_tower.git(&["tag", "v2"]);
    assert!(lacks(), "the peer has a new tag");
    fetch();
    assert!(!lacks());

    on_tower.git(&["branch", "task"]);
    assert!(lacks(), "the peer has a new branch");
    fetch();
    on_tower.git(&["branch", "-D", "task"]);
    assert!(!lacks(), "a branch the peer deleted stays fetched");
}

#[test]
fn a_peer_ssh_cannot_reach_is_unreachable_and_a_missing_ssh_is_a_failure() {
    let peer = LoopbackPeer::new();
    let checkouts = [root(&peer.local("repo"))];

    let offline = peer.adapter.probe(&remote("gus"), &checkouts);
    assert!(
        matches!(&offline, Err(PeerProbeError::Unreachable(detail)) if detail.contains("Could not resolve hostname gus")),
        "{offline:?}"
    );

    let missing = SshPeerCheckouts::with_programs(peer.directory.path().join("no-ssh"), "rsync")
        .probe(&remote("tower"), &checkouts);
    assert!(
        matches!(missing, Err(PeerProbeError::Failed(_))),
        "{missing:?}"
    );
}

#[test]
fn lfs_objects_this_box_lacks_are_copied_from_the_peer_and_its_own_are_kept() {
    let peer = LoopbackPeer::new();
    let local = TestRepository::init(peer.local("repo"));
    let remote_copy = TestRepository::init(peer.peer("repo"));
    let object = |repository: &TestRepository, name: &str| {
        repository.path().join(".git/lfs/objects/aa/bb").join(name)
    };
    for (repository, name, contents) in [
        (&local, "kept", "this box's"),
        (&remote_copy, "kept", "the peer's"),
        (&remote_copy, "missing", "the peer's"),
    ] {
        let path = object(repository, name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    let copied = peer
        .adapter
        .copy_lfs_objects(&remote("tower"), &local.root())
        .unwrap();

    assert_eq!(copied, LfsCopy::Copied);
    assert_eq!(
        std::fs::read_to_string(object(&local, "kept")).unwrap(),
        "this box's"
    );
    assert_eq!(
        std::fs::read_to_string(object(&local, "missing")).unwrap(),
        "the peer's"
    );
}

#[test]
fn a_repository_without_lfs_copies_nothing_and_a_peer_without_lfs_objects_is_no_failure() {
    let peer = LoopbackPeer::new();
    let plain = TestRepository::init(peer.local("plain"));
    let _plain_copy = TestRepository::init(peer.peer("plain"));
    assert_eq!(
        peer.adapter
            .copy_lfs_objects(&remote("tower"), &plain.root())
            .unwrap(),
        LfsCopy::NotUsed
    );

    std::fs::create_dir_all(plain.path().join(".git/lfs")).unwrap();
    assert_eq!(
        peer.adapter
            .copy_lfs_objects(&remote("tower"), &plain.root())
            .unwrap(),
        LfsCopy::Copied
    );
}

#[test]
fn local_configuration_reads_every_value_and_writes_replace_unset_and_add() {
    let repository = TestRepository::new();
    let checkout = repository.root();
    let git = HybridGitClient;
    let tower = remote("tower");
    let url_key = GitConfigKey::remote_url(&tower);
    let url = RemoteUrl::try_new("tower:/home/u/repo").unwrap();

    assert_eq!(
        git.local_config_values(&checkout, &url_key).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        git.add_remote(&checkout, &tower, &url).unwrap(),
        GitEffect::Applied(())
    );
    repository.git(&["config", "--add", url_key.as_ref(), "elsewhere:/repo"]);
    assert_eq!(
        git.local_config_values(&checkout, &url_key).unwrap(),
        ["tower:/home/u/repo", "elsewhere:/repo"]
    );
    assert!(matches!(
        git.add_remote(&checkout, &tower, &url).unwrap(),
        GitEffect::Rejected(_)
    ));

    assert_eq!(
        git.replace_local_config(&checkout, &url_key, url.as_ref())
            .unwrap(),
        GitEffect::Applied(())
    );
    assert_eq!(
        git.local_config_values(&checkout, &url_key).unwrap(),
        ["tower:/home/u/repo"]
    );

    let push_key = GitConfigKey::remote_push_url(&tower);
    repository.git(&["config", push_key.as_ref(), "elsewhere:/repo"]);
    assert_eq!(
        git.unset_local_config(&checkout, &push_key).unwrap(),
        GitEffect::Applied(())
    );
    assert_eq!(
        git.local_config_values(&checkout, &push_key).unwrap(),
        Vec::<String>::new()
    );
    assert!(matches!(
        git.unset_local_config(&checkout, &push_key).unwrap(),
        GitEffect::Rejected(_)
    ));
}
