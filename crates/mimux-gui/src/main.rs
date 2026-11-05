//! Native Linux terminal application for Mimux.

#[cfg(target_os = "linux")]
#[cfg(target_os = "linux")]
mod agents_panel;
mod agents_sidebar;
#[cfg(target_os = "linux")]
mod appearance_panel_widget;
#[cfg(target_os = "linux")]
mod application;
#[cfg(target_os = "linux")]
mod backend;
#[cfg(target_os = "linux")]
mod config_reload;
#[cfg(target_os = "linux")]
mod content_area;
#[cfg(target_os = "linux")]
mod desktop_bus;
#[cfg(target_os = "linux")]
mod dev_agents;
mod dev_terminal;
#[cfg(target_os = "linux")]
mod empty_page;
#[cfg(target_os = "linux")]
mod file_actions;
#[cfg(target_os = "linux")]
mod file_preview_view;
#[cfg(target_os = "linux")]
mod file_viewer_card;
#[cfg(target_os = "linux")]
mod gdk_environment;
#[cfg(target_os = "linux")]
mod harness_icon;
#[cfg(target_os = "linux")]
#[cfg(target_os = "linux")]
mod instance;
#[cfg(target_os = "linux")]
mod invocation;
#[cfg(target_os = "linux")]
mod launch_log;
#[cfg(target_os = "linux")]
mod launcher_entry;
#[cfg(target_os = "linux")]
mod lost_server_panel;
#[cfg(target_os = "linux")]
mod motion;
mod once_timer;
#[cfg(target_os = "linux")]
mod palette_keys;
#[cfg(target_os = "linux")]
mod profile_selector;
#[cfg(target_os = "linux")]
mod project_icon;
#[cfg(target_os = "linux")]
mod quake_keys;
#[cfg(target_os = "linux")]
mod quake_overlay;
#[cfg(target_os = "linux")]
mod server_check;
#[cfg(target_os = "linux")]
mod server_start;
#[cfg(target_os = "linux")]
mod session_mark;
#[cfg(target_os = "linux")]
mod session_palette;
#[cfg(target_os = "linux")]
mod session_window;
#[cfg(target_os = "linux")]
mod shader_animation;
#[cfg(target_os = "linux")]
mod side_panel_view;
#[cfg(target_os = "linux")]
mod style;
#[cfg(target_os = "linux")]
mod surface_layout;
#[cfg(target_os = "linux")]
mod surface_status;
#[cfg(target_os = "linux")]
mod tab_actions;
#[cfg(target_os = "linux")]
mod tab_row;
#[cfg(target_os = "linux")]
mod terminal_clipboard;
#[cfg(target_os = "linux")]
mod terminal_config;
#[cfg(target_os = "linux")]
mod terminal_font;
#[cfg(target_os = "linux")]
mod terminal_input;
#[cfg(target_os = "linux")]
mod terminal_path_hover;
#[cfg(target_os = "linux")]
mod terminal_surface;
#[cfg(target_os = "linux")]
mod upload_feedback;
#[cfg(target_os = "linux")]
mod widget_parts;
#[cfg(target_os = "linux")]
mod window_header;
#[cfg(target_os = "linux")]
mod window_role;
#[cfg(target_os = "linux")]
mod window_view;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    gdk_environment::disable_gles();
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("mimux-gui: {error:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// A command about the port's running window, such as reporting or stopping it.
#[cfg(target_os = "linux")]
type InstanceCommand = fn(
    window_role::WindowRole,
    mimux_models::connections::ConfiguredServerPort,
) -> anyhow::Result<()>;

#[cfg(target_os = "linux")]
fn run() -> anyhow::Result<std::process::ExitCode> {
    use anyhow::Context as _;
    use clap::Parser as _;
    use invocation::{Command, QuakeArguments, QuakeCommand};
    use mimux_client::local_server;
    use window_role::WindowRole;

    let invocation = invocation::Invocation::parse();
    let (role, server_command, session) = match invocation.command {
        Some(Command::DevAgents(arguments)) => {
            anyhow::ensure!(
                invocation.port.is_none() && invocation.profile.is_none(),
                "`--port` and `--profile` do not apply to `dev-agents`, which runs without a server"
            );
            return dev_agents::run(&arguments);
        }
        Some(Command::DevTerminal(arguments)) => {
            anyhow::ensure!(
                invocation.port.is_none() && invocation.profile.is_none(),
                "`--port` and `--profile` do not apply to `dev-terminal`, which runs without a server"
            );
            return dev_terminal::run(arguments);
        }
        Some(Command::Status) => (
            WindowRole::Main,
            Some(instance::status as InstanceCommand),
            None,
        ),
        Some(Command::Stop) => (
            WindowRole::Main,
            Some(instance::stop as InstanceCommand),
            None,
        ),
        Some(Command::Open(arguments)) => {
            anyhow::ensure!(
                invocation.profile.is_none(),
                "`--profile` does not apply to `open`, which shows the session in the window's profile"
            );
            (WindowRole::Main, None, Some(arguments.into_session()))
        }
        Some(Command::Quake(QuakeArguments { command })) => {
            anyhow::ensure!(
                invocation.profile.is_none(),
                "`--profile` does not apply to the quake window, which keeps its own sessions"
            );
            let command = command.map(|command| match command {
                QuakeCommand::Status => instance::status as InstanceCommand,
                QuakeCommand::Stop => instance::stop as InstanceCommand,
            });
            (WindowRole::Quake, command, None)
        }
        None => (WindowRole::Main, None, None),
    };
    anyhow::ensure!(
        server_command.is_none() || invocation.profile.is_none(),
        "`--profile` applies only when opening the window"
    );
    let configuration = local_server::configuration_path()?;
    let document = local_server::read_configuration(&configuration)?;
    let port = local_server::resolve_port(
        invocation.port,
        std::env::var("MIMUX_PORT").ok().as_deref(),
        local_server::configured_port(&document, &configuration)?,
    )?;
    if let Some(command) = server_command {
        command(role, port)?;
        return Ok(std::process::ExitCode::SUCCESS);
    }
    let launch = application::Launch {
        role,
        port,
        profile: invocation.profile,
        session,
        configuration,
        executable: std::env::current_exe().context("locating the mimux-gui executable")?,
        data: directories::BaseDirs::new()
            .context("the user data directory is unavailable")?
            .data_dir()
            .to_owned(),
    };
    Ok(
        if application::run(launch)? == gtk4::glib::ExitCode::SUCCESS {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::FAILURE
        },
    )
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("mimux-gui supports only Linux");
    std::process::ExitCode::FAILURE
}
