//! Defines root parsing and top-level command selection.

use std::fmt;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, error::ErrorKind};

use crate::{group, note, project, scope, task};

#[path = "../../cli_version.rs"]
mod cli_version;

pub const PWF_COMMAND: CommandName = CommandName {
    name: "pwf",
    parent: None,
};
pub const DOCTOR_COMMAND: CommandName = PWF_COMMAND.subcommand("doctor");
pub(crate) const SERVER_COMMAND: CommandName = PWF_COMMAND.subcommand("server");
pub(crate) const SESSION_SETUP_COMMAND: CommandName = PWF_COMMAND.subcommand("session-setup");
pub(crate) const SERVER_INSTALL_COMMAND: CommandName = SERVER_COMMAND.subcommand("install");
pub(crate) const SERVER_START_COMMAND: CommandName = SERVER_COMMAND.subcommand("start");
pub(crate) const SERVER_RESTART_COMMAND: CommandName = SERVER_COMMAND.subcommand("restart");
pub(crate) const SERVER_STATUS_COMMAND: CommandName = SERVER_COMMAND.subcommand("status");

/// Binds a clap command name and its full invocation for recovery messages.
pub struct CommandName {
    name: &'static str,
    parent: Option<&'static Self>,
}

impl CommandName {
    const fn subcommand(&'static self, name: &'static str) -> Self {
        Self {
            name,
            parent: Some(self),
        }
    }

    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }
}

impl fmt::Display for CommandName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(parent) = self.parent {
            write!(formatter, "{parent} ")?;
        }
        formatter.write_str(self.name)
    }
}

/// Manages tasks and project notes across configured projects.
#[derive(Debug)]
pub struct Cli {
    pub command: RootCommand,
    pub(crate) context: clap::Command,
    pub port: Option<pwf_client::ConfiguredServerPort>,
}

impl Cli {
    fn inheriting_port(self, port: Option<pwf_client::ConfiguredServerPort>) -> Self {
        Self {
            port: self.port.or(port),
            ..self
        }
    }
}

#[derive(Debug)]
pub enum RootCommand {
    Tui(pwf_tui::Arguments),
    Doctor(crate::doctor::Arguments),
    Server(crate::server::Arguments),
    Project(project::Arguments),
    Scope(scope::Arguments),
    Task(task::Command),
    Group(group::Arguments),
    Note(note::Arguments),
    SessionSetup(task::session::setup::Arguments),
}

#[derive(Parser, Debug)]
#[command(
    name = PWF_COMMAND.name(),
    version = cli_version::VERSION.as_str(),
    about,
    long_about = None,
    arg_required_else_help = true,
    styles = clap_cargo::style::CLAP_STYLING
)]
struct ParsedCli {
    /// Port of the mimux-server instance to reach, for this command and the processes it starts.
    /// Defaults to `MIMUX_PORT`, then `server.port` in Mimux's configuration, then 7681.
    #[arg(long, global = true, value_name = "PORT")]
    port: Option<pwf_client::ConfiguredServerPort>,
    #[command(subcommand)]
    command: ParsedRootCommand,
}

#[derive(Subcommand, Debug)]
enum ParsedRootCommand {
    /// Browse, create, and manage tasks and notes in an interactive terminal.
    Tui(pwf_tui::Arguments),
    /// Check the tasks module's health and show recovery actions without changing state.
    #[command(name = DOCTOR_COMMAND.name())]
    Doctor(crate::doctor::Arguments),
    /// Report the tasks module that mimux-server hosts; mimux starts and stops it.
    #[command(name = SERVER_COMMAND.name())]
    Server(crate::server::Arguments),
    /// Manages registered projects.
    Project(project::Arguments),
    /// Shows this box's default project scope for task lists and the terminal UI, which the
    /// active mimux profile sets.
    Scope(scope::Arguments),
    #[command(flatten)]
    Task(task::Command),
    /// Lists, renames, moves, and removes a project's task groups.
    Group(group::Arguments),
    /// Manages a project's study notes.
    Note(ParsedNoteArguments),
    #[command(name = SESSION_SETUP_COMMAND.name(), hide = true)]
    SessionSetup(task::session::setup::Arguments),
    #[command(external_subcommand)]
    Shorthand(Vec<String>),
}

#[derive(Args, Debug)]
struct ParsedNoteArguments {
    #[command(subcommand)]
    command: ParsedNoteCommand,
}

#[derive(Subcommand, Debug)]
enum ParsedNoteCommand {
    #[command(flatten)]
    Explicit(note::Command),
    #[command(external_subcommand)]
    ImplicitList(Vec<String>),
}

