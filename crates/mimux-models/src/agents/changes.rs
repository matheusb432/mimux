//! Changes between two agent snapshots, keyed by thread, so a watcher sends only the agents that
//! changed and its follower rebuilds the same snapshot.

use thiserror::Error;

use super::{
    AgentStatus, AgentStatuses, AgentStatusesError, AgentThreadKey, AgentsSnapshot,
    RemoteHostAgents, RemoteHostAgentsObservation,
};
use crate::{RemoteHost, RemoteHostConnection};

/// Changes to one machine's agents.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentStatusesChanges {
    /// Agents that appeared or changed, whole.
    pub upserted: Vec<AgentStatus>,
    pub removed: Vec<AgentThreadKey>,
}

impl AgentStatusesChanges {
    #[must_use]
    pub fn between(previous: &AgentStatuses, current: &AgentStatuses) -> Self {
        let find = |statuses: &'_ AgentStatuses, thread: &AgentThreadKey| {
            statuses
                .as_slice()
                .iter()
                .position(|agent| agent.thread == *thread)
        };
        Self {
            upserted: current
                .as_slice()
                .iter()
                .filter(|agent| {
                    find(previous, &agent.thread)
                        .is_none_or(|index| previous.as_slice()[index] != **agent)
                })
                .cloned()
                .collect(),
            removed: previous
                .as_slice()
                .iter()
                .filter(|agent| find(current, &agent.thread).is_none())
                .map(|agent| agent.thread.clone())
                .collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upserted.is_empty() && self.removed.is_empty()
    }
}

impl AgentStatuses {
    /// These agents with `changes` applied, in the usual order.
    pub fn with_changes(&self, changes: AgentStatusesChanges) -> Result<Self, AgentStatusesError> {
        let mut agents: Vec<_> = self
            .as_slice()
            .iter()
            .filter(|agent| {
                !changes.removed.contains(&agent.thread)
                    && !changes
                        .upserted
                        .iter()
                        .any(|upserted| upserted.thread == agent.thread)
            })
            .cloned()
            .collect();
        agents.extend(changes.upserted);
        Self::try_new(agents)
    }
}

/// How a host's observation changed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteHostAgentsObservationChange {
    Replaced(RemoteHostAgentsObservation),
    /// It stays observed, with these changes to its agents.
    Changed(AgentStatusesChanges),
}

/// A configured host whose connection or observation changed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostAgentsChange {
    pub host: RemoteHost,
    pub connection: RemoteHostConnection,
    pub observation: RemoteHostAgentsObservationChange,
}

