//! Runs a command line in the shell of a new project or scratch session, or of an idle session,
//! and saves a new project session as a tab so the running mimux-gui shows it.

use mimux_client::{MimuxClient, RpcError, host_request, request};
use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, ScratchSessionBase, SessionName,
    terminal::TerminalCommandLine, terminal_activity::TerminalPaneId,
};
use mimux_wire::pb::{self, run_terminal_command_request};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    /// New session of this project ID.
    project: Option<String>,
    /// New session outside projects, named this or this-N.
    scratch: Option<String>,
    /// Running session idle at its shell.
    session: Option<String>,
    host: Option<String>,
    /// Absolute directory for a new session.
    directory: Option<String>,
    /// One shell command line.
    command: String,
    /// For session: type even if it is busy.
    allow_busy: Option<bool>,
    /// Save a new project session as a mimux-gui tab; defaults to true.
    tab: Option<bool>,
}

/// Where a command runs, decoded from the parameters.
pub(crate) struct RunTarget {
    pub(crate) host: Option<RemoteHost>,
    pub(crate) place: Place,
}

pub(crate) enum Place {
    New {
        session: NewSession,
        /// Absent for the project's directory or the home directory.
        directory: Option<ProjectPath>,
    },
    /// The pane a running session shows.
    Existing(SessionName),
}

pub(crate) enum NewSession {
    Project(ProjectId),
    Scratch(ScratchSessionBase),
}

impl RunTarget {
    /// Reads one of `project`, `scratch`, or `session`, with `directory` only for a new session.
    fn parse(
        project: Option<&str>,
        scratch: Option<&str>,
        session: Option<&str>,
        host: Option<&str>,
        directory: Option<String>,
    ) -> Result<Self, ToolError> {
        let host = host.map(vocabulary::parse_host).transpose()?;
        let scratch = scratch.map(parse_scratch).transpose()?;
        let place = match (project, scratch, session) {
            (Some(project), None, None) => {
                new_place(NewSession::Project(parse_project(project)?), directory)?
            }
            (None, Some(base), None) => new_place(NewSession::Scratch(base), directory)?,
            (None, None, Some(session)) => existing_place(session, directory.as_deref())?,
            _ => {
                return Err(ToolError::InvalidInput(
                    "give one of project, scratch, or session".to_owned(),
                ));
            }
        };
        Ok(Self { host, place })
    }
}

pub(crate) fn parse_project(raw: &str) -> Result<ProjectId, ToolError> {
    ProjectId::try_new(raw.to_owned())
        .map_err(|_| ToolError::InvalidInput(format!("{raw:?} is not a project ID")))
}

pub(crate) fn parse_scratch(raw: &str) -> Result<ScratchSessionBase, ToolError> {
    ScratchSessionBase::try_new(vocabulary::parse_session(raw)?)
        .map_err(|error| ToolError::InvalidInput(error.to_string()))
}

/// A new session, in `directory` when it names an absolute one.
pub(crate) fn new_place(
    session: NewSession,
    directory: Option<String>,
) -> Result<Place, ToolError> {
    let directory = directory
        .map(|directory| {
            ProjectPath::try_new(directory.into())
                .map_err(|_| ToolError::InvalidInput("directory must be absolute".to_owned()))
        })
        .transpose()?;
    Ok(Place::New { session, directory })
}

/// The running session `raw` names, which takes no directory.
pub(crate) fn existing_place(raw: &str, directory: Option<&str>) -> Result<Place, ToolError> {
    if directory.is_some() {
        return Err(ToolError::InvalidInput(
            "directory applies only to a new session".to_owned(),
        ));
    }
    vocabulary::parse_session(raw).map(Place::Existing)
}

/// Where a command ran.
pub(crate) struct Ran {
    pub(crate) session: SessionName,
    pub(crate) pane: TerminalPaneId,
    /// Whether the run started the session.
    pub(crate) created: bool,
}

