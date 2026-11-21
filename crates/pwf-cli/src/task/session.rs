mod launch;
pub mod options;
mod process_tree;
pub mod setup;
mod worktree;

use clap::{
    Args, FromArgMatches,
    builder::{PossibleValuesParser, TypedValueParser as _},
};
use pwf_client::{
    confirmation::{ConfirmationPrompt, ConfirmedRequestError},
    pb::{self, SessionWarning, dispatched_session},
    task::TaskClient,
};
use pwf_models::{
    project::ProjectId,
    session::{
        AgentModel, AgentModelError, AgentSelection, PushedPrompt, SessionEffort, SessionIdentity,
        SessionSnippetId, SessionTaskIds,
    },
    task::TaskId,
};

use self::{
    launch::{AgentLaunch, LaunchCommand},
    worktree::{Git, SessionWorktree, SessionWorktreeError},
};
use super::render::{
    render_dry_run, render_missing_program, render_session_aborted, render_session_confirmation,
    render_session_warnings,
};
use crate::{
    confirmation::{
        ConfirmationAnswer, ConfirmationMode, ask_abandonable, confirmed_request_error,
    },
    console::Console,
    render::ConfirmationDialog,
};

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifiers: SessionIdentifiers,
    #[command(flatten)]
    confirmation: ConfirmationArguments,
    /// Show the exact launch command without editing the task or starting anything
    #[arg(long, visible_alias = "dry")]
    pub(crate) dry_run: bool,
    /// Agent to dispatch, optionally through a configured account (omitted: user session settings)
    ///
    /// Accepts `claude` or `codex`, or `AGENT:ACCOUNT` such as `claude:alt` for an account under
    /// `[accounts.AGENT]` in pwf/session.toml
    #[arg(short = 'a', long, value_name = "AGENT[:ACCOUNT]")]
    pub(crate) agent: Option<AgentSelection>,
    /// Prefix text pushed to the agent prompt
    #[arg(short = 'p', long = "push-prompt", value_name = "TEXT")]
    pub(crate) pushed_prompt: Option<PushedPrompt>,
    /// Append saved context snippets in order: -w:ID or --with:ID,ID
    ///
    /// Built-in `w` starts the agent in this session's Git worktree beside the project checkout
    #[arg(short = 'w', long = "with", value_name = "IDS", value_delimiter = ',')]
    pub(crate) snippet_ids: Vec<SessionSnippetId>,
    /// Model override forwarded to the selected agent
    ///
    /// Use `default` or omit the flag to use session settings, then the agent's live configuration
    #[arg(short = 'm', long)]
    pub(crate) model: Option<SessionModelChoice>,
    /// Reasoning effort (omitted: user session settings)
    #[arg(short = 'e', long, value_parser = session_effort_parser())]
    pub(crate) effort: Option<SessionEffort>,
}

fn session_effort_parser() -> impl clap::builder::TypedValueParser<Value = SessionEffort> {
    PossibleValuesParser::new(SessionEffort::ALL.map(SessionEffort::as_str))
        .try_map(|value| value.parse::<SessionEffort>())
}

impl Arguments {
    /// The request for `task_ids`; without them, the options the dispatcher plans each
    /// selection with.
    fn session_request(&self, task_ids: Option<&SessionTaskIds>) -> pb::SessionRequest {
        let selection = self.agent.as_ref();
        pb::SessionRequest {
            task_ids: task_ids
                .into_iter()
                .flat_map(SessionTaskIds::iter)
                .map(ToString::to_string)
                .collect(),
            pushed_prompt: self.pushed_prompt.as_ref().map(ToString::to_string),
            snippet_ids: self.snippet_ids.iter().map(ToString::to_string).collect(),
            agent: selection.map_or(pb::Agent::Unspecified, |selection| selection.agent.into())
                as i32,
            account: selection
                .and_then(|selection| selection.account.as_ref())
                .map(ToString::to_string),
            model_override: match &self.model {
                Some(SessionModelChoice::Concrete(model)) => Some(model.to_string()),
                Some(SessionModelChoice::Configured) | None => None,
            },
            effort: self
                .effort
                .map_or(pb::SessionEffort::Unspecified, Into::into) as i32,
        }
    }

