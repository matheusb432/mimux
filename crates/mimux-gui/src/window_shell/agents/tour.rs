//! Returning to the session shown before a visit to agents that need the owner.

use std::collections::HashSet;

use mimux_models::HostSession;

use super::{
    AgentsPanel, agent_tab_session, app_items::NeedsYouRow, current_agent_time, requests::Pending,
};
use crate::window_shell::{WindowShell, tabs::NativeTabId};

#[derive(Debug)]
pub(super) struct AgentTour {
    origin: NativeTabId,
    visiting: NativeTabId,
    // A launch can select its target before the server sends its first agents.
    awaiting_agents: bool,
}

pub struct AgentTourView {
    pub origin: String,
    /// One-based, absent once the shown session no longer needs the owner.
    pub position: Option<usize>,
    pub count: usize,
    pub next: Option<HostSession>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentTourCommand {
    Back,
    Next,
}

impl AgentsPanel {
    pub(super) fn waiting_sessions(&self) -> Vec<HostSession> {
        let mut seen = HashSet::new();
        self.needs_you(current_agent_time())
            .into_iter()
            .filter_map(|row| match row {
                NeedsYouRow::Agent(agent) => Some(agent_tab_session(agent.session)),
                NeedsYouRow::Item(_) => None,
            })
            .filter(|session| seen.insert(session.clone()))
            .collect()
    }
}

impl WindowShell {
    /// The desktop focuses a newly opened tab before replying to the Open request.
    pub(in crate::window_shell) fn focus_requested(&mut self, id: u64) {
        let Some(id) = self.tabs.find(id) else {
            return;
        };
        let opening = self.tabs.session(id).and_then(|tab| {
            self.agents
                .pending
                .values()
                .find_map(|pending| match pending {
                    Pending::Open {
                        session,
                        needs_owner,
                    } if session == tab.session() => {
                        Some(*needs_owner || self.agents.waiting_sessions().contains(session))
                    }
                    _ => None,
                })
        });
        if let Some(needs_owner) = opening {
            self.visit_agent_tab(id, needs_owner);
        } else {
            self.select(id);
        }
    }

    pub(super) fn visit_agent_tab(&mut self, id: NativeTabId, needs_owner: bool) {
        if self.capabilities.agents_panel
            && (needs_owner || !self.agents.observed())
            && let Some(shown) = self.tabs.shown_in_row()
            && self.tabs.session(shown).is_some()
            && shown != id
        {
            let origin = self.agents.tour.as_ref().map_or(shown, |tour| tour.origin);
            self.agents.tour = (origin != id).then_some(AgentTour {
                origin,
                visiting: id,
                awaiting_agents: !self.agents.observed(),
            });
        }
        self.select(id);
    }

    pub(in crate::window_shell) fn settle_agent_tour(&mut self) {
        let Some(mut tour) = self.agents.tour.take() else {
            return;
        };
        if self.tabs.shown_in_row() != Some(tour.visiting)
            || self.tabs.session(tour.origin).is_none()
        {
            return;
        }
        if tour.awaiting_agents && self.agents.observed() {
            let Some(tab) = self.tabs.session(tour.visiting) else {
                return;
            };
            if !self.agents.waiting_sessions().contains(tab.session()) {
                return;
            }
            tour.awaiting_agents = false;
        }
        self.agents.tour = Some(tour);
    }

    #[must_use]
    pub fn agent_tour(&self) -> Option<AgentTourView> {
        let tour = self.agents.tour.as_ref()?;
        if tour.awaiting_agents || self.closing {
            return None;
        }
        let origin = self.tabs.session(tour.origin)?;
        let shown = self.tabs.session(tour.visiting)?.session();
        let sessions = self.agents.waiting_sessions();
        let index = sessions.iter().position(|session| session == shown);
        let next = index
            .and_then(|index| sessions.get(index + 1))
            .or_else(|| sessions.first())
            .filter(|session| *session != shown);
        Some(AgentTourView {
            origin: origin.title().to_owned(),
            position: index.map(|index| index + 1),
            count: sessions.len(),
            next: next.cloned(),
        })
    }

    pub fn agent_tour_command(&mut self, command: AgentTourCommand) {
        let Some(tour) = &self.agents.tour else {
            return;
        };
        if self.closing || tour.awaiting_agents {
            return;
        }
        match command {
            AgentTourCommand::Back => self.select(tour.origin),
            AgentTourCommand::Next => {
                if let Some(next) = self.agent_tour().and_then(|tour| tour.next) {
                    self.open_agent_session(next);
                }
            }
        }
    }
}
