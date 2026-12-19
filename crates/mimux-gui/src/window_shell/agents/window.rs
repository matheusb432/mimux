//! The window's Agents sidebar actions: drawing the panel with each row's project appearance,
//! answering agents, opening their sessions, closing, reopening, and resuming threads, revealing
//! apps' items, and pinning sessions, each sending the request the panel makes.

use mimux_models::{
    HostSession,
    agents::{AgentActivityRevision, AgentAnswer, AgentKey, AgentResumedSessionKind, AgentTime},
    apps::{AppActivationToken, AppLink},
    project::{ProjectAppearance, ProjectId},
};

use super::{
    AgentRequest, AgentResumePromptView, AgentsPanel, AgentsPanelView, app_items::AppItemKey,
    current_agent_time,
};
use crate::window_shell::{ShellEvent, WindowEffect, WindowShell, side_panel::SidePanel, tabs};

impl WindowShell {
    /// What the Agents sidebar draws at `now`.
    #[must_use]
    pub fn agents_panel(
        &self,
        now: AgentTime,
        usage_choices: &mimux_wire::usage_display::UsageDisplayChoices,
    ) -> AgentsPanelView {
        let mut view = self.agents.view(now, usage_choices);
        for row in view.rows_mut() {
            row.project = self.session_appearance(&row.session);
        }
        for item in view.items_mut() {
            if let Some(project) = &item.project {
                item.appearance = self.project_appearance(project);
            }
        }
        view
    }

    /// What the Branches panel draws at `now`, each row in its project's appearance.
    #[must_use]
    pub fn branches_view(&self, now: AgentTime) -> super::BranchesView {
        let mut view = self.agents.branches_view(now);
        for row in &mut view.rows {
            if let Ok(project) = ProjectId::try_new(row.project.to_string()) {
                row.appearance = self.project_appearance(&project);
            }
        }
        view
    }