    /// Fails as a missing argument does when the task IDs are absent and no terminal can open
    /// the dispatcher to pick them.
    pub(crate) fn ensure_task_ids_source(
        &self,
        console: Console,
    ) -> Result<(), SessionTaskIdsMissing> {
        if self.identifiers.task_ids.is_none() && !console.fullscreen_terminal() {
            return Err(SessionTaskIdsMissing);
        }
        Ok(())
    }

    /// The options of the command the dispatcher runs, quoted for a shell, as its command line
    /// shows them after the task IDs. Enter there is the confirmation, hence `-y`.
    fn command_line_options(&self) -> String {
        let mut words = Vec::new();
        if let Some(agent) = &self.agent {
            words.extend(["-a".to_string(), agent.to_string()]);
        }
        if let Some(prompt) = &self.pushed_prompt {
            words.extend(["-p".to_string(), prompt.to_string()]);
        }
        if !self.snippet_ids.is_empty() {
            let snippet_ids = self
                .snippet_ids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>();
            words.push(format!("-w:{}", snippet_ids.join(",")));
        }
        if let Some(model) = &self.model {
            words.extend([
                "-m".to_string(),
                match model {
                    SessionModelChoice::Configured => "default".to_string(),
                    SessionModelChoice::Concrete(model) => model.to_string(),
                },
            ]);
        }
        if let Some(effort) = self.effort {
            words.extend(["-e".to_string(), effort.as_str().to_string()]);
        }
        words.push(if self.dry_run { "--dry-run" } else { "-y" }.to_string());
        words
            .iter()
            .map(|word| shell_words::quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// `--model`: a concrete model, or `default` for the configured one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionModelChoice {
    Configured,
    Concrete(AgentModel),
}

impl std::str::FromStr for SessionModelChoice {
    type Err = AgentModelError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.trim().eq_ignore_ascii_case("default") {
            return Ok(Self::Configured);
        }
        value.parse().map(Self::Concrete)
    }
}

#[derive(Args, Debug)]
struct SessionIdentifierArguments {
    /// Task IDs for one session, supplied as one comma-separated value; without them, a
    /// terminal opens a dispatcher to pick them
    #[arg(value_name = "IDS")]
    task_ids_positional: Option<String>,
    #[arg(value_name = "NUMBER", hide = true, requires = "task_ids_positional")]
    task_id_number: Option<String>,
    /// Task IDs for one session, supplied as one comma-separated value
    #[arg(
        long = "id",
        value_name = "IDS",
        conflicts_with = "task_ids_positional"
    )]
    task_ids_flag: Option<SessionTaskIdsInput>,
}

#[derive(Debug)]
pub(crate) struct SessionIdentifiers {
    /// Absent when the dispatcher picks them.
    pub(crate) task_ids: Option<SessionTaskIds>,
}

impl TryFrom<SessionIdentifierArguments> for SessionIdentifiers {
    type Error = clap::Error;

    fn try_from(arguments: SessionIdentifierArguments) -> Result<Self, Self::Error> {
        let task_ids = match (
            arguments.task_ids_flag,
            arguments.task_ids_positional,
            arguments.task_id_number,
        ) {
            (Some(task_ids), ..) => Some(task_ids),
            (None, Some(task_ids), number) => {
                Some(positional_task_ids(&task_ids, number.as_deref())?)
            }
            (None, None, _) => None,
        };
        Ok(Self {
            task_ids: task_ids.map(|task_ids| task_ids.0),
        })
    }
}

