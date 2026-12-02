use pwf_client::PwfClient;
use pwf_models::settings::{NoteStatusColors, ProjectStatusColors, UserSettings};

use crate::{command, console::Console, note, project, settings, task};

pub async fn run() {
    let parsed = command::parse_argv(std::env::args().skip(1).collect())
        .unwrap_or_else(|error| error.exit());
    let console = Console::from_terminal();
    let command::Cli {
        command,
        mut context,
        port,
    } = parsed;
    if let Some(port) = port {
        // SAFETY: pwf runs on a current-thread runtime and has started no other thread yet, so
        // none reads the environment meanwhile.
        unsafe { std::env::set_var(pwf_client::instance::SERVER_PORT_VARIABLE, port.to_string()) };
    }
    match dispatch(command, console).await {
        Ok((output, success)) => {
            print_output(&output);
            if !success {
                std::process::exit(1);
            }
        }
        Err(error) => {
            error.exit(&mut context);
        }
    }
}

/// A reader that closed the pipe early, such as `head`, wanted no more output, which is no failure.
fn print_output(output: &str) {
    use std::io::Write as _;

    if output.is_empty() {
        return;
    }
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = writeln!(stdout, "{output}").and_then(|()| stdout.flush())
        && error.kind() != std::io::ErrorKind::BrokenPipe
    {
        eprintln!("error: writing to standard output failed: {error}");
        std::process::exit(1);
    }
}

async fn dispatch(
    command: command::RootCommand,
    console: Console,
) -> Result<(String, bool), crate::error::Error> {
    let output = match command {
        command::RootCommand::Tui(arguments) => {
            if !console.fullscreen_terminal() {
                return Err(anyhow::anyhow!("pwf tui needs an interactive terminal; use `pwf task list` or `pwf note list` for redirected output").into());
            }
            pwf_tui::run(arguments).await?;
            return Ok((String::new(), true));
        }
        command::RootCommand::Doctor(arguments) => {
            let report = crate::doctor::inspect().await;
            return Ok((arguments.render(&report, console)?, !report.failed()));
        }
        command::RootCommand::Server(arguments) => crate::server::run(arguments, console)
            .await
            .map_err(Into::into),
        command::RootCommand::Scope(arguments) => {
            let client = connect().await?;
            crate::scope::run(&arguments, &client.project())
                .await
                .map_err(Into::into)
        }
        command::RootCommand::SessionSetup(arguments) => {
            task::session::setup::supervise(arguments).await;
            return Ok((String::new(), true));
        }
        command::RootCommand::Project(arguments) if arguments.command.is_none() => {
            Ok(command::project_help())
        }
        command::RootCommand::Project(arguments) => {
            let client = connect().await?;
            let project_client = client.project();
            let human_output = match &arguments.command {
                Some(project::Command::List(arguments)) => !arguments.json,
                Some(project::Command::Add(arguments)) => !arguments.json,
                Some(project::Command::AddVault(arguments)) => !arguments.json,
                Some(project::Command::Edit(arguments)) => !arguments.json,
                Some(project::Command::Pause(arguments)) => !arguments.json,
                Some(project::Command::Rename(arguments)) => !arguments.json,
                Some(project::Command::Resume(arguments)) => !arguments.json,
                Some(project::Command::Remove(_)) => true,
                Some(project::Command::Get(_)) | None => false,
            };
            let colors = if human_output {
                settings::load(&client.settings())
                    .await?
                    .project_status_colors()
            } else {
                ProjectStatusColors::default()
            };
            project::run(arguments, console, colors, &project_client)
                .await
                .map_err(Into::into)
        }
        command::RootCommand::Task(command) => {
            command.check_console(console)?;
            let client = connect().await?;
            let user_settings = if command.needs_settings(console) {
                settings::load(&client.settings()).await?
            } else {
                UserSettings::default()
            };
            let task_client = client.task();
            task::run(
                &command,
                console,
                &user_settings,
                &task_client,
                &client.project(),
            )
            .await
        }
        command::RootCommand::Group(arguments) => {
            let client = connect().await?;
            crate::group::run(&arguments, console, &client.task(), &client.project()).await
        }
        command::RootCommand::Note(arguments) => {
            let client = connect().await?;
            let note_client = client.note();
            let colors = if matches!(&arguments.command, note::Command::List(_)) {
                settings::load(&client.settings())
                    .await?
                    .note_status_colors()
            } else {
                NoteStatusColors::default()
            };
            note::run(&arguments, console, colors, &note_client, &client.project()).await
        }
    }?;
    Ok((output, true))
}

async fn connect() -> anyhow::Result<PwfClient> {
    PwfClient::connect_local().await.map_err(|error| {
        match error {
            pwf_client::ConnectError::Config(error) => return anyhow::Error::new(error),
            pwf_client::ConnectError::InstanceSelection(error) => return anyhow::Error::new(error),
            error if error.is_server_missing() => {
                return anyhow::Error::new(crate::error::ServerUnreachable::new(error.to_string()));
            }
            _ => {}
        }
        let endpoint = pwf_client::local_endpoint_path().map_or_else(
            |_| "the configured endpoint".to_string(),
            |path| path.display().to_string(),
        );
        anyhow::Error::new(crate::error::ServerUnreachable::new(format!(
            "Cannot connect to pwf-server at {endpoint}"
        )))
    })
}