/// Changes from one agents snapshot to the next. Hosts are configured at startup, so changes
/// never remove one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsSnapshotChanges {
    pub local: AgentStatusesChanges,
    pub remote_hosts: Vec<RemoteHostAgentsChange>,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum AgentsChangesError {
    #[error(transparent)]
    Statuses(#[from] AgentStatusesError),
    #[error("changes name {0}'s agents, which are not observed")]
    HostNotObserved(RemoteHost),
}

impl AgentsSnapshotChanges {
    #[must_use]
    pub fn between(previous: &AgentsSnapshot, current: &AgentsSnapshot) -> Self {
        Self {
            local: AgentStatusesChanges::between(&previous.local, &current.local),
            remote_hosts: current
                .remote_hosts
                .iter()
                .filter_map(|remote| {
                    let earlier = previous
                        .remote_hosts
                        .iter()
                        .find(|earlier| earlier.host == remote.host);
                    if earlier == Some(remote) {
                        return None;
                    }
                    let observation = match (
                        earlier.map(|earlier| &earlier.observation),
                        &remote.observation,
                    ) {
                        (
                            Some(RemoteHostAgentsObservation::Observed(earlier)),
                            RemoteHostAgentsObservation::Observed(current),
                        ) => RemoteHostAgentsObservationChange::Changed(
                            AgentStatusesChanges::between(earlier, current),
                        ),
                        (_, current) => {
                            RemoteHostAgentsObservationChange::Replaced(current.clone())
                        }
                    };
                    Some(RemoteHostAgentsChange {
                        host: remote.host.clone(),
                        connection: remote.connection,
                        observation,
                    })
                })
                .collect(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.local.is_empty() && self.remote_hosts.is_empty()
    }
}

impl RemoteHostAgentsObservationChange {
    /// The observation after this change to `earlier`, `host`'s observation before it.
    fn applied_to(
        self,
        earlier: Option<&RemoteHostAgentsObservation>,
        host: &RemoteHost,
    ) -> Result<RemoteHostAgentsObservation, AgentsChangesError> {
        match (self, earlier) {
            (Self::Replaced(observation), _) => Ok(observation),
            (Self::Changed(agents), Some(RemoteHostAgentsObservation::Observed(earlier))) => Ok(
                RemoteHostAgentsObservation::Observed(earlier.with_changes(agents)?),
            ),
            (Self::Changed(_), _) => Err(AgentsChangesError::HostNotObserved(host.clone())),
        }
    }
}

impl AgentsSnapshot {
    /// This snapshot with `changes` applied.
    pub fn with_changes(&self, changes: AgentsSnapshotChanges) -> Result<Self, AgentsChangesError> {
        let mut remote_hosts = self.remote_hosts.clone();
        for change in changes.remote_hosts {
            let index = remote_hosts
                .iter()
                .position(|remote| remote.host == change.host);
            let earlier = index.map(|index| &remote_hosts[index].observation);
            let observation = change.observation.applied_to(earlier, &change.host)?;
            let remote = RemoteHostAgents {
                host: change.host,
                observation,
                connection: change.connection,
            };
            match index {
                Some(index) => remote_hosts[index] = remote,
                None => remote_hosts.push(remote),
            }
        }
        Ok(Self {
            local: self.local.with_changes(changes.local)?,
            remote_hosts,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        agents::{
            AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentTime,
            AgentToolName,
        },
        terminal_activity::TerminalPaneId,
    };

    fn thread(conversation: &str) -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        }
    }

    fn agent(conversation: &str, session: &str, revision: u64) -> AgentStatus {
        AgentStatus {
            thread: thread(conversation),
            session: SessionName::try_new(session.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity: AgentActivity::Working,
            activity_revision: AgentActivityRevision::new(revision),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            silent_since: None,
            typed_answer: None,
            retrying: false,
            turn_questions: None,
        }
    }

    fn statuses(agents: Vec<AgentStatus>) -> AgentStatuses {
        AgentStatuses::try_new(agents).unwrap()
    }

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn remote(name: &str, observation: RemoteHostAgentsObservation) -> RemoteHostAgents {
        RemoteHostAgents {
            host: host(name),
            observation,
            connection: RemoteHostConnection::default(),
        }
    }

    #[test]
    fn changes_name_only_agents_that_appeared_changed_or_left() {
        let previous = statuses(vec![
            agent("a", "atlas", 1),
            agent("b", "atlas", 1),
            agent("c", "lumen", 1),
        ]);
        let running_tool = AgentStatus {
            running_tool: AgentToolName::from_text("Bash"),
            ..agent("b", "atlas", 1)
        };
        let current = statuses(vec![
            agent("a", "atlas", 1),
            running_tool.clone(),
            agent("d", "lumen", 1),
        ]);
        let changes = AgentStatusesChanges::between(&previous, &current);
        assert_eq!(changes.upserted, [running_tool, agent("d", "lumen", 1)]);
        assert_eq!(changes.removed, [thread("c")]);
        assert_eq!(previous.with_changes(changes), Ok(current.clone()));
        assert!(AgentStatusesChanges::between(&current, &current).is_empty());
    }

    #[test]
    fn followers_rebuild_every_snapshot_from_changes() {
        let observed = |agents| RemoteHostAgentsObservation::Observed(statuses(agents));
        let snapshots = [
            AgentsSnapshot {
                local: AgentStatuses::default(),
                remote_hosts: vec![
                    remote("laptop", RemoteHostAgentsObservation::Pending),
                    remote("rig", RemoteHostAgentsObservation::Pending),
                ],
            },
            AgentsSnapshot {
                local: statuses(vec![agent("a", "atlas", 1)]),
                remote_hosts: vec![
                    remote("laptop", observed(vec![agent("b", "atlas", 1)])),
                    remote(
                        "rig",
                        RemoteHostAgentsObservation::Unreachable("refused".to_owned()),
                    ),
                ],
            },
            AgentsSnapshot {
                local: statuses(vec![agent("a", "atlas", 2)]),
                remote_hosts: vec![
                    remote(
                        "laptop",
                        observed(vec![agent("b", "atlas", 2), agent("c", "atlas", 1)]),
                    ),
                    remote(
                        "rig",
                        RemoteHostAgentsObservation::Unreachable("refused".to_owned()),
                    ),
                ],
            },
            AgentsSnapshot {
                local: AgentStatuses::default(),
                remote_hosts: vec![
                    remote(
                        "laptop",
                        RemoteHostAgentsObservation::Unreachable("gone".to_owned()),
                    ),
                    remote("rig", observed(Vec::new())),
                ],
            },
        ];
        let mut followed = snapshots[0].clone();
        for pair in snapshots.windows(2) {
            let changes = AgentsSnapshotChanges::between(&pair[0], &pair[1]);
            followed = followed.with_changes(changes).unwrap();
            assert_eq!(followed, pair[1]);
        }
        let unchanged = AgentsSnapshotChanges::between(&snapshots[2], &snapshots[2]);
        assert!(unchanged.is_empty());
        let host_changes = AgentsSnapshotChanges::between(&snapshots[1], &snapshots[2]);
        assert_eq!(
            host_changes.remote_hosts.len(),
            1,
            "an unchanged host is left out"
        );
        assert!(matches!(
            host_changes.remote_hosts[0].observation,
            RemoteHostAgentsObservationChange::Changed(_)
        ));
    }

    #[test]
    fn changes_to_a_host_the_follower_does_not_observe_are_refused() {
        let changes = AgentsSnapshotChanges {
            local: AgentStatusesChanges::default(),
            remote_hosts: vec![RemoteHostAgentsChange {
                host: host("laptop"),
                connection: RemoteHostConnection::default(),
                observation: RemoteHostAgentsObservationChange::Changed(
                    AgentStatusesChanges::default(),
                ),
            }],
        };
        assert_eq!(
            AgentsSnapshot::default().with_changes(changes),
            Err(AgentsChangesError::HostNotObserved(host("laptop")))
        );
    }
}
