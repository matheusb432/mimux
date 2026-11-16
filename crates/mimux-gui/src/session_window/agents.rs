//! The Agents sidebar's commands and periodic redraw, the Resume confirmation it opens, and the
//! quake window that shows a resumed session outside every project.

use gtk4::prelude::*;
use mimux_client::local_server::usage_display;
use mimux_gui::window_shell::{agents::current_agent_time, side_panel::SidePanel};
use mimux_models::HostSession;

use super::{Chrome, SessionWindow};
use crate::{agents_panel::AgentsPanelCommand, agents_resume_modal::ResumeModal, instance};

impl SessionWindow {
    /// Shows `session` as the Agents panel's Open does, once the desktop connected.
    pub(crate) fn open_session_when_connected(&self, session: HostSession) {
        self.shell.borrow_mut().open_session_when_connected(session);
        self.refresh();
    }

    /// Reads the usage account choices again and redraws an open Agents panel with them, as its
    /// elapsed times and usage foot change without a redraw of the window.
    pub(super) fn refresh_agents(&self) {
        let Chrome::Main(main) = &self.chrome else {
            return;
        };
        main.usage_choices.replace(usage_display::choices());
        let panel = {
            let shell = self.shell.borrow();
            if !shell.shows_side_panel(SidePanel::Agents) {
                return;
            }
            shell.agents_panel(current_agent_time(), &main.usage_choices.borrow())
        };
        main.agents.show(&panel);
    }

    pub(super) fn agents_command(&self, command: AgentsPanelCommand) {
        let remembered = matches!(
            command,
            AgentsPanelCommand::TogglePin(_) | AgentsPanelCommand::ToggleClosed
        );
        {
            let mut shell = self.shell.borrow_mut();
            match command {
                AgentsPanelCommand::Answer {
                    key,
                    revision,
                    answer,
                } => shell.answer_agent(&key, revision, answer),
                AgentsPanelCommand::Open(session) => shell.open_agent_session(session),
                AgentsPanelCommand::TogglePin(session) => shell.toggle_agent_pin(session),
                AgentsPanelCommand::Reveal { item, link } => shell.reveal_app_item(&item, link),
                AgentsPanelCommand::Close { key, revision } => {
                    shell.close_agent_thread(&key, revision);
                }
                AgentsPanelCommand::Reopen(key) => shell.reopen_agent_thread(&key),
                AgentsPanelCommand::AskResume(key) => shell.ask_agent_resume(&key),
                AgentsPanelCommand::ConfirmResume => shell.confirm_agent_resume(),
                AgentsPanelCommand::CancelResume => shell.cancel_agent_resume(),
                AgentsPanelCommand::ToggleClosed => {
                    shell.toggle_agent_closed_list();
                }
            }
        }
        if remembered {
            self.save_window_state(true);
        }
        self.refresh();
    }

    /// Whether the Resume confirmation shows, holding the keyboard.
    pub(super) fn resume_open(&self) -> bool {
        self.open_resume().is_some()
    }

    /// The Resume confirmation, while it shows.
    pub(super) fn open_resume(&self) -> Option<&ResumeModal> {
        match &self.chrome {
            Chrome::Main(main) => Some(main.resume.as_ref()).filter(|resume| resume.is_open()),
            Chrome::Quake(_) | Chrome::Ask(_) => None,
        }
    }

    /// Has the port's quake window show `session`, a resumed thread's session outside every
    /// project, starting the quake when none runs; the Agents sidebar says why when it cannot.
    pub(super) fn open_in_quake(&self, session: &HostSession) {
        let display = WidgetExt::display(&self.window);
        if let Err(error) = instance::open_in_quake(self.port, session, &display) {
            eprintln!("launching the quake window to show `{session}` failed: {error:#}");
            let message = format!(
                "{} is outside every project, and the quake window couldn't show it: {error:#}",
                session.name()
            );
            self.shell.borrow_mut().quake_open_failed(message);
            self.refresh();
        }
    }
}