/// Joins the split `FOO 1` form, which only a bare project code can start.
fn positional_task_ids(
    task_ids: &str,
    number: Option<&str>,
) -> Result<SessionTaskIdsInput, clap::Error> {
    let joined = match number {
        None => task_ids.to_string(),
        Some(number) if is_split_task_id(task_ids, number) => format!("{task_ids}-{number}"),
        Some(second) => {
            return Err(clap::Error::raw(
                clap::error::ErrorKind::ValueValidation,
                format!(
                    "unexpected task ID argument '{second}' after '{task_ids}': space-separated task IDs are not accepted; supply them as one comma-separated value"
                ),
            ));
        }
    };
    joined.parse().map_err(|error| {
        clap::Error::raw(
            clap::error::ErrorKind::ValueValidation,
            format!("invalid value '{joined}' for '[IDS]': {error}"),
        )
    })
}

fn is_split_task_id(project_code: &str, number: &str) -> bool {
    project_code.parse::<ProjectId>().is_ok()
        && !number.is_empty()
        && number.chars().all(|character| character.is_ascii_digit())
}

impl FromArgMatches for SessionIdentifiers {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        SessionIdentifierArguments::from_arg_matches(matches)?.try_into()
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl Args for SessionIdentifiers {
    fn group_id() -> Option<clap::Id> {
        SessionIdentifierArguments::group_id()
    }

    fn augment_args(command: clap::Command) -> clap::Command {
        SessionIdentifierArguments::augment_args(command)
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        SessionIdentifierArguments::augment_args_for_update(command)
    }
}

#[derive(Debug, Clone)]
struct SessionTaskIdsInput(SessionTaskIds);

impl std::str::FromStr for SessionTaskIdsInput {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let task_ids = raw
            .split(',')
            .map(str::parse::<TaskId>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        SessionTaskIds::try_new(task_ids)
            .map(Self)
            .map_err(|error| error.to_string())
    }
}

#[derive(Args, Debug)]
struct ConfirmationArguments {
    /// Skip the dispatch confirmation (assume yes)
    #[arg(long = "yes", short = 'y')]
    assume_yes: bool,
}

/// `pwf session` without task IDs where no terminal can open the dispatcher; it exits with
/// clap's usage error, as a missing argument does.
#[derive(Debug, thiserror::Error)]
#[error("--id or a positional task ID list is required")]
pub(crate) struct SessionTaskIdsMissing;

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    client: &TaskClient,
) -> anyhow::Result<String> {
    arguments.ensure_task_ids_source(console)?;
    let Some((task_ids, assume_yes)) = session_task_ids(arguments).await? else {
        return Ok(String::new());
    };
    let task_ids = &task_ids;
    let identity = task_ids.identity();
    if arguments.dry_run {
        return run_dry_run(arguments, task_ids, &identity, client).await;
    }
    let prompt = SessionPrompt {
        console,
        mode: console.confirmation_mode(assume_yes)?,
        identity: identity.clone(),
    };
    let start = pb::DispatchSessionStart {
        session: Some(arguments.session_request(Some(task_ids))),
    };
    let outcome = client
        .dispatch_session(start, prompt)
        .await
        .map_err(dispatch_error)?;
    match outcome.outcome {
        Some(dispatched_session::Outcome::InlineLaunch(inline)) => {
            launch_inline(client, task_ids, &identity, inline).await
        }
        Some(dispatched_session::Outcome::Aborted(_)) => Ok(render_session_aborted(&identity)),
        None => Err(anyhow::anyhow!(
            "pwf-server returned an invalid session outcome"
        )),
    }
}

/// The task IDs on the command line, or else those the dispatcher picks, whose Enter confirms
/// them; with whether the dispatch is confirmed already. `None` when the dispatcher was left.
async fn session_task_ids(arguments: &Arguments) -> anyhow::Result<Option<(SessionTaskIds, bool)>> {
    if let Some(task_ids) = &arguments.identifiers.task_ids {
        return Ok(Some((task_ids.clone(), arguments.confirmation.assume_yes)));
    }
    let options = pwf_tui::session_dispatcher::SessionDispatchOptions {
        request: arguments.session_request(None),
        command_line_options: arguments.command_line_options(),
    };
    Ok(pwf_tui::session_dispatcher::run(options)
        .await?
        .map(|task_ids| (task_ids, true)))
}

