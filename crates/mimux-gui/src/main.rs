//! Native Linux terminal application for Mimux.

#[cfg(target_os = "linux")]
mod agents_column;
#[cfg(target_os = "linux")]
mod agents_inbox_sheet;
#[cfg(target_os = "linux")]
mod agents_panel;
#[cfg(target_os = "linux")]
mod agents_resume_modal;
#[cfg(target_os = "linux")]
mod agents_sidebar;
#[cfg(target_os = "linux")]
mod appearance_icon;
#[cfg(target_os = "linux")]
mod appearance_panel_widget;
#[cfg(target_os = "linux")]
mod application;
#[cfg(target_os = "linux")]
mod ask_header;
#[cfg(target_os = "linux")]
mod backend;
#[cfg(target_os = "linux")]
mod branches_panel;
#[cfg(target_os = "linux")]
mod catalog_editor_view;
#[cfg(target_os = "linux")]
mod choice_button;
#[cfg(target_os = "linux")]
mod config_reload;
#[cfg(target_os = "linux")]
mod content_area;
#[cfg(target_os = "linux")]
mod context_menu;
#[cfg(target_os = "linux")]
mod desktop_bus;
#[cfg(target_os = "linux")]
mod desktop_clipboard;
#[cfg(target_os = "linux")]
mod dev_agents;
#[cfg(target_os = "linux")]
mod dev_ask;
#[cfg(target_os = "linux")]
mod dev_glass_light;
#[cfg(target_os = "linux")]
mod dev_input;
#[cfg(target_os = "linux")]
mod dev_pacing;
#[cfg(target_os = "linux")]
mod dev_record;
#[cfg(target_os = "linux")]
mod dev_scale_check;
#[cfg(target_os = "linux")]
mod dev_scene;
#[cfg(target_os = "linux")]
mod dev_tab_drag;
#[cfg(target_os = "linux")]
mod dev_tab_glow;
#[cfg(target_os = "linux")]
mod dev_tab_menu;
#[cfg(target_os = "linux")]
mod dev_task_picker;
#[cfg(target_os = "linux")]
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
mod frame_probe;
#[cfg(target_os = "linux")]
mod gdk_egl;
#[cfg(target_os = "linux")]
use mimux_gui::gdk_environment;
#[cfg(target_os = "linux")]
mod git_window;
#[cfg(target_os = "linux")]
mod glass_light;
#[cfg(target_os = "linux")]
mod glass_look;
#[cfg(target_os = "linux")]
mod harness_icon;
#[cfg(target_os = "linux")]
mod host_edge;
#[cfg(target_os = "linux")]
mod inbox_keys;
#[cfg(target_os = "linux")]
mod input_activation;
#[cfg(target_os = "linux")]
mod instance;
#[cfg(target_os = "linux")]
mod invocation;
#[cfg(target_os = "linux")]
mod launch_log;
#[cfg(target_os = "linux")]
mod launch_timing;
#[cfg(target_os = "linux")]
mod launcher_entry;
#[cfg(target_os = "linux")]
mod look_picker;
#[cfg(target_os = "linux")]
mod lost_server_panel;
#[cfg(target_os = "linux")]
mod motion;
#[cfg(target_os = "linux")]
mod once_timer;
#[cfg(target_os = "linux")]
mod open_route;
#[cfg(target_os = "linux")]
mod overlay_layer;
#[cfg(target_os = "linux")]
mod palette_keys;
#[cfg(target_os = "linux")]
mod profile_selector;
#[cfg(target_os = "linux")]
mod quake_keys;
#[cfg(target_os = "linux")]
mod quake_notice;
#[cfg(target_os = "linux")]
mod quake_overlay;
#[cfg(target_os = "linux")]
mod render_thread;
#[cfg(target_os = "linux")]
mod scratch_frame;
#[cfg(target_os = "linux")]
mod sentence;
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
mod shader_pictures;
#[cfg(target_os = "linux")]
mod shader_workshop;
#[cfg(target_os = "linux")]
mod shell_absence;
#[cfg(target_os = "linux")]
mod side_panel_view;
#[cfg(target_os = "linux")]
mod snapshot_area;
#[cfg(target_os = "linux")]
mod stage_card;
#[cfg(target_os = "linux")]
mod stage_card_glass;
#[cfg(target_os = "linux")]
mod style;
#[cfg(target_os = "linux")]
mod surface_layout;
#[cfg(target_os = "linux")]
mod surface_status;
#[cfg(target_os = "linux")]
mod symbolic_icon;
#[cfg(target_os = "linux")]
mod tab_actions;
#[cfg(target_os = "linux")]
mod tab_row;
#[cfg(target_os = "linux")]
mod task_picker_view;
#[cfg(target_os = "linux")]
mod terminal_canvas;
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
mod top_bar;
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
use application::LaunchTarget;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    let timing = launch_timing::LaunchTiming::from_process_start();
    match run(timing) {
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
    window_role::WindowKind,
    mimux_models::connections::ConfiguredServerPort,
) -> anyhow::Result<()>;

