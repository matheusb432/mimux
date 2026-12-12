//! Starts the agent on this host, where it runs: finds its program, prepares provider state, and
//! builds its process from the server's launch description.

mod claude;
mod codex;
mod codex_app_server;

use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
};

use pwf_client::pb;
use pwf_models::session::{Agent, CodexThreadId, SessionEffort, SessionWorkingDirectory};

use self::codex::CodexLaunchError;

/// What the server planned for the agent, parsed from the wire at this boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct AgentLaunch {
    agent: Agent,
    program: String,
    title: String,
    working_directory: PathBuf,
    prompt: String,
    model: Option<String>,
    effort: SessionEffort,
}

#[derive(Debug, thiserror::Error)]
#[error("pwf-server planned a launch without {0}")]
pub(super) struct IncompleteLaunchError(&'static str);

impl TryFrom<pb::AgentLaunch> for AgentLaunch {
    type Error = IncompleteLaunchError;

    fn try_from(launch: pb::AgentLaunch) -> Result<Self, Self::Error> {
        let resolved = launch
            .resolved_agent
            .ok_or(IncompleteLaunchError("an agent"))?;
        let agent = pb::Agent::try_from(resolved.agent)
            .ok()
            .and_then(|agent| Agent::try_from(agent).ok())
            .ok_or(IncompleteLaunchError("an agent"))?;
        let effort = pb::SessionEffort::try_from(resolved.effort)
            .ok()
            .and_then(|effort| SessionEffort::try_from(effort).ok())
            .ok_or(IncompleteLaunchError("a reasoning effort"))?;
        if resolved.program.is_empty() {
            return Err(IncompleteLaunchError("a program"));
        }
        let working_directory =
            SessionWorkingDirectory::try_from_path(Path::new(&launch.project_path))
                .map_err(|_| IncompleteLaunchError("a working directory"))?;
        Ok(Self {
            agent,
            program: resolved.program,
            title: launch.title,
            working_directory: working_directory.into_inner().into(),
            prompt: launch.prompt,
            model: resolved.model,
            effort,
        })
    }
}

impl AgentLaunch {
    pub(super) fn working_directory(&self) -> &Path {
        &self.working_directory
    }

    pub(super) fn program(&self) -> &str {
        &self.program
    }

    /// Builds the process a real launch would run, without starting anything or creating any
    /// provider state.
    pub(super) fn preview(&self) -> LaunchCommand {
        match self.agent {
            Agent::Claude => claude::command(self),
            Agent::Codex => codex::preview(self),
        }
    }

    /// Builds the process to run, creating any provider state it needs first. Blocking work runs
    /// on its own thread so that this single-threaded runtime stays responsive.
    pub(super) async fn prepare(
        self,
        executable: Option<PathBuf>,
    ) -> Result<LaunchCommand, PrepareLaunchError> {
        let program =
            executable.map_or_else(|| OsString::from(&self.program), PathBuf::into_os_string);
        let mut command = match self.agent {
            Agent::Claude => claude::command(&self),
            Agent::Codex => {
                let program = program.clone();
                tokio::task::spawn_blocking(move || codex::prepare(&self, &program))
                    .await
                    .map_err(PrepareLaunchError::Stopped)?
                    .map_err(PrepareLaunchError::Codex)?
            }
        };
        command.program = program;
        Ok(command)
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum PrepareLaunchError {
    #[error("Codex was not launched")]
    Codex(#[source] CodexLaunchError),
    #[error("the Codex preparation stopped unexpectedly")]
    Stopped(#[source] tokio::task::JoinError),
}

/// One agent process, with hostile values kept as separate arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LaunchCommand {
    pub(super) program: OsString,
    pub(super) arguments: Vec<String>,
    pub(super) prompt_route: Option<PromptRoute>,
    /// The Codex thread the command resumes, which a real launch created.
    pub(super) codex_thread: Option<CodexThreadId>,
}

/// How the prompt reaches the agent instead of its arguments, which any process listing on the
/// host shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PromptRoute {
    /// The agent reads it on standard input.
    Input(String),
    /// Queued on the Codex thread the command resumes, which starts it as its first turn.
    Queued { thread_id: String, prompt: String },
}

impl LaunchCommand {
    fn new(program: &str) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            prompt_route: None,
            codex_thread: None,
        }
    }

    fn flag(mut self, flag: &str, value: impl Into<String>) -> Self {
        self.arguments.push(flag.to_string());
        self.arguments.push(value.into());
        self
    }

    fn positional(mut self, value: impl Into<String>) -> Self {
        self.arguments.push(value.into());
        self
    }

    /// Ends option parsing, so a prompt that looks like a flag stays the prompt.
    fn guarded(mut self, prompt: &str) -> Self {
        self.arguments.push("--".to_string());
        self.arguments.push(prompt.to_string());
        self
    }

    fn piped(mut self, prompt: &str) -> Self {
        self.prompt_route = Some(PromptRoute::Input(prompt.to_string()));
        self
    }

    fn queued(mut self, thread_id: &str, prompt: &str) -> Self {
        self.prompt_route = Some(PromptRoute::Queued {
            thread_id: thread_id.to_string(),
            prompt: prompt.to_string(),
        });
        self
    }

    /// What the agent reads on its standard input.
    pub(super) fn input(&self) -> Option<&str> {
        match &self.prompt_route {
            Some(PromptRoute::Input(input)) => Some(input),
            Some(PromptRoute::Queued { .. }) | None => None,
        }
    }

    /// The command as a POSIX shell would run it, after the step that hands it its prompt.
    pub(super) fn render(&self) -> String {
        let program = self.program.to_string_lossy();
        let command = std::iter::once(program.as_ref())
            .chain(self.arguments.iter().map(String::as_str))
            .map(shell_words::quote)
            .collect::<Vec<_>>()
            .join(" ");
        match &self.prompt_route {
            Some(PromptRoute::Input(input)) => {
                format!("printf '%s' {} | {command}", shell_words::quote(input))
            }
            Some(PromptRoute::Queued { thread_id, prompt }) => format!(
                "{} queue --thread {} --message {} && {command}",
                shell_words::quote(&program),
                shell_words::quote(thread_id),
                shell_words::quote(prompt)
            ),
            None => command,
        }
    }
}

/// Looks `program` up as this host would run it, with no shell.
pub(super) fn program_available(program: &str) -> bool {
    std::env::current_dir().is_ok_and(|directory| resolve_program(program, &directory).is_some())
}

pub(super) fn resolve_program(program: &str, directory: &Path) -> Option<PathBuf> {
    program_found(program, std::env::var_os("PATH").as_deref(), directory)
}

fn program_found(program: &str, search_path: Option<&OsStr>, directory: &Path) -> Option<PathBuf> {
    let program = Path::new(program);
    if program.components().count() > 1 {
        return executable(&directory.join(program));
    }
    std::env::split_paths(search_path?)
        .find_map(|entry| executable(&directory.join(entry).join(program)))
}

#[cfg(unix)]
fn executable(path: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt as _;

    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
        .then(|| path.to_path_buf())
}

#[cfg(not(unix))]
fn executable(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    let extensions = std::env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    extensions
        .to_string_lossy()
        .split(';')
        .filter(|extension| !extension.is_empty())
        .find_map(|extension| {
            let mut candidate = path.as_os_str().to_owned();
            candidate.push(extension);
            Path::new(&candidate)
                .is_file()
                .then(|| PathBuf::from(candidate))
        })
}

#[cfg(test)]
mod tests {
    use pwf_models::session::{Agent, SessionEffort};

    use super::*;

    pub(super) fn launch(agent: Agent) -> AgentLaunch {
        AgentLaunch {
            agent,
            program: agent.as_str().to_string(),
            title: "foo1 :: title".to_string(),
            working_directory: "/projects/foo".into(),
            prompt: "prompt".to_string(),
            model: None,
            effort: SessionEffort::High,
        }
    }

    fn wire_launch() -> pb::AgentLaunch {
        pb::AgentLaunch {
            resolved_agent: Some(pb::ResolvedAgent {
                agent: pb::Agent::Claude as i32,
                program: "claude".to_string(),
                effort: pb::SessionEffort::Xhigh as i32,
                ..Default::default()
            }),
            project_path: "/projects/foo".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn a_wire_launch_parses_every_field_it_needs() {
        let parsed = AgentLaunch::try_from(wire_launch()).unwrap();
        assert_eq!(parsed.agent, Agent::Claude);
        assert_eq!(parsed.effort, SessionEffort::XHigh);
        assert_eq!(parsed.working_directory(), Path::new("/projects/foo"));

        let incomplete = |break_launch: fn(&mut pb::AgentLaunch)| {
            let mut broken = wire_launch();
            break_launch(&mut broken);
            AgentLaunch::try_from(broken).is_err()
        };
        assert!(incomplete(|launch| launch.resolved_agent = None));
        assert!(incomplete(|launch| {
            if let Some(resolved) = &mut launch.resolved_agent {
                resolved.agent = pb::Agent::Unspecified as i32;
            }
        }));
        assert!(incomplete(|launch| {
            if let Some(resolved) = &mut launch.resolved_agent {
                resolved.program.clear();
            }
        }));
        assert!(incomplete(|launch| launch.project_path.clear()));
        assert!(incomplete(|launch| {
            launch.project_path = "relative/foo".to_string();
        }));
        assert!(incomplete(|launch| {
            if let Some(resolved) = &mut launch.resolved_agent {
                resolved.effort = pb::SessionEffort::Unspecified as i32;
            }
        }));
    }

    #[test]
    fn a_rendered_command_quotes_each_argument_for_a_shell() {
        let command = LaunchCommand::new("codex")
            .flag("-c", "model_reasoning_effort=\"max\"")
            .guarded("two words");

        assert_eq!(
            command.render(),
            r#"codex -c 'model_reasoning_effort="max"' -- 'two words'"#
        );
    }

    #[test]
    fn a_rendered_command_hands_over_its_prompt_first() {
        let piped = LaunchCommand::new("claude")
            .flag("--name", "foo1")
            .piped("it's\n--first");
        assert_eq!(
            piped.render(),
            "printf '%s' 'it'\\''s\n--first' | claude --name foo1"
        );

        let queued = LaunchCommand::new("codex")
            .positional("resume")
            .positional("thr-1")
            .queued("thr-1", "--first");
        assert_eq!(
            queued.render(),
            "codex queue --thread thr-1 --message --first && codex resume thr-1"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_probe_finds_only_executable_files() {
        use std::{fs, os::unix::fs::PermissionsExt as _};

        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let program = second.path().join("agent");
        fs::write(&program, "").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let plain = second.path().join("plain");
        fs::write(&plain, "").unwrap();
        fs::set_permissions(&plain, fs::Permissions::from_mode(0o644)).unwrap();
        fs::create_dir(second.path().join("folder")).unwrap();
        let search_path = std::env::join_paths([first.path(), second.path()]).unwrap();
        let search_path = Some(search_path.as_os_str());

        assert!(program_found("agent", search_path, first.path()).is_some());
        assert!(program_found("plain", search_path, first.path()).is_none());
        assert!(program_found("folder", search_path, first.path()).is_none());
        assert!(program_found("missing", search_path, first.path()).is_none());
        assert!(program_found("agent", None, first.path()).is_none());
        assert!(program_found(program.to_str().unwrap(), None, first.path()).is_some());
        assert!(program_found(plain.to_str().unwrap(), search_path, first.path()).is_none());
    }
}
