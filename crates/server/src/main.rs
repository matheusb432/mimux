//! sapp-serve — Phase 0 PTY web bridge (Linux-first since ADR-0004; it
//! originally replaced ttyd, see docs/adr/0001-ttyd-unusable-on-native-windows.md).
//!
//! Serves the embedded Leptos CSR app (`crates/client/dist`) on loopback. See
//! `http/` for the route handlers and `stream/bridge.rs` for the wire protocol.

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use application::ports::FileSystem;
use clap::Parser;
use sapp_serve::{
    build_child,
    cli::{Cli, Cmd, ServeArgs},
    is_loopback, mode_label,
    state::{AppDeps, AppMediator, AppState, DynMux, DynRepos, DynShell, StreamState},
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        None => run_serve(cli.serve).await,
        Some(Cmd::Up(a)) => sapp_serve::ops::run_up(a),
        Some(Cmd::Down) => sapp_serve::ops::run_down(),
        Some(Cmd::Status { json }) => {
            sapp_serve::ops::run_status(cli.serve.zellij.as_deref().unwrap_or("zellij"), json)
        }
        Some(Cmd::Hook { event }) => {
            sapp_serve::hook::run_hook(event, std::io::stdin());
            Ok(())
        }
        Some(Cmd::Pick) => {
            sapp_serve::picker::run_pick(cli.serve.zellij.as_deref().unwrap_or("zellij"))?;
            Ok(())
        }
    }
}

async fn run_serve(args: ServeArgs) -> anyhow::Result<()> {
    // Phase 0 security boundary: loopback only. Refuse anything else, loudly.
    if !is_loopback(args.interface) {
        eprintln!(
            "sapp-serve: refusing to bind non-loopback interface {} (Phase 0 has no tunnel)",
            args.interface
        );
        std::process::exit(2);
    }

    let _ = dotenvy::dotenv();
    let port = sapp_serve::ops::resolve_port(args.port, |k| std::env::var(k).ok());
    let self_exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let cwd = std::env::current_dir()?;

    let debug_build = cfg!(debug_assertions);
    let roots = sapp_serve::paths::resolve_roots(
        args.hermetic,
        args.state_dir.as_deref(),
        |k| std::env::var(k).ok(),
        debug_build,
        &cwd,
        infra::agents_file::real_state_root(),
        infra::tab_profiles_file::real_config_root(),
    );
    if roots.debug_default {
        eprintln!(
            "sapp-serve: debug build — hermetic defaults in effect (state {}); pass --state-dir or set XDG_STATE_HOME to opt out",
            roots.state_root.display()
        );
    }
    let agents_store_path = infra::agents_file::state_path_in(&roots.state_root);
    let tab_profiles_path = infra::tab_profiles_file::config_path_in(&roots.config_root);

    let zellij = sapp_serve::paths::resolve_backend(
        args.zellij.clone(),
        args.hermetic,
        debug_build,
        "zellij",
    );
    let loom =
        sapp_serve::paths::resolve_backend(args.loom.clone(), args.hermetic, debug_build, "loom");

    let home = infra::fs::LocalFileSystem
        .home_dir()
        .unwrap_or_else(|| PathBuf::from("/"));
    let mux: DynMux = match zellij.clone() {
        Some(bin) => Arc::new(infra::zellij::ZellijMux { bin }),
        None => Arc::new(infra::hermetic::NullMux),
    };
    let shell: DynShell = match zellij.clone() {
        Some(zellij_bin) => Arc::new(infra::zellij::ZjShellClient { zellij_bin, home }),
        None => Arc::new(infra::hermetic::NullShellClient),
    };
    let repos: DynRepos = match loom {
        Some(bin) => Arc::new(infra::loom::LoomRepos { bin }),
        None => Arc::new(infra::hermetic::NullRepos),
    };

    let spec = build_child(
        args.attach.as_deref(),
        &self_exe,
        zellij.as_deref().unwrap_or("zellij"),
    );

    let state = AppState {
        mediator: AppMediator::new(&AppDeps::new(
            agents_store_path.clone(),
            tab_profiles_path,
            mux,
            shell.clone(),
            repos,
        )),
        stream: StreamState {
            spec,
            cwd: cwd.clone(),
            shell,
            registry: Arc::new(infra::registry::SessionRegistry::new(
                transport::limits::RING_CAP,
            )),
            repo: infra::agents_file::FileAgentsRepo {
                path: agents_store_path,
            },
        },
    };

    let app = sapp_serve::http::router(state);

    let addr = SocketAddr::new(args.interface, port);
    // Bind FIRST and propagate failure: a dead/duplicate port must exit non-zero,
    // never print success on a port we don't actually own (the old ttyd bug).
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        eprintln!("sapp-serve: failed to bind {addr}: {e}");
        e
    })?;
    println!(
        "sapp-serve up: http://{addr}  ({})",
        mode_label(args.attach.as_deref())
    );
    if args.hermetic || roots.debug_default {
        eprintln!(
            "sapp-serve hermetic: state={} config={} port={port}",
            roots.state_root.display(),
            roots.config_root.display()
        );
    }
    axum::serve(listener, app).await?;
    Ok(())
}