/// Refuses `--port` and `--profile` for `command`, a development command that runs without a
/// server, unless the invocation `serverless` names neither.
#[cfg(target_os = "linux")]
fn ensure_serverless(serverless: bool, command: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        serverless,
        "`--port` and `--profile` do not apply to `{command}`, which runs without a server"
    );
    Ok(())
}

/// Runs a development `command`, which draws without a server.
#[cfg(target_os = "linux")]
fn run_serverless(
    serverless: bool,
    command: &str,
    run: impl FnOnce() -> anyhow::Result<std::process::ExitCode>,
) -> anyhow::Result<std::process::ExitCode> {
    ensure_serverless(serverless, command)?;
    run()
}

/// Runs a development command, which draws invented state without a server.
#[cfg(target_os = "linux")]
fn run_development(
    command: invocation::DevelopmentCommand,
    serverless: bool,
) -> anyhow::Result<std::process::ExitCode> {
    use invocation::DevelopmentCommand;

    match command {
        DevelopmentCommand::Agents(arguments) => {
            run_serverless(serverless, "dev-agents", || dev_agents::run(&arguments))
        }
        DevelopmentCommand::TabDrag(arguments) => {
            run_serverless(serverless, "dev-tab-drag", || dev_tab_drag::run(&arguments))
        }
        DevelopmentCommand::TabMenu(arguments) => {
            run_serverless(serverless, "dev-tab-menu", || dev_tab_menu::run(&arguments))
        }
        DevelopmentCommand::Terminal(arguments) => {
            run_serverless(serverless, "dev-terminal", || dev_terminal::run(arguments))
        }
        DevelopmentCommand::ScaleCheck(arguments) => {
            run_serverless(serverless, "dev-scale-check", || {
                dev_scale_check::run(&arguments)
            })
        }
        DevelopmentCommand::Ask(arguments) => {
            run_serverless(serverless, "dev-ask", || dev_ask::run(&arguments))
        }
        DevelopmentCommand::Record(arguments) => {
            run_serverless(serverless, "dev-record", || dev_record::run(arguments))
        }
        DevelopmentCommand::TaskPicker(arguments) => {
            run_serverless(serverless, "dev-task-picker", || {
                dev_task_picker::run(&arguments)
            })
        }
        DevelopmentCommand::FrameBudget(arguments) => {
            run_serverless(serverless, "dev-frame-budget", || {
                dev_agents::run_frame_budget(&arguments)
            })
        }
    }
}

/// What an invocation asks of the port's window of a role.
#[cfg(target_os = "linux")]
enum RoleRequest {
    /// A command about the running window instead of a launch.
    Instance(window_role::WindowKind, InstanceCommand),
    Pending,
    /// Launches the window or raises the running one.
    Launch {
        role: window_role::WindowRole,
        target: Option<LaunchTarget>,
    },
    /// Launches the git window or raises the running one; a background launch leaves a running
    /// window as it is and starts a new one minimized.
    LaunchGit {
        background: bool,
        scene: Option<std::path::PathBuf>,
    },
}

#[cfg(target_os = "linux")]
impl RoleRequest {
    const fn launch(role: window_role::WindowRole) -> Self {
        Self::Launch { role, target: None }
    }
}

#[cfg(target_os = "linux")]
fn quake_request(arguments: invocation::QuakeArguments) -> anyhow::Result<RoleRequest> {
    use invocation::QuakeCommand;
    use window_role::WindowRole;

    anyhow::ensure!(
        !arguments.background || arguments.command.is_none(),
        "`--background` applies only when starting the quake window"
    );
    Ok(match arguments.command {
        None => RoleRequest::launch(WindowRole::Quake),
        Some(QuakeCommand::Status) => {
            RoleRequest::Instance(WindowRole::Quake.into(), instance::status)
        }
        Some(QuakeCommand::Stop) => RoleRequest::Instance(WindowRole::Quake.into(), instance::stop),
        Some(QuakeCommand::Inbox) => RoleRequest::Launch {
            role: WindowRole::Quake,
            target: Some(LaunchTarget::Inbox),
        },
        Some(QuakeCommand::Open(arguments)) => RoleRequest::Launch {
            role: WindowRole::Quake,
            target: Some(LaunchTarget::Session(arguments.into_session())),
        },
    })
}