/// Whether a new session's tab was saved, with why not.
pub(crate) enum Tab {
    Saved,
    NotSaved(String),
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let target = RunTarget::parse(
        parameters.project.as_deref(),
        parameters.scratch.as_deref(),
        parameters.session.as_deref(),
        parameters.host.as_deref(),
        parameters.directory,
    )?;
    let busy_allowed = parameters.allow_busy.unwrap_or(false);
    if busy_allowed && !matches!(target.place, Place::Existing(_)) {
        return Err(ToolError::InvalidInput(
            "allow_busy applies only to session".to_owned(),
        ));
    }
    let command = TerminalCommandLine::try_new(parameters.command)
        .map_err(|error| ToolError::InvalidInput(error.to_string()))?;
    let connection = server.connect().await?;
    let ran = run(&connection.client, &target, &command, busy_allowed, false).await?;
    let tab = if parameters.tab.unwrap_or(true) && starts_project_session(&target, &ran) {
        Some(save_tab(&connection.client, target.host.as_ref(), &ran.session).await)
    } else {
        None
    };
    let mut text = String::new();
    render_ran(
        &ran.session,
        Some(ran.pane),
        ran.created,
        tab.as_ref(),
        &mut text,
    );
    Ok(text)
}

/// Types `command` and Enter into `target`'s shell, only when it is of the POSIX family if
/// `posix_shell_required`.
pub(crate) async fn run(
    client: &MimuxClient,
    target: &RunTarget,
    command: &TerminalCommandLine,
    busy_allowed: bool,
    posix_shell_required: bool,
) -> Result<Ran, ToolError> {
    let (place, directory) = match &target.place {
        Place::New {
            session: NewSession::Project(project),
            directory,
        } => (
            run_terminal_command_request::Target::ProjectId(project.to_string()),
            directory.as_ref(),
        ),
        Place::New {
            session: NewSession::Scratch(base),
            directory,
        } => (
            run_terminal_command_request::Target::ScratchNameBase(
                base.as_session_name().to_string(),
            ),
            directory.as_ref(),
        ),
        Place::Existing(session) => (
            run_terminal_command_request::Target::SessionName(session.to_string()),
            None,
        ),
    };
    let ran = client
        .terminal_sessions()
        .run_terminal_command(host_request(pb::RunTerminalCommandRequest {
            host: target.host.as_ref().map(ToString::to_string),
            target: Some(place),
            directory: directory.map(ToString::to_string),
            command: command.as_ref().to_owned(),
            busy_allowed,
            posix_shell_required,
            idle_session_name: None,
        }))
        .await
        .map_err(|status| typing_error(RpcError::from(status)))?
        .into_inner();
    Ok(Ran {
        session: SessionName::try_new(ran.session_name).map_err(|_| {
            ToolError::InvalidResponse {
                what: "run",
                source: mimux_wire::DecodeModelError::InvalidField("session_name"),
            }
        })?,
        pane: TerminalPaneId::new(ran.pane_id),
        created: ran.created,
    })
}

/// A failed request that types a command, which may have typed it when its answer did not
/// arrive.
pub(crate) fn typing_error(error: RpcError) -> ToolError {
    if error.requires_reconciliation() {
        ToolError::RunUncertain(error)
    } else {
        ToolError::Rpc(error)
    }
}

/// Whether `ran` started a new session of a project, which a saved tab shows.
pub(crate) const fn starts_project_session(target: &RunTarget, ran: &Ran) -> bool {
    ran.created
        && matches!(
            target.place,
            Place::New {
                session: NewSession::Project(_),
                ..
            }
        )
}

