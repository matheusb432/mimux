//! Converges one checkout's box remotes: a remote named after each peer that holds the checkout
//! too, fetching from that peer's copy alone; pushes accepted into the checked-out branch; and,
//! when this box's upstream peer holds the checkout, its branch tracking that peer's branch.
//!
//! Each key is read first and written only when it differs, so a converged checkout costs reads
//! alone. Remotes are added or corrected, never removed.

use std::fmt;

use gtl_models::{
    git::{BranchName, GitConfigKey, GitHead, RemoteName, RemoteUrl},
    paths::RepositoryRoot,
};

use crate::ports::{GitClient, GitEffect, PeerCheckouts};

/// The `receive.denyCurrentBranch` value that lets a peer push to the checked-out branch,
/// updating its working tree, and refuses when the working tree has changes.
pub const PUSH_ACCEPTANCE: &str = "updateInstead";

pub struct ConvergePeerRemotes<'request> {
    pub checkout: &'request RepositoryRoot,
    /// The peers that hold the checkout too.
    pub peers: &'request [RemoteName],
    /// The peer this box's branches track; ignored unless it is among `peers`.
    pub upstream: Option<&'request RemoteName>,
}

/// One configuration write convergence made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerConfigChange {
    AddRemote { remote: RemoteName, url: RemoteUrl },
    Replace { key: GitConfigKey, value: String },
    Unset { key: GitConfigKey },
}

impl fmt::Display for PeerConfigChange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AddRemote { remote, url } => write!(formatter, "add remote {remote} at {url}"),
            Self::Replace { key, value } => write!(formatter, "set {key} to {value}"),
            Self::Unset { key } => write!(formatter, "unset {key}"),
        }
    }
}

/// Reports the planned writes before changing the checkout's Git configuration.
///
/// # Errors
///
/// Returns an error when a key cannot be read, or Git refuses or fails a write; writes made
/// before it stay.
pub fn execute(
    request: &ConvergePeerRemotes<'_>,
    git: &impl GitClient,
    peer_checkouts: &dyn PeerCheckouts,
    announce: impl FnOnce(&[PeerConfigChange]),
) -> anyhow::Result<()> {
    let read = read_config(request, git, peer_checkouts)?;
    let changes = plan(&read);
    if !changes.is_empty() {
        announce(&changes);
    }
    for change in &changes {
        apply(git, request.checkout, change)?;
    }
    Ok(())
}

