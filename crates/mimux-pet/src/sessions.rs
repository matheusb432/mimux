//! The sessions dashboard: a glance at every open Claude Code session and both usage windows, with
//! two actions, answering a pending question and opening a session in mimux-gui. It follows the
//! server through a link of its own and asks the running pet to open sessions.

mod answer;
mod board;
mod window;

use std::process::{Command, Stdio};

use clap::Args;

use crate::{
    desk, executable,
    panel_window::{PlacementArguments, parse_session_id, place::Placement},
    report::SessionId,
};

#[derive(Args, Debug)]
pub struct SessionsArguments {
    #[command(flatten)]
    placement: PlacementArguments,
    /// A session that finished a turn since the user last looked; repeat for each.
    #[arg(long = "done", value_name = "SESSION_ID", value_parser = parse_session_id)]
    done_session_ids: Vec<SessionId>,
}

/// The command that opens the dashboard placed beside Clawd, marking the sessions he counted as
/// done.
pub fn sessions_command(placement: Placement, done_session_ids: &[SessionId]) -> Command {
    let mut command = executable::command();
    command
        .arg("sessions")
        .args(placement.arguments())
        .args(
            done_session_ids
                .iter()
                .map(|session_id| format!("--done={}", session_id.as_str())),
        )
        // The dashboard runs under X11 like Clawd, so it can stay above him.
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null());
    command
}

pub fn sessions(arguments: &SessionsArguments) -> anyhow::Result<()> {
    window::run(window::DashboardSetup {
        link: std::sync::Arc::new(crate::server_link::ServerLink::start()?),
        runtime_directory: desk::runtime_directory()?,
        placement: arguments.placement.placement(),
        done_session_ids: arguments.done_session_ids.iter().cloned().collect(),
        scale_factor: desk::panel_scale_factor(),
    })
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Command {
        #[command(flatten)]
        arguments: SessionsArguments,
    }

    #[test]
    fn each_done_flag_names_one_session() {
        let command =
            Command::try_parse_from(["sessions", "--done=3f9c2a1e-7b4d", "--done=gus/3f9c2a1e"])
                .unwrap();

        let stems: Vec<&str> = command
            .arguments
            .done_session_ids
            .iter()
            .map(SessionId::as_str)
            .collect();
        assert_eq!(stems, ["3f9c2a1e-7b4d", "gus/3f9c2a1e"]);
        for invalid in ["--done=a b", "--done=gus/", "--done=-oProxyCommand=x/c1"] {
            assert!(
                Command::try_parse_from(["sessions", invalid]).is_err(),
                "{invalid}"
            );
        }
    }
}