/// Parses post-binary arguments, including the nounless task and list shorthands.
pub fn parse_argv(mut argv: Vec<String>) -> Result<Cli, clap::Error> {
    let arguments = match argv.as_mut_slice() {
        [session, arguments @ ..] if session == "session" => arguments,
        _ => return parse_normalized_argv(argv),
    };
    for argument in arguments
        .iter_mut()
        .take_while(|argument| argument.as_str() != "--")
    {
        if let Some(ids) = argument
            .strip_prefix("--with:")
            .or_else(|| argument.strip_prefix("-w:"))
        {
            *argument = format!("--with={ids}");
        }
    }
    parse_normalized_argv(argv)
}

fn parse_normalized_argv(argv: Vec<String>) -> Result<Cli, clap::Error> {
    let mut command = ParsedCli::command();
    let matches =
        command.try_get_matches_from_mut(std::iter::once("pwf".to_string()).chain(argv))?;
    let parsed = ParsedCli::from_arg_matches(&matches).map_err(|error| {
        let mut selected_command = selected_command(&command, &matches).clone();
        error.format(&mut selected_command)
    })?;
    let context = selected_command(&command, &matches).clone();
    let port = parsed.port;
    let command = match parsed.command {
        ParsedRootCommand::Tui(arguments) => RootCommand::Tui(arguments),
        ParsedRootCommand::Doctor(arguments) => RootCommand::Doctor(arguments),
        ParsedRootCommand::Server(arguments) => RootCommand::Server(arguments),
        ParsedRootCommand::Project(arguments) => RootCommand::Project(arguments),
        ParsedRootCommand::Scope(arguments) => RootCommand::Scope(arguments),
        ParsedRootCommand::Task(command) => RootCommand::Task(command),
        ParsedRootCommand::Group(arguments) => RootCommand::Group(arguments),
        ParsedRootCommand::SessionSetup(arguments) => RootCommand::SessionSetup(arguments),
        ParsedRootCommand::Note(arguments) => {
            return parse_note_arguments(arguments, context).map(|cli| cli.inheriting_port(port));
        }
        ParsedRootCommand::Shorthand(arguments) => {
            return parse_task_or_route(&arguments).map(|cli| cli.inheriting_port(port));
        }
    };
    Ok(Cli {
        command,
        context,
        port,
    })
}

fn selected_command<'a>(
    command: &'a clap::Command,
    matches: &clap::ArgMatches,
) -> &'a clap::Command {
    let Some((subcommand_name, subcommand_matches)) = matches.subcommand() else {
        return command;
    };
    let Some(subcommand) = command.find_subcommand(subcommand_name) else {
        return command;
    };
    selected_command(subcommand, subcommand_matches)
}

fn parse_note_arguments(
    arguments: ParsedNoteArguments,
    context: clap::Command,
) -> Result<Cli, clap::Error> {
    match arguments.command {
        ParsedNoteCommand::Explicit(command) => Ok(Cli {
            command: RootCommand::Note(note::Arguments { command }),
            context,
            port: None,
        }),
        ParsedNoteCommand::ImplicitList(arguments) => parse_note_list(arguments),
    }
}

fn parse_note_list(arguments: Vec<String>) -> Result<Cli, clap::Error> {
    if matches!(
        arguments.first().map(String::as_str),
        Some("get" | "update")
    ) {
        return Err(invalid_note_subcommand(arguments));
    }

    let argv = ["note".to_string(), "list".to_string()]
        .into_iter()
        .chain(arguments)
        .collect();
    parse_normalized_argv(argv)
}

fn invalid_note_subcommand(arguments: Vec<String>) -> clap::Error {
    let argv = std::iter::once("pwf".to_string()).chain(arguments);
    let result = note::Arguments::augment_args(clap::Command::new("pwf").bin_name("pwf note"))
        .try_get_matches_from(argv);
    match result {
        Err(error) => error,
        Ok(_) => clap::Error::raw(ErrorKind::InvalidSubcommand, "invalid note subcommand"),
    }
}

fn parse_task_or_route(arguments: &[String]) -> Result<Cli, clap::Error> {
    let task_argv = std::iter::once("task".to_string())
        .chain(arguments.iter().cloned())
        .collect();
    match parse_normalized_argv(task_argv) {
        Err(task_error) if task_error.kind() == ErrorKind::InvalidSubcommand => {
            let root_error = root_subcommand_error(arguments);
            if let Some((project, options)) = arguments.split_first()
                && names_project(project, [&task_error, &root_error])
            {
                let argv = ["task", "list", "--project", project]
                    .into_iter()
                    .chain(options.iter().map(String::as_str))
                    .map(str::to_string)
                    .collect();
                return parse_normalized_argv(argv);
            }
            Err(root_error)
        }
        result => result,
    }
}