async fn run_dry_run(
    arguments: &Arguments,
    task_ids: &SessionTaskIds,
    identity: &SessionIdentity,
    client: &TaskClient,
) -> anyhow::Result<String> {
    let dry_run = client
        .plan_session(pb::PlanSessionRequest {
            session: Some(arguments.session_request(Some(task_ids))),
        })
        .await
        .map_err(crate::rpc_error)?;
    let planned = dry_run
        .plan
        .as_ref()
        .and_then(|plan| plan.launch.as_ref())
        .ok_or_else(|| anyhow::anyhow!("pwf-server returned a dry run without a launch"))?;
    let launch = AgentLaunch::try_from(planned.clone())?;
    emit_session_warnings(&dry_run.warnings);
    if launch::resolve_program(launch.program(), launch.working_directory()).is_none() {
        eprintln!("{}", render_missing_program(launch.program()));
    }
    render_dry_run(&dry_run, identity, &launch.preview().render())
}

/// Starts setup last, and only for a program that exists, so that it never runs on for an agent
/// that cannot start: not after a failed Codex thread, and not before an exec that would fail. A
/// setup that cannot start, by contrast, never stops the agent.
async fn launch_inline(
    client: &TaskClient,
    task_ids: &SessionTaskIds,
    identity: &SessionIdentity,
    inline: pb::InlineLaunch,
) -> anyhow::Result<String> {
    let launch = inline
        .launch
        .ok_or_else(|| anyhow::anyhow!("pwf-server returned an inline launch without a plan"))?;
    let launch = AgentLaunch::try_from(launch)?;
    let working_directory = launch.working_directory().to_path_buf();
    if !working_directory.is_dir() {
        return Err(SessionDirectoryMissingError {
            directory: working_directory,
        }
        .into());
    }
    eprintln!("running {identity} inline...");
    let executable = launch::resolve_program(launch.program(), &working_directory);
    let available = executable.is_some();
    let command = launch.prepare(executable).await?;
    if let Some(setup_command) = &inline.setup
        && available
    {
        setup::start_best_effort(client, task_ids, &working_directory, setup_command).await;
    }
    Err(execute_inline(
        &command,
        &working_directory,
        &inline.environment,
    ))
}

/// A launch that would otherwise fail at exec with an error that reads like a missing program.
#[derive(Debug, thiserror::Error)]
#[error(
    "the session directory {} does not exist on this host; a project source inside a worktree may be untracked or absent at the checkout's HEAD",
    directory.display()
)]
struct SessionDirectoryMissingError {
    directory: std::path::PathBuf,
}

fn dispatch_error(error: ConfirmedRequestError<SessionPromptError>) -> anyhow::Error {
    let error = match error {
        ConfirmedRequestError::Prompt(SessionPromptError::Worktree(error)) => {
            return anyhow::Error::new(error).context("cannot prepare the session worktree");
        }
        ConfirmedRequestError::Prompt(error @ SessionPromptError::UnexpectedConfirmation) => {
            return anyhow::Error::new(error);
        }
        ConfirmedRequestError::Prompt(SessionPromptError::Prompt(error)) => {
            ConfirmedRequestError::Prompt(error)
        }
        ConfirmedRequestError::Operation(status) => ConfirmedRequestError::Operation(status),
        ConfirmedRequestError::Unanswered(status) => ConfirmedRequestError::Unanswered(status),
        ConfirmedRequestError::OutcomeUnknown(status) => {
            ConfirmedRequestError::OutcomeUnknown(status)
        }
        ConfirmedRequestError::Protocol(message) => ConfirmedRequestError::Protocol(message),
    };
    confirmed_request_error(error, "session dispatch")
}

struct SessionPrompt {
    console: Console,
    mode: ConfirmationMode,
    identity: SessionIdentity,
}