/// Whether the invocation toggles the Ask window, which reads the focused window's context first.
#[cfg(target_os = "linux")]
const fn toggles_ask(command: Option<&invocation::Command>) -> bool {
    matches!(
        command,
        Some(invocation::Command::Ask(invocation::AskArguments {
            command: Some(invocation::AskCommand::Toggle),
            ..
        }))
    )
}

/// Whether the invocation starts the quake or the Ask window for the GNOME Shell extension, which
/// keeps it hidden.
#[cfg(target_os = "linux")]
const fn starts_in_background(command: Option<&invocation::Command>) -> bool {
    matches!(
        command,
        Some(
            invocation::Command::Quake(invocation::QuakeArguments {
                background: true,
                ..
            }) | invocation::Command::Ask(invocation::AskArguments {
                background: true,
                ..
            })
        )
    )
}

#[cfg(target_os = "linux")]
fn git_request(arguments: invocation::GitArguments) -> anyhow::Result<RoleRequest> {
    use invocation::GitCommand;
    use window_role::WindowKind;

    anyhow::ensure!(
        !arguments.background || arguments.command.is_none(),
        "`--background` applies only when starting the git window"
    );
    Ok(match arguments.command {
        None => RoleRequest::LaunchGit {
            background: arguments.background,
            scene: arguments.scene,
        },
        Some(GitCommand::Status) => RoleRequest::Instance(WindowKind::Git, instance::status),
        Some(GitCommand::Stop) => RoleRequest::Instance(WindowKind::Git, instance::stop),
    })
}

#[cfg(target_os = "linux")]
fn ask_request(command: Option<&invocation::AskCommand>) -> RoleRequest {
    use invocation::AskCommand;
    use window_role::WindowRole;

    match command {
        None | Some(AskCommand::Toggle) => RoleRequest::launch(WindowRole::Ask),
        Some(AskCommand::Status) => RoleRequest::Instance(WindowRole::Ask.into(), instance::status),
        Some(AskCommand::Stop) => RoleRequest::Instance(WindowRole::Ask.into(), instance::stop),
    }
}

/// The window and command a launch asks for, given whether it named a `--profile`.
#[cfg(target_os = "linux")]
fn role_request(
    command: Option<invocation::Command>,
    profile: bool,
) -> anyhow::Result<RoleRequest> {
    use invocation::{AskArguments, Command};
    use window_role::WindowRole;

    Ok(match command {
        Some(Command::Status) => RoleRequest::Instance(WindowRole::Main.into(), instance::status),
        Some(Command::Stop) => RoleRequest::Instance(WindowRole::Main.into(), instance::stop),
        Some(Command::Pending) => {
            anyhow::ensure!(!profile, "`--profile` does not apply to `pending`");
            RoleRequest::Pending
        }
        Some(Command::Open(arguments)) => {
            anyhow::ensure!(
                !profile,
                "`--profile` does not apply to `open`, which shows the session in the window's profile"
            );
            RoleRequest::Launch {
                role: WindowRole::Main,
                target: Some(LaunchTarget::Session(arguments.into_session())),
            }
        }
        Some(Command::Quake(arguments)) => {
            anyhow::ensure!(
                !profile,
                "`--profile` does not apply to the quake window, which keeps its own sessions"
            );
            quake_request(arguments)?
        }
        Some(Command::Ask(AskArguments {
            background,
            command,
        })) => {
            anyhow::ensure!(
                !profile,
                "`--profile` does not apply to the Ask window, which keeps its own conversations"
            );
            anyhow::ensure!(
                !background || command.is_none(),
                "`--background` applies only when starting the Ask window"
            );
            ask_request(command.as_ref())
        }
        Some(Command::Git(arguments)) => {
            anyhow::ensure!(
                !profile,
                "`--profile` does not apply to the git window, which follows the server's projects"
            );
            git_request(arguments)?
        }
        Some(Command::Settings) => RoleRequest::Launch {
            role: WindowRole::Main,
            target: Some(LaunchTarget::Settings),
        },
        None => RoleRequest::launch(WindowRole::Main),
        Some(Command::Development(_) | Command::ShaderWorkshop(_)) => {
            anyhow::bail!("this command does not open a window")
        }
    })
}

