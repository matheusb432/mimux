use std::{net::SocketAddr, path::PathBuf, time::Duration};

use anyhow::Context as _;
use clap::Parser as _;
use mimux_application::{ports::FileSystem as _, system_settings::get_system_settings};
use mimux_models::TerminalShellLifecycle;

use crate::{
    build_picker_child,
    cli::{Cli, Cmd, MultiplexerKind, ServeArgs},
    is_loopback,
    mux::{compose_driver, compose_terminal, resolve_terminal_shell_lifecycle},
    state::{AppState, ConfiguredAutostartManager, ConfiguredMuxClient, DynTerminal, StreamState},
};

/// Parses and runs the `mimux-server` process root.
///
/// # Panics
///
/// Panics if Tokio cannot initialize the process runtime.
#[tokio::main]
pub async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        None => run_serve(cli.serve).await,
        Some(Cmd::Up(arguments)) => crate::ops::run_up(&arguments, cli.serve.mux),
        Some(Cmd::Down) => crate::ops::run_down(),
        Some(Cmd::Status { json }) => {
            ensure_multiplexer_available(cli.serve.hermetic)?;
            let multiplexer = compose_driver(
                cli.serve.mux.unwrap_or(MultiplexerKind::Tmux),
                resolved_home()?,
            );
            crate::ops::run_status(multiplexer.as_ref(), json)
        }
        Some(Cmd::Pick(arguments)) => {
            ensure_multiplexer_available(cli.serve.hermetic)?;
            let multiplexer = compose_driver(
                cli.serve.mux.unwrap_or(MultiplexerKind::Tmux),
                resolved_home()?,
            );
            crate::picker::run_pick(multiplexer.as_ref(), arguments.attach.as_deref())
        }
    }
}

fn ensure_multiplexer_available(hermetic: bool) -> anyhow::Result<()> {
    if hermetic {
        anyhow::bail!("hermetic mode has no multiplexer");
    }
    Ok(())
}

fn resolved_home() -> anyhow::Result<PathBuf> {
    mimux_infra::fs::LocalFileSystem
        .home_dir()
        .or_else(|| std::env::current_dir().ok())
        .context("resolving the current user's home directory")
}

fn xdg_data_home_for_platform(
    xdg_data_home: Option<String>,
    target_is_linux: bool,
) -> Option<String> {
    target_is_linux.then_some(xdg_data_home).flatten()
}

async fn run_serve(arguments: ServeArgs) -> anyhow::Result<()> {
    // Loopback is the security boundary; Tailscale provides remote access.
    if !is_loopback(arguments.interface) {
        eprintln!(
            "mimux-server: refusing to bind non-loopback interface {} (Phase 0 has no tunnel)",
            arguments.interface
        );
        std::process::exit(2);
    }

    let port = crate::ops::resolve_port(arguments.port, |key| std::env::var(key).ok());
    let self_executable = std::env::current_exe()?.to_string_lossy().into_owned();
    let working_directory = std::env::current_dir()?;

    let debug_build = cfg!(debug_assertions);
    let data_root = crate::paths::resolve_data_root(
        arguments.hermetic,
        xdg_data_home_for_platform(
            std::env::var("XDG_DATA_HOME").ok(),
            cfg!(target_os = "linux"),
        ),
        debug_build,
        &working_directory,
        mimux_infra::db::real_data_root(),
    );
    let database_path = mimux_infra::db::database_path_in(data_root.as_path());
    let pool = mimux_infra::db::build_runtime_pool(&database_path)
        .await
        .with_context(|| {
            format!(
                "migrating application database at {}",
                database_path.display()
            )
        })?;
    let configured_lifecycle = {
        let mut connection = pool
            .acquire()
            .await
            .context("acquiring database connection for startup settings")?;
        get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
            .await
            .context("reading startup system settings")?
            .terminal_shell_lifecycle()
    };
    let active_lifecycle = resolve_terminal_shell_lifecycle(arguments.mux, configured_lifecycle);
    let terminal_adapter_lifecycle = (!arguments.hermetic).then_some(active_lifecycle);
    let multiplexer_kind = matches!(
        terminal_adapter_lifecycle,
        Some(TerminalShellLifecycle::Tmux)
    )
    .then_some(MultiplexerKind::Tmux);
    let home = resolved_home()?;
    let terminal: DynTerminal = compose_terminal(terminal_adapter_lifecycle, home.clone());
    let mux = match multiplexer_kind {
        Some(MultiplexerKind::Tmux) => {
            ConfiguredMuxClient::Tmux(mimux_infra::tmux::TmuxMuxClient {
                tmux_bin: "tmux".to_owned(),
            })
        }
        None => ConfiguredMuxClient::None(mimux_infra::hermetic::NullMuxClient),
    };

    let picker = build_picker_child(&self_executable, multiplexer_kind);
    let autostart = compose_autostart_manager(arguments.hermetic, &self_executable, port);
    let state = AppState::new(
        pool,
        autostart,
        StreamState::new(picker, working_directory.clone()),
        mux,
        terminal,
        active_lifecycle,
    );
    let grpc_api = crate::grpc::GrpcApi::build(state.clone()).await?;
    let (grpc_router, grpc_health) = grpc_api.into_parts();
    let application = crate::http::router(state).merge(grpc_router);

    let address = SocketAddr::new(arguments.interface, port);
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .map_err(|error| {
            eprintln!("mimux-server: failed to bind {address}: {error}");
            error
        })?;
    let bound_address = listener
        .local_addr()
        .context("reading the mimux-server listener address")?;
    println!("mimux-server up: http://{bound_address} (session picker)");
    if arguments.hermetic {
        eprintln!(
            "mimux-server hermetic: data={} port={}",
            data_root.as_path().display(),
            bound_address.port()
        );
    }
    crate::grpc::serve(
        listener,
        application,
        grpc_health,
        shutdown_signal(),
        Duration::from_secs(2),
    )
    .await
}

fn compose_autostart_manager(
    hermetic: bool,
    server: &str,
    port: u16,
) -> ConfiguredAutostartManager {
    if hermetic {
        ConfiguredAutostartManager::None(mimux_infra::hermetic::NullAutostartManager)
    } else {
        ConfiguredAutostartManager::Native(mimux_infra::autostart::NativeAutostartManager::new(
            server, port,
        ))
    }
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
        match terminate {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(error) => {
                eprintln!("mimux-server: failed to install SIGTERM handler: {error}");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_selects_xdg_data_home() {
        assert_eq!(
            xdg_data_home_for_platform(Some("/xdg/data".to_owned()), true),
            Some("/xdg/data".to_owned())
        );
    }

    #[test]
    fn non_linux_ignores_xdg_data_home() {
        assert_eq!(
            xdg_data_home_for_platform(Some("/xdg/data".to_owned()), false),
            None
        );
    }
}
