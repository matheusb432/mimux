//! Agent threads as clients list them: every host's threads this machine holds, own and
//! replicated, by whether they still run, await review, or count as closed.

use super::{
    AgentHostName, AgentThread, AgentThreadKey, AgentThreadReview, AgentThreadReviewState,
    AgentTime,
};

/// Bounds the threads not closed yet that the agents stream lists, most recently active first.
pub const AGENT_THREADS_UNCLOSED_SHOWN_MAX: usize = 100;
/// The newest closed threads the agents stream lists; older ones are read a page at a time.
pub const AGENT_THREADS_CLOSED_SHOWN: usize = 20;
/// Bounds a page of closed threads.
pub const AGENT_CLOSED_THREADS_PAGE_MAX: usize = 50;
/// The closed threads a page lists when its reader asks for no particular number.
pub const AGENT_CLOSED_THREADS_PAGE_DEFAULT: usize = 25;

/// How this machine replicates a peer's threads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentHostSync {
    /// Not reached since this server started.
    Pending,
    /// Connected: its rows arrive as it commits them.
    Synced,
    /// Why it cannot be reached or was refused.
    Unreachable(String),
    /// Its Mimux predates replication, so only its live agents are known.
    Unsupported,
}

/// This machine and how it replicates each peer, which decides whose threads show their last
/// replicated state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThreadPeers {
    pub host: AgentHostName,
    pub peers: Vec<(AgentHostName, AgentHostSync)>,
}

impl AgentThreadPeers {
    /// Whether `owner`'s rows may be behind what `owner` holds: another host that is not
    /// connected now, configured or not.
    #[must_use]
    pub fn is_stale(&self, owner: &AgentHostName) -> bool {
        *owner != self.host
            && !self
                .peers
                .iter()
                .any(|(peer, sync)| peer == owner && *sync == AgentHostSync::Synced)
    }

    /// `thread` as a client lists it at `now` under `review`, its review if it has one.
    #[must_use]
    pub fn listing(
        &self,
        thread: AgentThread,
        review: Option<&AgentThreadReview>,
        now: AgentTime,
    ) -> AgentThreadListing {
        AgentThreadListing {
            state: thread.review_state(review, now),
            stale: self.is_stale(&thread.owner),
            thread,
        }
    }
}

/// A thread with its state, as a client lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThreadListing {
    pub thread: AgentThread,
    pub state: AgentThreadReviewState,
    /// Its owner is another host this machine is not connected to, so it shows the last state
    /// replicated from there.
    pub stale: bool,
}

/// One host whose threads this machine lists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThreadHost {
    pub host: AgentHostName,
    /// Whether it holds closed threads older than the newest the history lists, which pages of
    /// closed threads list.
    pub closed_unlisted: bool,
    /// How this machine replicates it, or `None` for this machine.
    pub sync: Option<AgentHostSync>,
}

/// The threads the agents stream lists beside the live agents.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentThreadHistory {
    /// Threads that still run or await review, most recently active first, at most
    /// [`AGENT_THREADS_UNCLOSED_SHOWN_MAX`].
    pub unclosed: Vec<AgentThreadListing>,
    /// The newest closed threads, newest first, at most [`AGENT_THREADS_CLOSED_SHOWN`].
    pub closed: Vec<AgentThreadListing>,
    /// This machine, then each peer in configuration order, then any other owner of a listed
    /// thread, by name.
    pub hosts: Vec<AgentThreadHost>,
}

impl AgentThreadHistory {
    /// Lists every host `peers` names, then every other host among `owners`, none of them
    /// holding unlisted closed threads yet.
    #[must_use]
    pub fn hosts<'a>(
        peers: &AgentThreadPeers,
        owners: impl IntoIterator<Item = &'a AgentHostName>,
    ) -> Vec<AgentThreadHost> {
        let mut hosts = vec![AgentThreadHost {
            host: peers.host.clone(),
            closed_unlisted: false,
            sync: None,
        }];
        hosts.extend(peers.peers.iter().map(|(peer, sync)| AgentThreadHost {
            host: peer.clone(),
            closed_unlisted: false,
            sync: Some(sync.clone()),
        }));
        let mut others: Vec<_> = owners
            .into_iter()
            .filter(|owner| !hosts.iter().any(|host| host.host == **owner))
            .collect();
        others.sort();
        others.dedup();
        hosts.extend(others.into_iter().map(|owner| AgentThreadHost {
            host: owner.clone(),
            closed_unlisted: false,
            sync: Some(AgentHostSync::Pending),
        }));
        hosts
    }
}

/// Where a page of closed threads continues: after the last one shown, by the instant it closed
/// and its key, the order [`AgentClosedThreadsPage`] lists them in.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentClosedThreadsCursor {
    pub closed_at: AgentTime,
    pub key: AgentThreadKey,
}

/// Closed threads, latest closed first, then by key, and where the next page continues.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentClosedThreadsPage {
    pub threads: Vec<AgentThreadListing>,
    pub next: Option<AgentClosedThreadsCursor>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::thread::tests::{host, thread, version};

    fn peers() -> AgentThreadPeers {
        AgentThreadPeers {
            host: host("tower"),
            peers: vec![
                (host("gus"), AgentHostSync::Synced),
                (host("atlas"), AgentHostSync::Unreachable("down".to_owned())),
            ],
        }
    }

    #[test]
    fn only_rows_of_a_host_not_connected_now_are_stale() {
        let peers = peers();
        assert!(!peers.is_stale(&host("tower")));
        assert!(!peers.is_stale(&host("gus")));
        assert!(peers.is_stale(&host("atlas")));
        assert!(peers.is_stale(&host("retired")));
        let listing = peers.listing(
            thread("atlas", version(0, 1), 1),
            None,
            AgentTime::from_unix_micros(2),
        );
        assert!(listing.stale);
        assert_eq!(listing.state, AgentThreadReviewState::AwaitingReview);
    }

    #[test]
    fn hosts_list_this_machine_then_its_peers_then_other_owners_by_name() {
        let owners = [
            host("zeta"),
            host("atlas"),
            host("tower"),
            host("beta"),
            host("zeta"),
        ];
        let hosts = AgentThreadHistory::hosts(&peers(), &owners);
        let listed: Vec<_> = hosts
            .iter()
            .map(|listed| (listed.host.to_string(), listed.sync.clone()))
            .collect();
        assert_eq!(
            listed,
            [
                ("tower".to_owned(), None),
                ("gus".to_owned(), Some(AgentHostSync::Synced)),
                (
                    "atlas".to_owned(),
                    Some(AgentHostSync::Unreachable("down".to_owned()))
                ),
                ("beta".to_owned(), Some(AgentHostSync::Pending)),
                ("zeta".to_owned(), Some(AgentHostSync::Pending)),
            ]
        );
        assert!(hosts.iter().all(|listed| !listed.closed_unlisted));
    }
}