#[cfg(target_os = "linux")]
fn run(timing: launch_timing::LaunchTiming) -> anyhow::Result<std::process::ExitCode> {
    use anyhow::Context as _;
    use clap::Parser as _;
    use invocation::Command;
    use mimux_client::local_server;
    use window_role::WindowRole;

    let invocation = invocation::Invocation::parse();
    let serverless = invocation.port.is_none() && invocation.profile.is_none();
    let toggle = toggles_ask(invocation.command.as_ref());
    let background = starts_in_background(invocation.command.as_ref());
    let configuration = local_server::configuration_path()?;
    let configure = || {
        // SAFETY: launch has not started GTK, a runtime or any worker threads.
        unsafe { gdk_environment::configure(&configuration, gtk4::minor_version()) }
    };
    let request = match invocation.command {
        Some(Command::Development(command)) => {
            if !matches!(command, invocation::DevelopmentCommand::Record(_)) {
                configure()?;
            }
            return run_development(command, serverless);
        }
        Some(Command::ShaderWorkshop(arguments)) => {
            configure()?;
            return shader_workshop::run(arguments);
        }
        command => role_request(command, invocation.profile.is_some())?,
    };
    anyhow::ensure!(
        matches!(request, RoleRequest::Launch { .. }) || invocation.profile.is_none(),
        "`--profile` applies only when opening the window"
    );
    if !matches!(request, RoleRequest::Instance(..)) {
        configure()?;
    }
    let port = local_server::port_from_environment(invocation.port)?;
    let (role, target) = match request {
        RoleRequest::Instance(role, command) => {
            command(role, port)?;
            return Ok(std::process::ExitCode::SUCCESS);
        }
        RoleRequest::Pending => {
            let Some(session) = instance::pending_session(port)? else {
                println!("No agent session needs you.");
                return Ok(std::process::ExitCode::SUCCESS);
            };
            (WindowRole::Main, Some(LaunchTarget::Session(session)))
        }
        RoleRequest::Launch { role, target } => (role, target),
        RoleRequest::LaunchGit {
            scene: Some(output),
            ..
        } => {
            return git_window::run_scene(port, output);
        }
        RoleRequest::LaunchGit {
            background,
            scene: None,
        } => {
            return git_window::run(&git_window::GitLaunch {
                port,
                background,
                configuration,
                executable: std::env::current_exe().context("locating the mimux-gui executable")?,
                data: directories::BaseDirs::new()
                    .context("the user data directory is unavailable")?
                    .data_dir()
                    .to_owned(),
            });
        }
    };
    let role = match (role, &target) {
        (WindowRole::Main, Some(LaunchTarget::Session(session))) => {
            open_route::window_role_for_open(port, session)
        }
        (role, _) => role,
    };
    // The window in focus decides before the Ask window takes the focus.
    let summon = toggle.then(|| instance::summon_context(port)).transpose()?;
    let launch = application::Launch {
        role,
        port,
        profile: invocation.profile,
        target,
        summon,
        background,
        configuration,
        executable: std::env::current_exe().context("locating the mimux-gui executable")?,
        data: directories::BaseDirs::new()
            .context("the user data directory is unavailable")?
            .data_dir()
            .to_owned(),
    };
    Ok(
        if application::run(launch, timing)? == gtk4::glib::ExitCode::SUCCESS {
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

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use clap::Parser as _;

    use super::*;

    #[test]
    fn shortcuts_request_the_inbox_or_the_next_pending_session() {
        let request = |args: &[&str]| {
            let invocation = invocation::Invocation::try_parse_from(args).unwrap();
            role_request(invocation.command, invocation.profile.is_some())
        };
        assert!(matches!(
            request(&["mimux-gui", "quake", "inbox"]),
            Ok(RoleRequest::Launch {
                role: window_role::WindowRole::Quake,
                target: Some(LaunchTarget::Inbox),
            })
        ));
        assert!(matches!(
            request(&["mimux-gui", "pending"]),
            Ok(RoleRequest::Pending)
        ));
        assert!(request(&["mimux-gui", "quake", "--background", "inbox"]).is_err());
        assert!(request(&["mimux-gui", "--profile", "work", "pending"]).is_err());
    }
}
