//! Keeps another host's agents as last observed for a while after the host stops answering, so a
//! restart of either server does not move the card's counts.

use std::{collections::HashMap, time::Duration};

use mimux_models::{
    RemoteHost,
    agents::{AgentStatuses, AgentTime, AgentsSnapshot, RemoteHostAgentsObservation},
};

const HOLD_DURATION: Duration = Duration::from_secs(90);

#[derive(Debug)]
struct HeldAgents {
    agents: AgentStatuses,
    /// When the host stopped being observed, while it is not.
    lost_at: Option<AgentTime>,
}

/// The agents each configured host last reported.
#[derive(Debug, Default)]
pub struct RemoteAgentsHold(HashMap<RemoteHost, HeldAgents>);

impl RemoteAgentsHold {
    /// Replaces the hosts of `snapshot` lost within the hold with their last observed agents, and
    /// returns when the first of them stops being held.
    pub fn substitute(
        &mut self,
        snapshot: &mut AgentsSnapshot,
        now: AgentTime,
    ) -> Option<AgentTime> {
        let mut released_next: Option<AgentTime> = None;
        for remote in &mut snapshot.remote_hosts {
            if let RemoteHostAgentsObservation::Observed(agents) = &remote.observation {
                let observed = HeldAgents {
                    agents: agents.clone(),
                    lost_at: None,
                };
                self.0.insert(remote.host.clone(), observed);
                continue;
            }
            let Some(held) = self.0.get_mut(&remote.host) else {
                continue;
            };
            let lost_at = *held.lost_at.get_or_insert(now);
            let released_at = lost_at.saturating_add(HOLD_DURATION);
            // A clock set back since the loss would otherwise hold for longer.
            if now < lost_at || now >= released_at {
                self.0.remove(&remote.host);
                continue;
            }
            remote.observation = RemoteHostAgentsObservation::Observed(held.agents.clone());
            released_next =
                Some(released_next.map_or(released_at, |earliest| earliest.min(released_at)));
        }
        released_next
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHostConnection, agents::RemoteHostAgents};

    use super::*;

    fn at(seconds: u64) -> AgentTime {
        AgentTime::from_unix_micros(0).saturating_add(Duration::from_secs(seconds))
    }

    fn observed() -> RemoteHostAgentsObservation {
        RemoteHostAgentsObservation::Observed(AgentStatuses::default())
    }

    fn unreachable() -> RemoteHostAgentsObservation {
        RemoteHostAgentsObservation::Unreachable("refused".to_owned())
    }

    /// What the card reads of a host observed as `observation` at `now`, and when it is released.
    fn held(
        hold: &mut RemoteAgentsHold,
        observation: RemoteHostAgentsObservation,
        now: AgentTime,
    ) -> (RemoteHostAgentsObservation, Option<AgentTime>) {
        let mut snapshot = AgentsSnapshot {
            remote_hosts: vec![RemoteHostAgents {
                host: RemoteHost::try_new("laptop".to_owned()).unwrap(),
                observation,
                connection: RemoteHostConnection::default(),
            }],
            ..AgentsSnapshot::default()
        };
        let released_at = hold.substitute(&mut snapshot, now);
        (snapshot.remote_hosts.remove(0).observation, released_at)
    }

    #[test]
    fn a_host_never_observed_is_not_held() {
        let mut hold = RemoteAgentsHold::default();
        assert_eq!(
            held(&mut hold, RemoteHostAgentsObservation::Pending, at(0)),
            (RemoteHostAgentsObservation::Pending, None)
        );
    }

    #[test]
    fn a_lost_host_keeps_its_agents_for_90_seconds_from_its_loss() {
        let mut hold = RemoteAgentsHold::default();
        held(&mut hold, observed(), at(0));
        assert_eq!(
            held(&mut hold, unreachable(), at(10)),
            (observed(), Some(at(100)))
        );
        // Moving to another unobserved state does not extend the hold.
        assert_eq!(
            held(&mut hold, RemoteHostAgentsObservation::Pending, at(99)),
            (observed(), Some(at(100)))
        );
        assert_eq!(
            held(&mut hold, unreachable(), at(100)),
            (unreachable(), None)
        );
        assert_eq!(
            held(&mut hold, unreachable(), at(101)),
            (unreachable(), None)
        );
    }

    #[test]
    fn a_host_that_returns_is_held_anew() {
        let mut hold = RemoteAgentsHold::default();
        held(&mut hold, observed(), at(0));
        held(&mut hold, unreachable(), at(10));
        held(&mut hold, observed(), at(50));
        assert_eq!(
            held(&mut hold, unreachable(), at(60)),
            (observed(), Some(at(150)))
        );
    }

    #[test]
    fn a_clock_set_back_ends_the_hold() {
        let mut hold = RemoteAgentsHold::default();
        held(&mut hold, observed(), at(1_000));
        held(&mut hold, unreachable(), at(1_010));
        assert_eq!(
            held(&mut hold, unreachable(), at(10)),
            (unreachable(), None)
        );
    }
}
