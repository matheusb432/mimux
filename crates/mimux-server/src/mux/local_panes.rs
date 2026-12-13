//! This machine's panes on the multiplexer the server drives: tmux's, or herdr-core's terminals,
//! one per session.

use std::path::{Path, PathBuf};

use mimux_application::ports::{
    AgentInputClient, TerminalPaneClient,
    terminal_activity_client::{
        TerminalActivityClient as _, TerminalActivityInspectionError, TerminalPaneInspection,
    },
};
use mimux_infra::{
    agent_processes::ClaudeProcessEnvironment, herdr_core::HerdrCoreActivity, tmux::Tmux,
};
use mimux_models::{
    SessionName,
    agents::{AgentDialogScreen, AgentInput, AgentResumeCommand},
    terminal::{TerminalCaptureLineCount, TerminalPaneInput, TerminalSessionPanes},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::agents::session_environment::{self, AgentReportPanes, PaneVariables};

/// The panes callers list, read, and type into, and agents run in.
#[derive(Clone)]
pub(crate) enum LocalPanes {
    Tmux(Tmux),
    /// Inspected through the activity's view of herdr-core's events.
    HerdrCore(HerdrCoreActivity),
}

/// The multiplexer server agents run on, by the socket a process in one of its panes finds in
/// `TMUX` or `HC_TERMINAL_SOCKET`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum PaneServer {
    Tmux(PathBuf),
    HerdrCore(PathBuf),
}

impl PaneServer {
    /// The pane of this server that a report's agent names.
    pub(crate) fn report_pane(&self, panes: &AgentReportPanes) -> Option<TerminalPaneId> {
        match self {
            Self::Tmux(socket) => panes.tmux_pane_at(socket),
            Self::HerdrCore(socket) => panes.herdr_core_terminal_at(socket),
        }
    }

    /// The pane of this server a Claude Code process runs in: on tmux, the one its session file
    /// records when its `TMUX` names this server; on herdr-core, the terminal its environment
    /// names.
    pub(crate) fn claude_process_pane(
        &self,
        recorded: Option<TerminalPaneId>,
        environment: &ClaudeProcessEnvironment,
    ) -> Option<TerminalPaneId> {
        match self {
            Self::Tmux(socket) => {
                let server = environment
                    .tmux
                    .as_deref()
                    .and_then(session_environment::tmux_socket_path)?;
                (Path::new(server) == socket).then_some(recorded?)
            }
            Self::HerdrCore(socket) => AgentReportPanes::from_variables(PaneVariables {
                hc_terminal_socket: environment.hc_terminal_socket.as_deref(),
                hc_terminal_id: environment.hc_terminal_id.as_deref(),
                ..PaneVariables::default()
            })
            .herdr_core_terminal_at(socket),
        }
    }
}

impl LocalPanes {
    /// The server these panes run on; `None` where tmux has no socket.
    #[cfg_attr(
        unix,
        expect(
            clippy::unnecessary_wraps,
            reason = "matches other platforms, where tmux has no socket"
        )
    )]
    pub(crate) fn server(&self) -> Option<PaneServer> {
        match self {
            #[cfg(unix)]
            Self::Tmux(_) => Some(PaneServer::Tmux(
                mimux_infra::tmux::default_server_socket_path(),
            )),
            #[cfg(not(unix))]
            Self::Tmux(_) => None,
            Self::HerdrCore(_) => Some(PaneServer::HerdrCore(
                mimux_infra::herdr_core::default_core_socket_path(),
            )),
        }
    }

    /// Each pane's session, foreground process, and title.
    pub(crate) async fn inspect_panes(
        &self,
    ) -> Result<Vec<TerminalPaneInspection>, TerminalActivityInspectionError> {
        match self {
            Self::Tmux(tmux) => tmux.inspect_panes().await,
            Self::HerdrCore(activity) => activity.inspect_panes().await,
        }
    }
}

impl TerminalPaneClient for LocalPanes {
    async fn list_panes(&self) -> anyhow::Result<Vec<TerminalSessionPanes>> {
        match self {
            Self::Tmux(tmux) => tmux.list_panes().await,
            Self::HerdrCore(activity) => activity.core().list_panes().await,
        }
    }