/// Saves `session` as a tab of the active profile, which mimux-gui shows without a new window.
pub(crate) async fn save_tab(
    client: &MimuxClient,
    host: Option<&RemoteHost>,
    session: &SessionName,
) -> Tab {
    let profile = match client.active_profile().await {
        Ok(Some(profile)) => profile,
        Ok(None) => return Tab::NotSaved("no profile is active".to_owned()),
        Err(error) => return Tab::NotSaved(error.message().to_owned()),
    };
    let saved = client
        .profile_terminal_tabs()
        .open_profile_terminal_tab(request(pb::OpenProfileTerminalTabRequest {
            profile_id: *profile.id().as_ref(),
            session_name: session.to_string(),
            host: host.map(ToString::to_string),
            insert_after: None,
        }))
        .await;
    match saved {
        Ok(_) => Tab::Saved,
        Err(status) => Tab::NotSaved(format!(
            "{} in profile {}",
            status.message(),
            profile.name()
        )),
    }
}

/// `session: mux-1`, `pane: %4`, `created: true`, and the tab's outcome, one header per line.
pub(crate) fn render_ran(
    session: &SessionName,
    pane: Option<TerminalPaneId>,
    created: bool,
    tab: Option<&Tab>,
    text: &mut String,
) {
    use std::fmt::Write as _;

    let _ = writeln!(text, "session: {session}");
    if let Some(pane) = pane {
        let _ = writeln!(text, "pane: {}", vocabulary::pane_text(pane));
    }
    let _ = writeln!(text, "created: {created}");
    match tab {
        None => {}
        Some(Tab::Saved) => text.push_str("tab: saved\n"),
        Some(Tab::NotSaved(reason)) => {
            let _ = writeln!(text, "tab: not saved: {}", vocabulary::reason_text(reason));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(
        project: Option<&str>,
        scratch: Option<&str>,
        session: Option<&str>,
        directory: Option<&str>,
    ) -> Result<RunTarget, ToolError> {
        RunTarget::parse(
            project,
            scratch,
            session,
            None,
            directory.map(str::to_owned),
        )
    }

    #[test]
    fn a_target_is_one_new_or_existing_session_with_a_directory_only_when_new() {
        assert!(matches!(
            target(Some("MUX"), None, None, Some("/src")),
            Ok(RunTarget {
                place: Place::New {
                    session: NewSession::Project(_),
                    directory: Some(_),
                },
                ..
            })
        ));
        assert!(matches!(
            target(None, Some("build"), None, None),
            Ok(RunTarget {
                place: Place::New {
                    session: NewSession::Scratch(_),
                    directory: None,
                },
                ..
            })
        ));
        assert!(matches!(
            target(None, None, Some("mux"), None),
            Ok(RunTarget {
                place: Place::Existing(_),
                ..
            })
        ));
        for refused in [
            target(None, None, None, None),
            target(Some("MUX"), None, Some("mux"), None),
            target(None, None, Some("mux"), Some("/src")),
            target(Some("MUX"), None, None, Some("relative")),
            target(None, Some("scratch-work"), None, None),
        ] {
            assert!(
                matches!(refused, Err(ToolError::InvalidInput(_))),
                "a target decoded"
            );
        }
    }

    #[test]
    fn runs_report_the_session_pane_and_tab() {
        let session = SessionName::try_new("mux-1".to_owned()).unwrap();
        let render = |pane, created, tab: Option<Tab>| {
            let mut text = String::new();
            render_ran(&session, pane, created, tab.as_ref(), &mut text);
            text
        };

        assert_eq!(
            render(Some(TerminalPaneId::new(4)), true, Some(Tab::Saved)),
            "session: mux-1\npane: %4\ncreated: true\ntab: saved\n"
        );
        assert_eq!(
            render(
                Some(TerminalPaneId::new(4)),
                true,
                Some(Tab::NotSaved("no profile is active".to_owned()))
            ),
            "session: mux-1\npane: %4\ncreated: true\ntab: not saved: no profile is active\n"
        );
        assert_eq!(
            render(None, false, None),
            "session: mux-1\ncreated: false\n"
        );
    }
}