fn root_subcommand_error(arguments: &[String]) -> clap::Error {
    let mut root = ParsedCli::command()
        .allow_external_subcommands(false)
        .external_subcommand_value_parser(None);
    match root.try_get_matches_from_mut(
        std::iter::once("pwf").chain(arguments.iter().map(String::as_str)),
    ) {
        Err(error) => error,
        Ok(_) => root.error(ErrorKind::InvalidSubcommand, "unrecognized subcommand"),
    }
}

/// Whether an unknown first word lists a project: an ID always does, and another possible
/// project name does unless clap suggests a subcommand for it, so subcommand typos keep their tip.
fn names_project(word: &str, errors: [&clap::Error; 2]) -> bool {
    match word.parse::<pwf_models::project::ProjectSelector>() {
        Ok(pwf_models::project::ProjectSelector::Id(_)) => true,
        Ok(pwf_models::project::ProjectSelector::Title(_)) => errors.iter().all(|error| {
            error
                .get(clap::error::ContextKind::SuggestedSubcommand)
                .is_none()
        }),
        Err(_) => false,
    }
}

/// Renders help scoped to the project command.
#[must_use]
pub fn project_help() -> String {
    let mut root = ParsedCli::command();
    let mut help = match root.find_subcommand("project") {
        Some(project) => {
            let mut project = project.clone().bin_name("pwf project");
            project.render_help().to_string()
        }
        None => root.render_help().to_string(),
    };
    if help.ends_with('\n') {
        help.pop();
    }
    help
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;
    use pwf_models::note::NOTE_TITLE_CHARACTER_LIMIT;

    use super::RootCommand;
    use crate::note;

    #[test]
    fn recovery_commands_resolve_to_their_clap_invocations() {
        let mut root = super::ParsedCli::command();
        root.build();
        for command in [
            &super::DOCTOR_COMMAND,
            &super::SERVER_INSTALL_COMMAND,
            &super::SERVER_START_COMMAND,
            &super::SERVER_RESTART_COMMAND,
            &super::SERVER_STATUS_COMMAND,
        ] {
            let invocation = command.to_string();
            let mut selected = &root;
            for name in invocation.split_whitespace().skip(1) {
                selected = selected.find_subcommand(name).unwrap();
            }
            assert_eq!(selected.get_bin_name(), Some(invocation.as_str()));
        }
    }

    #[test]
    fn note_title_validation_happens_during_argument_parsing() {
        let title = "e".repeat(NOTE_TITLE_CHARACTER_LIMIT + 1);

        let error = super::parse_argv(vec![
            "note".to_string(),
            "add".to_string(),
            "pwf".to_string(),
            "--title".to_string(),
            title,
            "--content".to_string(),
            "content".to_string(),
        ])
        .unwrap_err();

        assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn note_edit_keeps_accepting_unquoted_title_words() {
        let cli = super::parse_argv(
            ["note", "edit", "foo", "1", "new", "title"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
        .unwrap();

        let arguments = match cli.command {
            RootCommand::Note(arguments) => Some(arguments),
            _ => None,
        };
        assert!(arguments.is_some());
        assert!(matches!(arguments.unwrap().command, note::Command::Edit(_)));
    }

    #[test]
    fn note_update_is_not_an_alias_or_an_implicit_project_listing() {
        let error = super::parse_argv(
            ["note", "update", "foo", "1", "new title"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
        .unwrap_err();

        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn project_route_rejects_unsupported_blocked_by_input() {
        let error = super::parse_argv(
            ["foo", "--blocked-by", "AUX-0001"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
        .unwrap_err();

        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
    }

    #[test]
    fn root_task_commands_keep_priority_with_its_value() {
        for arguments in [
            ["add", "foo", "ship it", "--priority", "highest"].as_slice(),
            ["edit", "foo1", "--priority", "high"].as_slice(),
            ["list", "--priority", "medium"].as_slice(),
        ] {
            assert!(
                super::parse_argv(arguments.iter().map(ToString::to_string).collect()).is_ok(),
                "failed to parse {arguments:?}"
            );
        }
    }

    #[test]
    fn task_mutations_accept_comma_separated_ids() {
        let ids = "nova175,nova177,nova176,nova174";
        for command in [
            "backlog", "activate", "clone", "done", "cancel", "edit", "remove",
        ] {
            let options: &[&str] = if command == "edit" {
                &["--priority", "high"]
            } else {
                &[]
            };
            for mut arguments in [
                vec![command, ids],
                vec![command, "--id", ids],
                vec!["task", command, ids],
                vec!["task", command, "--id", ids],
            ] {
                arguments.extend(options);
                let result = super::parse_argv(arguments.iter().map(ToString::to_string).collect());
                assert!(result.is_ok(), "{arguments:?}: {result:?}");
            }
        }
    }

    #[test]
    fn session_snippet_syntax_preserves_literal_text_and_the_option_terminator() {
        for arguments in [
            vec!["session", "foo1", "--with:w,g", "--push-prompt=--with:g"],
            vec!["session", "foo1", "-w:w,g", "--push-prompt=--with:g"],
            vec!["session", "foo1", "--with=w,g", "--push-prompt=--with:g"],
        ] {
            let cli =
                super::parse_argv(arguments.into_iter().map(str::to_string).collect()).unwrap();
            let arguments = match cli.command {
                RootCommand::Task(crate::task::Command::Session(arguments)) => Some(arguments),
                _ => None,
            }
            .unwrap();
            assert_eq!(
                arguments
                    .snippet_ids
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                ["w", "g"]
            );
            assert_eq!(arguments.pushed_prompt.unwrap().as_ref(), "--with:g");
        }
        let error = super::parse_argv(
            ["session", "--", "--with:g"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("--with:g"));
        assert!(!error.to_string().contains("--with=g"));
    }

    #[test]
    fn session_accepts_one_comma_separated_task_id_value() {
        for arguments in [
            ["session", "foo23,foo15"].as_slice(),
            ["session", "--id", "foo23,foo15"].as_slice(),
        ] {
            assert!(super::parse_argv(arguments.iter().map(ToString::to_string).collect()).is_ok());
        }
    }

    #[test]
    fn session_accepts_eight_task_ids() {
        let arguments = vec![
            "session".to_string(),
            "foo1,foo2,foo3,foo4,foo5,foo6,foo7,foo8".to_string(),
        ];

        assert!(super::parse_argv(arguments).is_ok());
    }

    #[test]
    fn session_rejects_duplicate_mixed_project_and_oversized_id_lists() {
        for ids in [
            "foo1,foo1",
            "foo1,bar2",
            "foo1,foo2,foo3,foo4,foo5,foo6,foo7,foo8,foo9",
        ] {
            let error = super::parse_argv(vec![
                "session".to_string(),
                "--id".to_string(),
                ids.to_string(),
            ])
            .unwrap_err();

            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
        }
    }

    fn parse_session_error(arguments: &[&str]) -> clap::Error {
        super::parse_argv(arguments.iter().map(ToString::to_string).collect()).unwrap_err()
    }

    #[test]
    fn session_rejects_space_separated_ids_and_says_so() {
        for arguments in [
            ["session", "foo1", "foo2"].as_slice(),
            ["session", "foo", "bar"].as_slice(),
            ["session", "foo1,foo2", "3"].as_slice(),
        ] {
            let error = parse_session_error(arguments);
            assert_eq!(error.kind(), clap::error::ErrorKind::ValueValidation);
            assert!(
                error.to_string().contains("space-separated task IDs"),
                "{error}"
            );
        }
    }

    #[test]
    fn session_accepts_the_split_form_only_after_a_bare_project_code() {
        let cli = super::parse_argv(["session", "foo", "7"].map(str::to_string).to_vec()).unwrap();
        let arguments = match cli.command {
            RootCommand::Task(crate::task::Command::Session(arguments)) => Some(arguments),
            _ => None,
        }
        .unwrap();
        assert_eq!(
            arguments.identifiers.task_ids.unwrap().identity().as_ref(),
            "FOO-0007"
        );
    }

    #[test]
    fn only_the_dispatcher_reads_user_settings_on_the_frontend() {
        let needs_settings = |arguments: &[&str]| {
            let cli =
                super::parse_argv(arguments.iter().map(ToString::to_string).collect()).unwrap();
            let command = match cli.command {
                RootCommand::Task(command) => Some(command),
                _ => None,
            }
            .unwrap();
            command.needs_settings(crate::console::Console::plain())
        };
        assert!(!needs_settings(&["session", "foo1"]));
        assert!(needs_settings(&["session", "-a", "claude"]));
    }

    #[test]
    fn session_rejects_positional_and_flag_ids_and_repeated_flags() {
        assert_eq!(
            parse_session_error(&["session", "foo1", "--id", "foo2"]).kind(),
            clap::error::ErrorKind::ArgumentConflict
        );
        assert_eq!(
            parse_session_error(&["session", "--id", "foo1", "--id", "foo2"]).kind(),
            clap::error::ErrorKind::ArgumentConflict
        );
    }

    #[test]
    fn session_flags_never_take_a_snippet_shorthand_as_their_value() {
        for arguments in [
            ["session", "foo1", "-p", "-w:x"].as_slice(),
            ["session", "foo1", "--model", "--with:x"].as_slice(),
        ] {
            assert_eq!(
                parse_session_error(arguments).kind(),
                clap::error::ErrorKind::InvalidValue,
                "{arguments:?}"
            );
        }
    }
}