/// The configuration convergence compares, beside the values it wants.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigRead {
    remotes: Vec<PeerRemoteRead>,
    push_acceptance: Vec<String>,
    tracking: Option<TrackingRead>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PeerRemoteRead {
    remote: RemoteName,
    wanted_url: RemoteUrl,
    urls: Vec<String>,
    push_urls: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackingRead {
    branch: BranchName,
    upstream: RemoteName,
    remotes: Vec<String>,
    merges: Vec<String>,
}

fn read_config(
    request: &ConvergePeerRemotes<'_>,
    git: &impl GitClient,
    peer_checkouts: &dyn PeerCheckouts,
) -> anyhow::Result<ConfigRead> {
    let checkout = request.checkout;
    let remotes = request
        .peers
        .iter()
        .map(|peer| {
            Ok(PeerRemoteRead {
                remote: peer.clone(),
                wanted_url: peer_checkouts.checkout_url(peer, checkout),
                urls: git.local_config_values(checkout, &GitConfigKey::remote_url(peer))?,
                push_urls: git
                    .local_config_values(checkout, &GitConfigKey::remote_push_url(peer))?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let push_acceptance =
        git.local_config_values(checkout, &GitConfigKey::receive_deny_current_branch())?;
    let upstream = request
        .upstream
        .filter(|upstream| request.peers.contains(upstream));
    let tracking = match upstream {
        Some(upstream) => match git.current_branch(checkout)? {
            GitHead::Branch(branch) => Some(TrackingRead {
                remotes: git
                    .local_config_values(checkout, &GitConfigKey::branch_remote(&branch))?,
                merges: git.local_config_values(checkout, &GitConfigKey::branch_merge(&branch))?,
                branch,
                upstream: upstream.clone(),
            }),
            GitHead::Detached => None,
        },
        None => None,
    };
    Ok(ConfigRead {
        remotes,
        push_acceptance,
        tracking,
    })
}

fn is_only(values: &[String], wanted: &str) -> bool {
    matches!(values, [value] if value == wanted)
}

fn plan(read: &ConfigRead) -> Vec<PeerConfigChange> {
    let mut changes = Vec::new();
    for remote in &read.remotes {
        if remote.urls.is_empty() {
            changes.push(PeerConfigChange::AddRemote {
                remote: remote.remote.clone(),
                url: remote.wanted_url.clone(),
            });
        } else if !is_only(&remote.urls, remote.wanted_url.as_ref()) {
            changes.push(PeerConfigChange::Replace {
                key: GitConfigKey::remote_url(&remote.remote),
                value: remote.wanted_url.to_string(),
            });
        }
        if !remote.push_urls.is_empty() {
            changes.push(PeerConfigChange::Unset {
                key: GitConfigKey::remote_push_url(&remote.remote),
            });
        }
    }
    if !is_only(&read.push_acceptance, PUSH_ACCEPTANCE) {
        changes.push(PeerConfigChange::Replace {
            key: GitConfigKey::receive_deny_current_branch(),
            value: PUSH_ACCEPTANCE.to_owned(),
        });
    }
    if let Some(tracking) = &read.tracking {
        if !is_only(&tracking.remotes, tracking.upstream.as_ref()) {
            changes.push(PeerConfigChange::Replace {
                key: GitConfigKey::branch_remote(&tracking.branch),
                value: tracking.upstream.to_string(),
            });
        }
        let merge = format!("refs/heads/{}", tracking.branch);
        if !is_only(&tracking.merges, &merge) {
            changes.push(PeerConfigChange::Replace {
                key: GitConfigKey::branch_merge(&tracking.branch),
                value: merge,
            });
        }
    }
    changes
}

fn apply(
    git: &impl GitClient,
    checkout: &RepositoryRoot,
    change: &PeerConfigChange,
) -> anyhow::Result<()> {
    let effect = match change {
        PeerConfigChange::AddRemote { remote, url } => git.add_remote(checkout, remote, url),
        PeerConfigChange::Replace { key, value } => git.replace_local_config(checkout, key, value),
        PeerConfigChange::Unset { key } => git.unset_local_config(checkout, key),
    };
    match effect {
        Ok(GitEffect::Applied(())) => Ok(()),
        Ok(GitEffect::Rejected(detail)) => anyhow::bail!("Git refused to {change}: {detail}"),
        Err(error) => Err(error.context(format!("trying to {change}"))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gtl_models::projects::branches::CheckoutRefs;

    use super::*;
    use crate::{
        ports::{LfsCopy, PeerProbeError},
        projects::converge_peer_remotes,
        utils::{ScriptedGitClient, branch_name, remote_name, repository_root},
    };

    struct SshPeers;

    impl PeerCheckouts for SshPeers {
        fn checkout_url(&self, peer: &RemoteName, checkout: &RepositoryRoot) -> RemoteUrl {
            RemoteUrl::on_ssh_host(peer.as_ref(), checkout)
        }

        fn probe(
            &self,
            _peer: &RemoteName,
            _checkouts: &[RepositoryRoot],
        ) -> Result<BTreeMap<RepositoryRoot, Option<CheckoutRefs>>, PeerProbeError> {
            Ok(BTreeMap::new())
        }

        fn copy_lfs_objects(
            &self,
            _peer: &RemoteName,
            _checkout: &RepositoryRoot,
        ) -> anyhow::Result<LfsCopy> {
            Ok(LfsCopy::NotUsed)
        }
    }

    type Drift = fn(&mut ConfigRead);

    fn values(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn url(raw: &str) -> RemoteUrl {
        RemoteUrl::try_new(raw).unwrap()
    }

    fn converged() -> ConfigRead {
        ConfigRead {
            remotes: vec![PeerRemoteRead {
                remote: remote_name("tower"),
                wanted_url: url("tower:/home/u/repo"),
                urls: values(&["tower:/home/u/repo"]),
                push_urls: Vec::new(),
            }],
            push_acceptance: values(&[PUSH_ACCEPTANCE]),
            tracking: Some(TrackingRead {
                branch: branch_name("main"),
                upstream: remote_name("tower"),
                remotes: values(&["tower"]),
                merges: values(&["refs/heads/main"]),
            }),
        }
    }

    #[test]
    fn a_converged_checkout_needs_no_write() {
        assert_eq!(plan(&converged()), Vec::new());
    }

    #[test]
    fn each_drifted_key_is_written_and_only_that_key() {
        let replace = |key: GitConfigKey, value: &str| PeerConfigChange::Replace {
            key,
            value: value.to_owned(),
        };
        let tower = remote_name("tower");
        let main = branch_name("main");
        let cases: [(Drift, Vec<PeerConfigChange>); 6] = [
            (
                |read| read.remotes[0].urls.clear(),
                vec![PeerConfigChange::AddRemote {
                    remote: remote_name("tower"),
                    url: url("tower:/home/u/repo"),
                }],
            ),
            (
                |read| read.remotes[0].urls = values(&["tower:/old", "tower:/home/u/repo"]),
                vec![replace(
                    GitConfigKey::remote_url(&tower),
                    "tower:/home/u/repo",
                )],
            ),
            (
                |read| read.remotes[0].push_urls = values(&["elsewhere:/repo"]),
                vec![PeerConfigChange::Unset {
                    key: GitConfigKey::remote_push_url(&tower),
                }],
            ),
            (
                |read| read.push_acceptance = values(&["refuse"]),
                vec![replace(
                    GitConfigKey::receive_deny_current_branch(),
                    PUSH_ACCEPTANCE,
                )],
            ),
            (
                |read| {
                    if let Some(tracking) = read.tracking.as_mut() {
                        tracking.remotes = values(&["origin"]);
                    }
                },
                vec![replace(GitConfigKey::branch_remote(&main), "tower")],
            ),
            (
                |read| {
                    if let Some(tracking) = read.tracking.as_mut() {
                        tracking.merges.clear();
                    }
                },
                vec![replace(
                    GitConfigKey::branch_merge(&main),
                    "refs/heads/main",
                )],
            ),
        ];
        for (index, (drift, expected)) in cases.into_iter().enumerate() {
            let mut read = converged();
            drift(&mut read);
            assert_eq!(plan(&read), expected, "case {index}");
        }
    }

    #[test]
    fn a_converged_checkout_is_read_and_left_unwritten() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("tower:/home/u/repo"),
            ScriptedGitClient::rejected(""),
            ScriptedGitClient::applied(PUSH_ACCEPTANCE),
            ScriptedGitClient::applied("main"),
            ScriptedGitClient::applied("tower"),
            ScriptedGitClient::applied("refs/heads/main"),
        ]);
        let tower = remote_name("tower");
        let mut changes = Vec::new();
        converge_peer_remotes::execute(
            &ConvergePeerRemotes {
                checkout: &repository_root("/home/u/repo"),
                peers: std::slice::from_ref(&tower),
                upstream: Some(&tower),
            },
            &git,
            &SshPeers,
            |planned| changes.extend_from_slice(planned),
        )
        .unwrap();
        assert_eq!(changes, Vec::new());
    }

    #[test]
    fn a_new_peer_remote_is_added_and_an_upstream_elsewhere_sets_no_tracking() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::rejected(""),
            ScriptedGitClient::rejected(""),
            ScriptedGitClient::applied(PUSH_ACCEPTANCE),
            ScriptedGitClient::applied(""),
        ]);
        let mut changes = Vec::new();
        converge_peer_remotes::execute(
            &ConvergePeerRemotes {
                checkout: &repository_root("/home/u/repo"),
                peers: &[remote_name("gus")],
                upstream: Some(&remote_name("tower")),
            },
            &git,
            &SshPeers,
            |planned| changes.extend_from_slice(planned),
        )
        .unwrap();
        assert_eq!(
            changes,
            vec![PeerConfigChange::AddRemote {
                remote: remote_name("gus"),
                url: url("gus:/home/u/repo"),
            }]
        );
    }

    #[test]
    fn a_refused_write_names_the_change() {
        let git = ScriptedGitClient::new(vec![
            ScriptedGitClient::applied("gus:/home/u/repo"),
            ScriptedGitClient::rejected(""),
            ScriptedGitClient::rejected(""),
            ScriptedGitClient::rejected("error: could not lock config file"),
        ]);
        let error = converge_peer_remotes::execute(
            &ConvergePeerRemotes {
                checkout: &repository_root("/home/u/repo"),
                peers: &[remote_name("gus")],
                upstream: None,
            },
            &git,
            &SshPeers,
            |planned| {
                assert_eq!(
                    planned[0].to_string(),
                    "set receive.denyCurrentBranch to updateInstead"
                );
            },
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Git refused to set receive.denyCurrentBranch to updateInstead: error: could not lock \
             config file"
        );
    }
}