#[derive(Debug, thiserror::Error)]
enum SessionPromptError {
    #[error(transparent)]
    Prompt(dialoguer::Error),
    #[error(transparent)]
    Worktree(SessionWorktreeError),
    #[error("pwf-server broke the confirmation protocol: expected a session confirmation")]
    UnexpectedConfirmation,
}

impl SessionPrompt {
    /// Reports what precedes the question and returns the dialog when one must be answered.
    fn introduce(
        &self,
        preflight: &pb::SessionDispatchPreflight,
    ) -> Result<Option<ConfirmationDialog>, SessionPromptError> {
        emit_session_warnings(&preflight.warnings);
        let confirmation = preflight
            .confirmation
            .as_ref()
            .ok_or(SessionPromptError::UnexpectedConfirmation)?;
        let resolved_agent = confirmation
            .resolved_agent
            .as_ref()
            .ok_or(SessionPromptError::UnexpectedConfirmation)?;
        warn_when_program_missing(&resolved_agent.program);
        if let Some(worktree) = &confirmation.worktree {
            SessionWorktree::try_from(worktree).map_err(SessionPromptError::Worktree)?;
        }
        Ok((self.mode == ConfirmationMode::Prompt)
            .then(|| render_session_confirmation(confirmation, resolved_agent, &self.identity)))
    }
}

impl ConfirmationPrompt<pb::SessionDispatchPreflight> for SessionPrompt {
    type Error = SessionPromptError;

    fn confirm(
        &self,
        preflight: &pb::SessionDispatchPreflight,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let console = self.console;
        let dialog = self.introduce(preflight);
        async move {
            match dialog? {
                Some(dialog) => ask_abandonable(console, dialog)
                    .await
                    .map(|answer| answer == ConfirmationAnswer::Accepted)
                    .map_err(SessionPromptError::Prompt),
                None => Ok(true),
            }
        }
    }

    /// The agent runs on this host, which may not be the server's, so the worktree is created
    /// here. Doing it before answering means a failure aborts without sending the decision.
    fn after_acceptance(
        &self,
        preflight: &pb::SessionDispatchPreflight,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let worktree = preflight
            .confirmation
            .as_ref()
            .and_then(|confirmation| confirmation.worktree.clone());
        async move {
            let Some(worktree) = worktree else {
                return Ok(());
            };
            let reused_on_other_branch = SessionWorktree::try_from(&worktree)
                .map_err(SessionPromptError::Worktree)?
                .ensure(&Git::default())
                .await
                .map_err(SessionPromptError::Worktree)?;
            if let Some(reused_on_other_branch) = reused_on_other_branch {
                eprintln!("warning: {reused_on_other_branch}");
            }
            Ok(())
        }
    }
}

fn warn_when_program_missing(program: &str) {
    if !launch::program_available(program) {
        eprintln!("{}", render_missing_program(program));
    }
}

fn emit_session_warnings(warnings: &[SessionWarning]) {
    if let Some(rendered) = render_session_warnings(warnings) {
        eprintln!("{rendered}");
    }
}

/// Replaces this process with the agent and returns only when that fails.
#[cfg(unix)]
fn execute_inline(
    command: &LaunchCommand,
    working_directory: &std::path::Path,
    environment: &std::collections::HashMap<String, String>,
) -> anyhow::Error {
    use std::os::unix::process::CommandExt as _;

    let mut process = match inline_process(command, working_directory, environment) {
        Ok(process) => process,
        Err(error) => return error,
    };
    let error = process.exec();
    execution_error(error, command)
}

/// Runs the agent to completion and exits with its code, as replacing this process would.
#[cfg(not(unix))]
fn execute_inline(
    command: &LaunchCommand,
    working_directory: &std::path::Path,
    environment: &std::collections::HashMap<String, String>,
) -> anyhow::Error {
    let mut process = match inline_process(command, working_directory, environment) {
        Ok(process) => process,
        Err(error) => return error,
    };
    match process.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => execution_error(error, command),
    }
}