    /// The appearance of `project` as the latest catalog says; the default one when it lists
    /// none of its sessions.
    pub(in crate::window_shell) fn project_appearance(
        &self,
        project: &ProjectId,
    ) -> ProjectAppearance {
        self.catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.project == *project)
            })
            .map_or_default(|entry| entry.appearance.clone())
    }

    /// The appearance of the project that owns `session`, as its tab or else the latest catalog
    /// says; the default one when no project does.
    pub(in crate::window_shell) fn session_appearance(
        &self,
        session: &HostSession,
    ) -> ProjectAppearance {
        let from_tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == session)
            .and_then(|tab| self.current_project(tab))
            .map(|project| project.appearance);
        from_tab
            .or_else(|| {
                let catalog = self.catalog.as_ref()?;
                let entry = catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.session == *session)?;
                Some(entry.appearance.clone())
            })
            .unwrap_or_default()
    }

    /// How many agents wait on the owner or failed.
    #[must_use]
    pub fn agents_needing_owner(&self) -> usize {
        self.agents.needs_owner()
    }

    /// How many agent threads wait for the owner's review.
    #[must_use]
    pub fn agents_to_review(&self) -> usize {
        self.agents.to_review()
    }

    /// Sends the request `ask` makes of the panel, unless the window is closing or it makes none.
    pub(in crate::window_shell) fn send_agent_request(
        &mut self,
        ask: impl FnOnce(&mut AgentsPanel) -> Option<AgentRequest>,
    ) {
        if self.closing {
            return;
        }
        if let Some(request) = ask(&mut self.agents) {
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Closes the thread of the agent row at `key`, as the row showed it at `revision`.
    pub fn close_agent_thread(&mut self, key: &AgentKey, revision: AgentActivityRevision) {
        self.send_agent_request(|agents| agents.close_thread(key, revision, current_agent_time()));
    }

    pub fn reopen_agent_thread(&mut self, key: &AgentKey) {
        self.send_agent_request(|agents| agents.reopen_thread(key));
    }

    /// Asks to confirm resuming the thread of the agent row at `key`.
    pub fn ask_agent_resume(&mut self, key: &AgentKey) {
        if !self.closing {
            self.agents.ask_resume(key);
        }
    }

    /// Resumes the thread the Resume confirmation names.
    pub fn confirm_agent_resume(&mut self) {
        self.send_agent_request(AgentsPanel::confirm_resume);
    }

    /// Shows a resumed thread's session: a project's session as its tab, a session outside every
    /// project in the quake window.
    pub(in crate::window_shell) fn open_resumed_session(
        &mut self,
        session: HostSession,
        kind: AgentResumedSessionKind,
    ) {
        match kind {
            AgentResumedSessionKind::Project => self.open_agent_session(session),
            AgentResumedSessionKind::Scratch => {
                self.effects.push(WindowEffect::OpenInQuake(session));
            }
        }
    }

    /// The Resume confirmation, while it shows.
    #[must_use]
    pub fn agent_resume_prompt(&self) -> Option<AgentResumePromptView> {
        self.agents.resume_prompt()
    }

    pub fn cancel_agent_resume(&mut self) {
        self.agents.cancel_resume();
    }

    /// Says in the Agents sidebar, which shows, why the quake window did not show a resumed
    /// session.
    pub fn quake_open_failed(&mut self, message: String) {
        self.agents.show_open_failure(message, current_agent_time());
        self.open_side_panel(SidePanel::Agents);
    }

    /// Searches every closed thread for the words in `text`, which the Closed list shows in place
    /// of the newest.
    pub fn search_agent_closed(&mut self, text: &str) {
        self.send_agent_request(|agents| agents.search_closed(text));
    }

    /// Reads the next page of what the Closed list's search found.
    pub fn more_agent_closed(&mut self) {
        self.send_agent_request(AgentsPanel::more_closed);
    }

    /// Opens the Agents sidebar's Closed list or folds it; returns whether it is open now.
    pub fn toggle_agent_closed_list(&mut self) -> bool {
        self.agents.toggle_closed()
    }

    /// Whether the Agents sidebar's Closed list is open.
    #[must_use]
    pub const fn agent_closed_list_open(&self) -> bool {
        self.agents.closed_open()
    }

    /// Opens the Closed list or folds it, as a previous launch left it.
    pub const fn restore_agent_closed_list(&mut self, open: bool) {
        self.agents.restore_closed_open(open);
    }

    /// Pushes `project`'s branch to GitHub, unless a push of it is under way.
    pub fn push_branch(&mut self, project: &gtl_models::projects::catalogue::ProjectId) {
        self.send_agent_request(|agents| agents.push_branch(project));
    }

    /// Sets the project's box sync override here. Passing `None` restores the server default.
    pub fn update_box_sync(
        &mut self,
        project: &gtl_models::projects::catalogue::ProjectId,
        enabled: Option<bool>,
    ) {
        self.send_agent_request(|agents| agents.update_box_sync(project, enabled));
    }

    /// Asks what Push all would push, for the owner to confirm.
    pub fn ask_push_all(&mut self) {
        self.send_agent_request(AgentsPanel::ask_push_all);
    }

    pub fn confirm_push_all(&mut self) {
        self.send_agent_request(AgentsPanel::confirm_push_all);
    }

    pub fn cancel_push_all(&mut self) {
        self.agents.cancel_push_all();
    }

    /// Answers an agent as the panel showed it at `revision`, unless an answer to it is in flight.
    pub fn answer_agent(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) {
        if self.closing {
            return;
        }
        if let Some(request) = self.agents.answer(key, revision, answer) {
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Shows an agent's session, a scratch companion's in its session's tab: the tab while
    /// attached, otherwise the desktop opens it, which reattaches a stopped tab as the palette
    /// does.
    pub fn open_agent_session(&mut self, session: HostSession) {
        if self.closing {
            return;
        }
        let session = agent_tab_session(session);
        let tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == &session)
            .map(tabs::SessionTab::id);
        match tab {
            Some(id) if self.stop(id).is_none() => {
                let needs_owner = self.capabilities.agents_panel
                    && self.agents.waiting_sessions().contains(&session);
                self.visit_agent_tab(id, needs_owner);
            }
            // The quake keeps its own sessions and opens them itself.
            Some(_) | None if self.capabilities.keeps_own_sessions() => self.open_session(session),
            Some(_) | None => {
                let request = self.agents.open(session);
                self.send(ShellEvent::Agent(request));
            }
        }
    }

    /// Asks the item's app to show it at `link` in the app's own window, raising it with
    /// `activation_token`.
    pub fn reveal_app_item(
        &mut self,
        item: &AppItemKey,
        link: AppLink,
        activation_token: Option<AppActivationToken>,
    ) {
        if !self.closing {
            let request = self.agents.reveal(item, link, activation_token);
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Opens the Agents panel where it shows `key`'s row, unfolding the Closed list for it.
    pub fn reveal_agent(&mut self, key: &AgentKey) {
        if self.open_side_panel(SidePanel::Agents) {
            self.agents.reveal_thread(key);
        }
    }

    /// Pins the session's agents to the top of the Agents sidebar, or unpins them.
    pub fn toggle_agent_pin(&mut self, session: HostSession) {
        self.agents.toggle_pin(session);
    }

    /// The sessions pinned to the top of the Agents sidebar, earliest first.
    #[must_use]
    pub fn pinned_agent_sessions(&self) -> &[HostSession] {
        self.agents.pinned_sessions()
    }

    /// Restores the pins a previous launch kept.
    pub fn restore_agent_pins(&mut self, sessions: impl IntoIterator<Item = HostSession>) {
        self.agents.restore_pins(sessions);
    }
}

/// The session whose tab shows an agent running in `session`: the session itself, or the session
/// a companion accompanies, since a companion shows in its session's tab.
#[must_use]
pub fn agent_tab_session(session: HostSession) -> HostSession {
    session.companion_base().unwrap_or(session)
}
