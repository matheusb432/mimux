//! `mimux-server` process root. Composes adapters, serves the embedded Leptos client, and
//! dispatches operational subcommands.

use std::{net::SocketAddr, path::PathBuf};

use anyhow::Context;
use clap::Parser;
use mimux_application::ports::FileSystem;
use mimux_server::{
    build_fallback_child,
    cli::{Cli, Cmd, MultiplexerKind, ServeArgs},
    is_loopback, mode_label,
    mux::{compose_driver, compose_terminal, resolve_serve_kind},
    state::{AppState, ConfiguredProjectClient, DynTerminal, StreamState},
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        None => run_serve(cli.serve).await,
        Some(Cmd::Up(a)) => mimux_server::ops::run_up(a, cli.serve.mux),
        Some(Cmd::Down) => mimux_server::ops::run_down(),
        Some(Cmd::Status { json }) => {
            if cli.serve.hermetic {
                anyhow::bail!("hermetic mode has no multiplexer");
            }
            let multiplexer = compose_driver(
                cli.serve.mux.unwrap_or(MultiplexerKind::Tmux),
                resolved_home(),
            );
            mimux_server::ops::run_status(multiplexer.as_ref(), json)
        }
        Some(Cmd::Pick(args)) => {
            if cli.serve.hermetic {
                anyhow::bail!("hermetic mode has no multiplexer");
            }
            let multiplexer = compose_driver(
                cli.serve.mux.unwrap_or(MultiplexerKind::Tmux),
                resolved_home(),
            );
            mimux_server::picker::run_pick(multiplexer.as_ref(), args.attach.as_deref())
        }
    }
}

fn resolved_home() -> PathBuf {
    mimux_infra::fs::LocalFileSystem
        .home_dir()
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn xdg_data_home_for_platform(
    xdg_data_home: Option<String>,
    target_is_linux: bool,
) -> Option<String> {
    target_is_linux.then_some(xdg_data_home).flatten()
}

async fn run_serve(args: ServeArgs) -> anyhow::Result<()> {
    // Loopback is the security boundary; Tailscale provides remote access.
    if !is_loopback(args.interface) {
        eprintln!(
            "mimux-server: refusing to bind non-loopback interface {} (Phase 0 has no tunnel)",
            args.interface
        );
        std::process::exit(2);
    }

    let _ = dotenvy::dotenv();
    let port = mimux_server::ops::resolve_port(args.port, |k| std::env::var(k).ok());
    let self_exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let cwd = std::env::current_dir()?;

    let debug_build = cfg!(debug_assertions);
    let data_root = mimux_server::paths::resolve_data_root(
        args.hermetic,
        xdg_data_home_for_platform(
            std::env::var("XDG_DATA_HOME").ok(),
            cfg!(target_os = "linux"),
        ),
        debug_build,
        &cwd,
        mimux_infra::db::real_data_root(),
    );
    let database_path = mimux_infra::db::database_path_in(data_root.as_path());
    let pool = mimux_infra::db::build_pool(&database_path)
        .await
        .context("opening application database")?;
    mimux_infra::db::migrate_database(&pool).await?;
    let database = mimux_infra::SqliteStore::new(pool);

    let mux = resolve_serve_kind(args.mux, args.hermetic, debug_build);
    let loom =
        mimux_server::paths::resolve_backend(args.loom.clone(), args.hermetic, debug_build, "loom");

    let home = resolved_home();
    let terminal: DynTerminal = compose_terminal(mux, home.clone());
    let projects = match loom {
        Some(bin) => ConfiguredProjectClient::Loom(
            mimux_infra::managed_project_client::ManagedProjectClient::new(bin, home),
        ),
        None => ConfiguredProjectClient::None(mimux_infra::hermetic::NullProjectClient),
    };

    let spec = build_fallback_child(&self_exe, mux, args.attach.as_deref());

    let state = AppState::new(
        database,
        StreamState::new(spec, cwd.clone()),
        projects,
        terminal,
    );

    let app = mimux_server::http::router(state);

    let addr = SocketAddr::new(args.interface, port);
    // Bind before reporting success so port conflicts fail the process.
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        eprintln!("mimux-server: failed to bind {addr}: {e}");
        e
    })?;
    let bound_addr = listener
        .local_addr()
        .context("reading the mimux-server listener address")?;
    println!(
        "mimux-server up: http://{bound_addr}  ({})",
        mode_label(args.attach.as_deref())
    );
    if args.hermetic {
        eprintln!(
            "mimux-server hermetic: data={} port={}",
            data_root.as_path().display(),
            bound_addr.port()
        );
    }
    axum::serve(listener, app).await?;
    Ok(())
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