    async fn capture_pane(
        &self,
        pane: TerminalPaneId,
        history_lines: Option<TerminalCaptureLineCount>,
    ) -> anyhow::Result<String> {
        match self {
            Self::Tmux(tmux) => tmux.capture_pane(pane, history_lines).await,
            Self::HerdrCore(activity) => activity.core().capture_pane(pane, history_lines).await,
        }
    }

    async fn send_input(
        &self,
        pane: TerminalPaneId,
        input: &TerminalPaneInput,
    ) -> anyhow::Result<()> {
        match self {
            Self::Tmux(tmux) => tmux.send_input(pane, input).await,
            Self::HerdrCore(activity) => activity.core().send_input(pane, input).await,
        }
    }
}

impl AgentInputClient for LocalPanes {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        match self {
            Self::Tmux(tmux) => tmux.send_agent_input(pane, input).await,
            Self::HerdrCore(activity) => activity.core().send_agent_input(pane, input).await,
        }
    }

    async fn read_agent_screen(&self, pane: TerminalPaneId) -> anyhow::Result<AgentDialogScreen> {
        match self {
            Self::Tmux(tmux) => tmux.read_agent_screen(pane).await,
            Self::HerdrCore(activity) => activity.core().read_agent_screen(pane).await,
        }
    }

    async fn send_resume_command(
        &self,
        session: &SessionName,
        command: &AgentResumeCommand,
    ) -> anyhow::Result<()> {
        match self {
            Self::Tmux(tmux) => tmux.send_resume_command(session, command).await,
            Self::HerdrCore(activity) => {
                activity.core().send_resume_command(session, command).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(variables: &[(&str, &str)]) -> ClaudeProcessEnvironment {
        let value = |name: &str| {
            variables
                .iter()
                .find(|(candidate, _)| *candidate == name)
                .map(|(_, value)| (*value).to_owned())
        };
        ClaudeProcessEnvironment {
            claude_config_dir: None,
            tmux: value("TMUX"),
            hc_terminal_id: value("HC_TERMINAL_ID"),
            hc_terminal_socket: value("HC_TERMINAL_SOCKET"),
        }
    }

    #[test]
    fn each_server_takes_the_pane_its_own_socket_names() {
        let tmux = PaneServer::Tmux("/tmp/tmux-1000/default".into());
        let core = PaneServer::HerdrCore("/run/user/1000/herdr-core/default.sock".into());
        let both = AgentReportPanes::from_variables(PaneVariables {
            tmux: Some("/tmp/tmux-1000/default,9,0"),
            tmux_pane: Some("%4"),
            hc_terminal_socket: Some("/run/user/1000/herdr-core/default.sock"),
            hc_terminal_id: Some("t7"),
        });

        assert_eq!(tmux.report_pane(&both), Some(TerminalPaneId::new(4)));
        assert_eq!(core.report_pane(&both), Some(TerminalPaneId::new(7)));
        let elsewhere = PaneServer::HerdrCore("/tmp/hc-test/default.sock".into());
        assert_eq!(elsewhere.report_pane(&both), None);
    }

    #[test]
    fn a_claude_process_runs_in_the_pane_its_environment_places_on_the_server() {
        let tmux = PaneServer::Tmux("/tmp/tmux-1000/default".into());
        let core = PaneServer::HerdrCore("/run/user/1000/herdr-core/default.sock".into());
        let in_tmux = environment(&[("TMUX", "/tmp/tmux-1000/default,9,0")]);
        let in_core = environment(&[
            (
                "HC_TERMINAL_SOCKET",
                "/run/user/1000/herdr-core/default.sock",
            ),
            ("HC_TERMINAL_ID", "t3"),
        ]);
        let recorded = Some(TerminalPaneId::new(12));

        assert_eq!(
            tmux.claude_process_pane(recorded, &in_tmux),
            Some(TerminalPaneId::new(12))
        );
        assert_eq!(tmux.claude_process_pane(None, &in_tmux), None);
        assert_eq!(tmux.claude_process_pane(recorded, &in_core), None);
        assert_eq!(
            core.claude_process_pane(recorded, &in_core),
            Some(TerminalPaneId::new(3))
        );
        assert_eq!(core.claude_process_pane(recorded, &in_tmux), None);
    }
}
