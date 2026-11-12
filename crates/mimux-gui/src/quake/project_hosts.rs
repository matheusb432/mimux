//! The host each project's new sessions start on from the quake's list: this machine until Left
//! or Right moves it to a configured host, a choice the quake keeps until it stops. Session rows
//! move their host marker along the same order, without keeping it.

use std::collections::HashMap;

use mimux_models::{ProjectId, RemoteHost};

#[derive(Debug, Default)]
pub struct ProjectHosts(HashMap<ProjectId, RemoteHost>);

impl ProjectHosts {
    /// The host chosen for `project` while `reachable` lists it; `None` means this machine.
    #[must_use]
    pub fn host(&self, project: &ProjectId, reachable: &[&RemoteHost]) -> Option<&RemoteHost> {
        self.0.get(project).filter(|host| reachable.contains(host))
    }

    /// Moves `project` to the next host along this machine, then `reachable` in order, wrapping
    /// around; `forward` false moves back.
    pub fn cycle(&mut self, project: &ProjectId, reachable: &[&RemoteHost], forward: bool) {
        match cycle_host(self.host(project, reachable), reachable, forward) {
            None => {
                self.0.remove(project);
            }
            Some(host) => {
                self.0.insert(project.clone(), host.clone());
            }
        }
    }
}

/// The host after `current` along this machine, then `reachable` in order, wrapping around;
/// `forward` false moves back. `None` means this machine, which a `current` outside `reachable`
/// counts as.
#[must_use]
pub fn cycle_host<'a>(
    current: Option<&RemoteHost>,
    reachable: &[&'a RemoteHost],
    forward: bool,
) -> Option<&'a RemoteHost> {
    let choices: Vec<Option<&RemoteHost>> = std::iter::once(None)
        .chain(reachable.iter().copied().map(Some))
        .collect();
    let position = choices
        .iter()
        .position(|choice| *choice == current)
        .unwrap_or_default();
    let next = if forward {
        (position + 1) % choices.len()
    } else {
        (position + choices.len() - 1) % choices.len()
    };
    choices[next]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::{host, project_id};

    #[test]
    fn hosts_cycle_from_this_machine_through_reachable_hosts_per_project() {
        let (tower, laptop) = (host("tower"), host("laptop"));
        let reachable = [&tower, &laptop];
        let mut hosts = ProjectHosts::default();
        let atlas = project_id("ATL");
        assert_eq!(hosts.host(&atlas, &reachable), None);
        hosts.cycle(&atlas, &reachable, true);
        assert_eq!(hosts.host(&atlas, &reachable), Some(&tower));
        hosts.cycle(&atlas, &reachable, true);
        assert_eq!(hosts.host(&atlas, &reachable), Some(&laptop));
        hosts.cycle(&atlas, &reachable, true);
        assert_eq!(
            hosts.host(&atlas, &reachable),
            None,
            "wraps to this machine"
        );
        hosts.cycle(&atlas, &reachable, false);
        assert_eq!(hosts.host(&atlas, &reachable), Some(&laptop));
        assert_eq!(
            hosts.host(&project_id("BET"), &reachable),
            None,
            "each project keeps its own"
        );

        assert_eq!(
            hosts.host(&atlas, &[&tower]),
            None,
            "a host that stopped answering leaves this machine"
        );
        hosts.cycle(&atlas, &[&tower], true);
        assert_eq!(hosts.host(&atlas, &[&tower]), Some(&tower));
        hosts.cycle(&atlas, &[], true);
        assert_eq!(hosts.host(&atlas, &[&tower]), None, "nothing else answers");
    }

    #[test]
    fn a_host_outside_the_reachable_ones_cycles_as_this_machine() {
        let (tower, laptop, rig) = (host("tower"), host("laptop"), host("rig"));
        let reachable = [&tower, &laptop];
        assert_eq!(cycle_host(Some(&rig), &reachable, true), Some(&tower));
        assert_eq!(cycle_host(Some(&rig), &reachable, false), Some(&laptop));
        assert_eq!(cycle_host(Some(&laptop), &reachable, true), None);
        assert_eq!(cycle_host(Some(&rig), &[], true), None);
    }
}