fn inline_process(
    command: &LaunchCommand,
    working_directory: &std::path::Path,
    environment: &std::collections::HashMap<String, String>,
) -> anyhow::Result<std::process::Command> {
    let mut process = std::process::Command::new(&command.program);
    process
        .args(&command.arguments)
        .current_dir(working_directory)
        .envs(environment);
    if let Some(input) = command.input() {
        let input = unnamed_file_holding(input)
            .map_err(|error| anyhow::Error::new(error).context("writing the agent's prompt"))?;
        process.stdin(input);
    }
    Ok(process)
}

/// A file no directory lists, read from its start; the agent reads its prompt from it as
/// standard input, which only this user can inspect, unlike the process's arguments.
fn unnamed_file_holding(text: &str) -> std::io::Result<std::fs::File> {
    use std::io::{Seek as _, Write as _};

    let mut file = tempfile::tempfile()?;
    file.write_all(text.as_bytes())?;
    file.rewind()?;
    Ok(file)
}

fn execution_error(error: std::io::Error, command: &LaunchCommand) -> anyhow::Error {
    anyhow::Error::new(error).context(format!(
        "executing the inline agent session with {}",
        command.program.to_string_lossy()
    ))
}

#[cfg(test)]
mod tests {
    use super::{ConfirmationMode, SessionPrompt, SessionPromptError};
    use crate::console::Console;

    fn identity() -> pwf_models::session::SessionIdentity {
        pwf_models::session::SessionTaskIds::try_new(["FOO-0001".parse().unwrap()])
            .unwrap()
            .identity()
    }

    fn parsed(arguments: &[&str]) -> super::Arguments {
        let cli = crate::command::parse_argv(arguments.iter().map(ToString::to_string).collect())
            .unwrap();
        match cli.command {
            crate::command::RootCommand::Task(crate::task::Command::Session(arguments)) => {
                Some(arguments)
            }
            _ => None,
        }
        .unwrap()
    }

    #[test]
    fn the_dispatcher_shows_every_given_option_and_confirms_with_enter() {
        let arguments = parsed(&[
            "session",
            "-a",
            "claude:alt",
            "-p",
            "fix it first",
            "-w:w,g",
            "-m",
            "default",
            "-e",
            "high",
        ]);
        assert!(arguments.identifiers.task_ids.is_none());
        assert_eq!(
            arguments.command_line_options(),
            "-a claude:alt -p 'fix it first' -w:w,g -m default -e high -y"
        );
        assert_eq!(
            parsed(&["session", "--dry"]).command_line_options(),
            "--dry-run"
        );
    }

    #[test]
    fn a_missing_confirmation_is_an_error_not_a_decline() {
        let prompt = SessionPrompt {
            console: Console::plain(),
            mode: ConfirmationMode::AssumeYes,
            identity: identity(),
        };
        for preflight in [
            pwf_client::pb::SessionDispatchPreflight::default(),
            pwf_client::pb::SessionDispatchPreflight {
                confirmation: Some(pwf_client::pb::DispatchConfirmation::default()),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                prompt.introduce(&preflight),
                Err(SessionPromptError::UnexpectedConfirmation)
            ));
        }
    }

    #[test]
    fn an_incomplete_planned_worktree_fails_before_any_prompt() {
        let prompt = SessionPrompt {
            console: Console::plain(),
            mode: ConfirmationMode::Prompt,
            identity: identity(),
        };
        let preflight = pwf_client::pb::SessionDispatchPreflight {
            confirmation: Some(pwf_client::pb::DispatchConfirmation {
                resolved_agent: Some(pwf_client::pb::ResolvedAgent {
                    program: "pwf-test-agent".to_string(),
                    ..Default::default()
                }),
                worktree: Some(pwf_client::pb::SessionWorktree::default()),
                ..Default::default()
            }),
            ..Default::default()
        };

        assert!(matches!(
            prompt.introduce(&preflight),
            Err(SessionPromptError::Worktree(_))
        ));
    }
}
