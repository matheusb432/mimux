use std::{net::SocketAddr, path::PathBuf, time::Duration};

use anyhow::Context as _;
use clap::Parser as _;
use mimux_application::{
    agents::open_agent_store,
    ports::{FileSystemProbe as _, PhoneCardPublisher},
    profile_terminal_tabs::adopt_local_machine_name,
    system_settings::get_system_settings,
};
use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle, terminal::TerminalInstancePort};
use mimux_replica_application::open_replica_store;

use crate::{
    build_picker_child,
    cli::{Cli, Cmd, MultiplexerKind, ServeArgs, ServeIsolation},
    config_file::ServerConfigPath,
    is_loopback,
    mux::{
        MultiplexerExecutables, compose_driver, compose_terminal, resolve_terminal_shell_lifecycle,
        terminal_instance_port,
    },
    phone_card::{PhoneCardAgents, PhoneCardMonitor},
    state::{AppState, ConfiguredAutostartManager, DynTerminal, StreamState},
};

mod first_run;

/// How long the local socket lets its open requests finish once shutdown starts.
const LOCAL_SOCKET_SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(2);

/// Parses and runs the `mimux-server` process root, whose server serves `client` to browsers.
///
/// # Panics
///
/// Panics if Tokio cannot initialize the process runtime.
#[tokio::main]
pub async fn run(client: crate::EmbeddedClient) -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        None => {
            client.serve();
            run_serve(cli.serve).await
        }
        Some(Cmd::Connections(arguments)) => crate::connections::command::run(arguments).await,
        Some(Cmd::Up(arguments)) => crate::ops::run_up(&arguments, cli.serve.mux),
        Some(Cmd::Down) => crate::ops::run_down(),
        Some(Cmd::Status { json }) => {
            ensure_multiplexer_available(cli.serve.hermetic)?;
            let multiplexer = compose_driver(
                operational_multiplexer(cli.serve.mux).await?,
                &MultiplexerExecutables::from_environment()?,
                resolved_home()?,
            );
            crate::ops::run_status(multiplexer.as_ref(), json)
        }
        Some(Cmd::Pick(arguments)) => {
            ensure_multiplexer_available(cli.serve.hermetic)?;
            let multiplexer = compose_driver(
                operational_multiplexer(cli.serve.mux).await?,
                &MultiplexerExecutables::from_environment()?.with_instance_port(
                    TerminalInstancePort::from_exported_port(arguments.terminal_instance_port),
                ),
                resolved_home()?,
            );
            crate::picker::run_pick(multiplexer.as_ref(), arguments.attach.as_ref())
        }
        Some(Cmd::Demo(arguments)) => crate::demo::run(arguments).await,
        Some(Cmd::Deliver(arguments)) => crate::build_delivery::run(arguments),
        Some(Cmd::Doctor) => crate::doctor::run(&resolved_home()?),
        Some(Cmd::PhoneComputers(arguments)) => {
            let state_directory = crate::paths::resolve_state_directory(
                false,
                xdg_home_for_platform(
                    std::env::var("XDG_STATE_HOME").ok(),
                    cfg!(target_os = "linux"),
                ),
                cfg!(debug_assertions),
                &std::env::current_dir()?,
                platform_state_root(),
            );
            crate::phone_computer_list::run(arguments, &state_directory).await
        }
        Some(Cmd::AndroidApp(command)) => {
            let data_root = application_data_root(
                cli.serve.hermetic,
                &std::env::current_dir()?,
                cfg!(debug_assertions),
            );
            crate::android_app::run(command, &data_root).await
        }
        Some(Cmd::Data(command)) => {
            let data_root = application_data_root(
                cli.serve.hermetic,
                &std::env::current_dir()?,
                cfg!(debug_assertions),
            );
            let git_settings = git_settings(cli.serve.hermetic, data_root.as_path());
            crate::data::run(
                command,
                &mimux_infra::db::database_path_in(data_root.as_path()),
                git_settings.path().as_deref(),
            )
            .await
        }
    }
}

/// Resolves the `status` and `pick` multiplexer from `--mux`, then the saved setting.
///
/// Tmux covers an unreadable setting and the direct-shell lifecycle, which owns no multiplexer
/// sessions.
async fn operational_multiplexer(
    explicit: Option<MultiplexerKind>,
) -> anyhow::Result<TerminalMultiplexer> {
    if let Some(kind) = explicit {
        return Ok(kind.into());
    }
    let data_root = application_data_root(false, &std::env::current_dir()?, cfg!(debug_assertions));
    Ok(
        saved_terminal_shell_lifecycle(&mimux_infra::db::database_path_in(data_root.as_path()))
            .await
            .and_then(TerminalShellLifecycle::multiplexer)
            .unwrap_or(TerminalMultiplexer::Tmux),
    )
}

/// Reads the saved lifecycle without creating or migrating the database.
///
/// A missing database means no saved choice; any other failure is reported and ignored.
async fn saved_terminal_shell_lifecycle(
    database_path: &std::path::Path,
) -> Option<TerminalShellLifecycle> {
    if !database_path.exists() {
        return None;
    }
    let lifecycle = async {
        let mut connection = mimux_infra::db::connect_existing(database_path).await?;
        anyhow::Ok(
            get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
                .await?
                .terminal_shell_lifecycle(),
        )
    }
    .await;
    lifecycle
        .inspect_err(|error| {
            eprintln!("mimux-server: using tmux because the saved terminal setting is unreadable: {error:#}");
        })
        .ok()
}

fn application_data_root(
    hermetic: bool,
    working_directory: &std::path::Path,
    debug_build: bool,
) -> crate::paths::DataRoot {
    crate::paths::resolve_data_root(
        hermetic,
        xdg_home_for_platform(
            std::env::var("XDG_DATA_HOME").ok(),
            cfg!(target_os = "linux"),
        ),
        debug_build,
        working_directory,
        mimux_infra::db::real_data_root(),
    )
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

fn xdg_home_for_platform(xdg_home: Option<String>, target_is_linux: bool) -> Option<String> {
    target_is_linux.then_some(xdg_home).flatten()
}

fn platform_state_root() -> Option<PathBuf> {
    let base_directories = directories::BaseDirs::new()?;
    Some(
        base_directories
            .state_dir()
            .unwrap_or(base_directories.data_local_dir())
            .to_path_buf(),
    )
}

async fn run_serve(arguments: ServeArgs) -> anyhow::Result<()> {
    #[cfg(windows)]
    release_owned_console();
    let working_directory = std::env::current_dir()?;
    let debug_build = cfg!(debug_assertions);
    let state_directory = crate::paths::resolve_state_directory(
        arguments.isolation().is_hermetic(),
        xdg_home_for_platform(
            std::env::var("XDG_STATE_HOME").ok(),
            cfg!(target_os = "linux"),
        ),
        debug_build,
        &working_directory,
        platform_state_root(),
    );
    let log_directory = state_directory.logs();
    let observability = crate::observability::initialize(&log_directory)?;
    tracing::info!(
        event = "starting",
        log_directory = %log_directory.as_path().display(),
        "mimux-server lifecycle"
    );

    if !is_loopback(arguments.interface) {
        tracing::error!(
            interface = %arguments.interface,
            "refusing to bind a non-loopback interface (Phase 0 has no tunnel)"
        );
        drop(observability);
        std::process::exit(2);
    }

    let result = serve(arguments, &working_directory, debug_build, &state_directory).await;
    match &result {
        Ok(()) => tracing::info!(event = "stopped", "mimux-server lifecycle"),
        Err(error) => {
            tracing::error!(
                event = "failed",
                error = format!("{error:#}"),
                "mimux-server lifecycle"
            );
        }
    }
    drop(observability);
    result
}

/// Gives herdr-core a clean login environment before clients attach, since the restart that may
/// take ends every attachment, and a server start has already ended this server's own.
async fn ensure_herdr_core_login_environment(herdr_core: mimux_infra::herdr_core::HerdrCore) {
    if let Err(error) =
        tokio::task::spawn_blocking(move || herdr_core.prepare_terminal_start()).await
    {
        tracing::warn!(%error, "herdr-core environment check panicked");
    }
}

/// Opens the transcript index beside the server's logs; the server serves on without it when its
/// database cannot be opened.
async fn compose_agent_transcripts(
    state_directory: &crate::paths::StateDirectory,
    accounts: Vec<mimux_models::claude_usage::ClaudeAccount>,
    home: PathBuf,
) -> Option<crate::agent_transcripts::AgentTranscripts> {
    crate::agent_transcripts::AgentTranscripts::open(
        state_directory.agent_transcripts(),
        accounts,
        home,
    )
    .await
    .inspect_err(|error| {
        tracing::error!(
            error = format!("{error:#}"),
            "serving without the agent transcript index"
        );
    })
    .ok()
}

/// Follows the configured hosts over `ssh`, keeping their home addresses in `state_directory`.
fn compose_remote_hosts(
    state: AppState,
    arguments: &ServeArgs,
    config_path: &ServerConfigPath,
    state_directory: &crate::paths::StateDirectory,
) -> AppState {
    let configured = crate::remote_hosts::configured_hosts(config_path, &state.local_machine);
    state.with_remote_hosts(
        configured,
        mimux_infra::ssh::SshRemoteHosts::default(),
        crate::remote_hosts::RemoteHostTimerDivisor::new(arguments.remote_host_timer_divisor),
        arguments.local_networks_file.clone(),
        mimux_infra::remote_host_home_addresses::RemoteHostHomeAddressFile::new(
            state_directory.remote_host_home_addresses(),
        ),
    )
}

/// Fronts the local apps from `home` and publishes the phone card with the key file `config_path`
/// names.
fn compose_home(
    state: AppState,
    hermetic: bool,
    config_path: &ServerConfigPath,
    home: PathBuf,
) -> AppState {
    let publisher = crate::phone_card::compose_publisher(hermetic, config_path, &home);
    state.with_phone_card(publisher).with_apps(
        crate::apps::configured_apps(config_path),
        crate::apps::compose_starter(hermetic, home),
    )
}

/// Follows the usage of `accounts` and the account choice native surfaces save on this machine.
fn compose_usage(
    state: AppState,
    hermetic: bool,
    accounts: Vec<mimux_models::claude_usage::ClaudeAccount>,
) -> AppState {
    let client = crate::claude_usage::compose_client(hermetic, &accounts);
    let display_file = (!hermetic)
        .then(mimux_infra::usage_display::UsageDisplayFile::from_environment)
        .flatten();
    state
        .with_claude_usage(
            accounts,
            client,
            mimux_infra::claude_usage::default_claude_home(),
        )
        .with_usage_display(display_file)
}

/// The configured `[push] vapid_contact`; an unreadable or invalid one is logged and leaves the
/// pushes naming the default contact.
fn configured_push_contact(
    config_path: &ServerConfigPath,
) -> Option<mimux_models::PushVapidContact> {
    mimux_infra::web_push::config::read(config_path.as_path()).unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "ignoring the configured push contact"
        );
        None
    })
}

async fn open_application_database(
    database_path: &std::path::Path,
    local_machine: &mimux_models::MachineName,
) -> anyhow::Result<sqlx::SqlitePool> {
    first_run::initialize(database_path).await?;
    let pool = mimux_infra::db::build_runtime_pool(database_path)
        .await
        .with_context(|| {
            format!(
                "migrating application database at {}",
                database_path.display()
            )
        })?;
    adopt_local_machine_name(&pool, local_machine).await?;
    open_replica_store(&mimux_infra::app_db::SqliteAppDb::new(pool.clone())).await?;
    Ok(pool)
}

async fn serve(
    arguments: ServeArgs,
    working_directory: &std::path::Path,
    debug_build: bool,
    state_directory: &crate::paths::StateDirectory,
) -> anyhow::Result<()> {
    let port = crate::ops::resolve_port(arguments.port, |key| std::env::var(key).ok());
    let self_executable = std::env::current_exe()?.to_string_lossy().into_owned();
    let isolation = arguments.isolation();
    let hermetic = isolation.is_hermetic();
    let config_path = ServerConfigPath::from_environment(hermetic)?;
    let local_machine = crate::remote_hosts::configured_machine_name(&config_path)?;
    let proxy = mimux_infra::remote_hosts::read_proxy(config_path.as_path())?;
    let git_config = mimux_infra::remote_hosts::read_git(config_path.as_path())?;

    let data_root = application_data_root(hermetic, working_directory, debug_build);
    let database_path = mimux_infra::db::database_path_in(data_root.as_path());
    let pool = open_application_database(&database_path, &local_machine).await?;
    let configured_lifecycle = saved_startup_lifecycle(&pool).await?;
    let resolved_lifecycle = resolve_terminal_shell_lifecycle(arguments.mux, configured_lifecycle);
    let terminal_adapter_lifecycle = isolation.terminal_adapter_lifecycle(resolved_lifecycle);
    let active_lifecycle = terminal_adapter_lifecycle.unwrap_or(resolved_lifecycle);
    let multiplexer = terminal_adapter_lifecycle.and_then(TerminalShellLifecycle::multiplexer);
    let home = resolved_home()?;
    let executables = MultiplexerExecutables::from_environment()?;
    let (listener, bound_address) =
        bind_application_listener(SocketAddr::new(arguments.interface, port)).await?;
    let instance_port = if hermetic {
        TerminalInstancePort::default()
    } else {
        terminal_instance_port(bound_address.port())
    };
    let terminal: DynTerminal = compose_terminal(
        terminal_adapter_lifecycle,
        &executables,
        home.clone(),
        instance_port,
    );
    if multiplexer == Some(TerminalMultiplexer::HerdrCore) {
        ensure_herdr_core_login_environment(executables.herdr_core.clone()).await;
    }
    let herdr_core_activity = (multiplexer == Some(TerminalMultiplexer::HerdrCore))
        .then(|| mimux_infra::herdr_core::HerdrCoreActivity::new(executables.herdr_core.clone()));
    let terminal_activity_client =
        (multiplexer == Some(TerminalMultiplexer::Tmux)).then_some(executables.tmux);

    let picker = build_picker_child(&self_executable, multiplexer, instance_port);
    let autostart = compose_autostart_manager(hermetic, &self_executable, port);
    let push = compose_push_gateway(isolation, &config_path)?;
    let upload_staging_path = data_root.as_path().join("uploads");
    let upload_staging =
        mimux_infra::fs::UploadStagingDirectory::open_cleared(upload_staging_path.clone())
            .with_context(|| {
                format!(
                    "preparing the upload staging directory at {}",
                    upload_staging_path.display()
                )
            })?;
    let state = AppState::new(
        pool,
        local_machine.clone(),
        autostart,
        push,
        StreamState::new(picker, working_directory.to_path_buf()),
        terminal_activity_client,
        herdr_core_activity,
        terminal,
        active_lifecycle,
        upload_staging,
    );
    let state = compose_remote_hosts(state, &arguments, &config_path, state_directory);
    let claude_accounts = crate::claude_usage::configured_accounts(&config_path);
    let homes = mimux_infra::agent_processes::AgentHomes::configured(&claude_accounts);
    let detector = crate::agents::configured_turn_question_detector(&config_path, &home);
    let state =
        compose_agents(state, local_machine.into(), &database_path, homes, detector).await?;
    let transcripts =
        compose_agent_transcripts(state_directory, claude_accounts.clone(), home.clone()).await;
    let state = compose_usage(state, hermetic, claude_accounts)
        .with_agent_transcripts(transcripts)
        .with_resource_monitors(state_directory.resource_monitors());
    let state = compose_home(state, hermetic, &config_path, home).with_android_app_releases(
        mimux_infra::android_app_releases::AndroidAppReleaseDirectory::new(
            data_root.android_app_releases(),
        ),
    );
    let transport = bind_stream_listener(
        &arguments,
        port,
        proxy.as_ref().and_then(|config| config.stream_ip),
    )
    .await?;
    serve_connections(
        state,
        Listeners {
            proxy_origin: proxy.map(|config| config.origin),
            tcp: listener,
            bound_address,
            transport,
        },
        isolation,
        git_config,
        &data_root,
        &database_path,
    )
    .await
}

/// Binds the WebTransport listener at the address `--webtransport-interface` names, or else at
/// loopback, the configured proxy stream address and the addresses mapped by Tailscale Serve.
async fn bind_stream_listener(
    arguments: &ServeArgs,
    port: u16,
    proxy_stream_ip: Option<std::net::IpAddr>,
) -> anyhow::Result<std::sync::Arc<crate::webtransport::TransportRuntime>> {
    // Reusing an ephemeral TCP port number for UDP can collide with another UDP socket, so
    // `--port 0` leaves both choices to the system; clients learn the UDP port at bootstrap.
    crate::webtransport::TransportRuntime::bind(
        arguments.webtransport_interface.map_or(
            crate::webtransport::ListenerAddressChoice::Routed {
                loopback: arguments.interface,
                proxy_stream_ip,
            },
            crate::webtransport::ListenerAddressChoice::Fixed,
        ),
        arguments.webtransport_port.unwrap_or(port),
    )
    .await
}

/// Binds the loopback listener at `address`, whose port, chosen by the system for port 0, names
/// this server instance.
async fn bind_application_listener(
    address: SocketAddr,
) -> anyhow::Result<(tokio::net::TcpListener, SocketAddr)> {
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("binding {address}"))?;
    let bound_address = listener
        .local_addr()
        .context("reading the mimux-server listener address")?;
    Ok((listener, bound_address))
}

/// The bound application listener and the WebTransport listener beside it.
struct Listeners {
    proxy_origin: Option<mimux_models::connections::HttpsConnectionOrigin>,
    tcp: tokio::net::TcpListener,
    bound_address: SocketAddr,
    transport: std::sync::Arc<crate::webtransport::TransportRuntime>,
}

/// Starts the git module and the connection workers, serves until shutdown, and then stops
/// them and the database.
async fn serve_connections(
    state: AppState,
    listeners: Listeners,
    isolation: ServeIsolation,
    git_config: mimux_infra::remote_hosts::GitConfig,
    data_root: &crate::paths::DataRoot,
    database_path: &std::path::Path,
) -> anyhow::Result<()> {
    let hermetic = isolation.is_hermetic();
    let state = state.with_sample_agents(crate::demo::SampleAgentTerminal::for_server(isolation));
    let shutdown = tokio_util::sync::CancellationToken::new();
    let git_module = start_git_module(
        &state,
        hermetic,
        listeners.bound_address.port(),
        data_root.as_path(),
        database_path,
        git_config,
    )
    .await;
    if let Some(git_module) = &git_module {
        git_module.attach(&state);
    }
    let tasks_module = start_tasks_module(&state, hermetic, data_root.as_path(), &shutdown).await;
    let (application, local_application, grpc_health, security) = compose_connections(
        &state,
        database_path,
        listeners.bound_address,
        listeners.proxy_origin,
        &listeners.transport,
        ModuleRoutes {
            git: git_module
                .as_ref()
                .map(crate::git_module::GitModuleHost::routes),
            tasks: tasks_module
                .as_ref()
                .map(crate::tasks_module::TasksModuleHost::routes),
        },
    )
    .await?;
    // Host admission sits outside traffic counting so refused hosts do not count as traffic.
    let loopback_application = application.layer(axum::middleware::from_fn_with_state(
        security.clone(),
        crate::connections::loopback_hosts::admit_loopback,
    ));
    let connections_shutdown = tokio_util::sync::CancellationToken::new();
    let power_worker =
        spawn_power_announcement(&state, &listeners.transport, &connections_shutdown);
    let connection_workers = spawn_connection_workers(
        hermetic,
        &state,
        security,
        listeners.transport,
        &connections_shutdown,
    );
    let local_socket =
        spawn_local_socket(listeners.bound_address.port(), local_application, &shutdown).await;
    report_ready(listeners.bound_address, data_root.as_path(), hermetic);
    let db = state.db.clone();
    let result = serve_until_signal(
        state,
        listeners.tcp,
        loopback_application,
        grpc_health,
        isolation.stops_when_input_ends(),
        &shutdown,
    )
    .await;
    connections_shutdown.cancel();
    // A failed worker or local socket still lets the modules stop and the database close.
    let connections_joined =
        join_workers(connection_workers.into_iter().chain(
            power_worker.map(|worker| ("joining this machine's power announcements", worker)),
        ))
        .await;
    let local_socket_served = match local_socket {
        Some(local_socket) => local_socket
            .await
            .context("joining mimux-server's local socket")
            .and_then(|served| served),
        None => Ok(()),
    };
    if let Some(git_module) = git_module {
        git_module.stop().await;
    }
    if let Some(tasks_module) = tasks_module {
        tasks_module.stop().await;
    }
    let database_closed = db.shutdown().await;
    result
        .and(connections_joined)
        .and(local_socket_served)
        .and(database_closed)
}

/// Serves until a shutdown signal arrives, or standard input ends when `stops_when_input_ends`, or
/// serving fails, and cancels `shutdown` either way so the local socket stops with the loopback
/// listener.
async fn serve_until_signal(
    state: AppState,
    listener: tokio::net::TcpListener,
    application: axum::Router,
    grpc_health: crate::grpc::GrpcHealth,
    stops_when_input_ends: bool,
    shutdown: &tokio_util::sync::CancellationToken,
) -> anyhow::Result<()> {
    let signal = tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            tokio::select! {
                () = shutdown_signal() => {}
                () = input_ended(), if stops_when_input_ends => {}
            }
            shutdown.cancel();
        }
    });
    let result =
        serve_application(state, listener, application, grpc_health, shutdown.clone()).await;
    shutdown.cancel();
    signal.abort();
    result
}

/// Starts the tasks module beside the application, following the joined peers into its fleet; the
/// application serves on without it when it cannot start.
async fn start_tasks_module(
    state: &AppState,
    hermetic: bool,
    application_data_root: &std::path::Path,
    shutdown: &tokio_util::sync::CancellationToken,
) -> Option<crate::tasks_module::TasksModuleHost> {
    let settings = crate::tasks_module::tasks_settings(hermetic, application_data_root);
    let mut module = crate::tasks_module::TasksModuleHost::start(state, settings, shutdown)
        .await
        .inspect_err(|error| {
            tracing::error!(
                error = format!("{error:#}"),
                "serving without the tasks module"
            );
        })
        .ok()?;
    module.attach(state, shutdown);
    state.workspace.refresh(&state.db).await;
    Some(module)
}

/// The routes of the modules that started beside the application.
pub(crate) struct ModuleRoutes {
    pub(crate) git: Option<tonic::service::Routes>,
    pub(crate) tasks: Option<tonic::service::Routes>,
}

/// gtl's `config.toml`, which a hermetic server keeps beside the git module's data.
fn git_settings(
    hermetic: bool,
    application_data_root: &std::path::Path,
) -> gtl_server::GitSettings {
    if hermetic {
        let data_root =
            crate::git_module::GitDataRoot::from_environment(hermetic, application_data_root);
        gtl_server::GitSettings::File(data_root.as_path().join("config.toml"))
    } else {
        gtl_server::GitSettings::User
    }
}

/// Starts the git module beside the application; the application serves on without it when it
/// cannot start.
async fn start_git_module(
    state: &AppState,
    hermetic: bool,
    port: u16,
    application_data_root: &std::path::Path,
    database_path: &std::path::Path,
    git_config: mimux_infra::remote_hosts::GitConfig,
) -> Option<crate::git_module::GitModuleHost> {
    let data_root =
        crate::git_module::GitDataRoot::from_environment(hermetic, application_data_root);
    let peers = gtl_server::GitPeers::from_box_names(
        state
            .remote_hosts
            .configured()
            .iter()
            .map(|host| host.as_ref().to_owned()),
    )
    .with_upstream(
        state
            .remote_hosts
            .upstream()
            .map(|host| host.as_ref().to_owned()),
    );
    let settings = git_settings(hermetic, application_data_root);
    let catalogue = crate::git_module::CoreProjectCatalogue::start(state);
    let host = crate::git_module::GitModuleHost::start(
        database_path,
        catalogue.clone(),
        &data_root,
        settings,
        gtl_server::GitBoxSync {
            peers,
            box_sync_default: git_config.box_sync,
            periodic_fetch: git_config.periodic_fetch,
            peer_checkouts: std::sync::Arc::new(gtl_server::SshPeerCheckouts::new()),
        },
        crate::git_module::diff_window(hermetic, port),
    )
    .await
    .inspect_err(|error| {
        tracing::error!(
            error = format!("{error:#}"),
            "serving without the git module"
        );
    })
    .ok()?;
    let registered = match resolved_home() {
        Ok(home) => catalogue.register_legacy_projects(&home).await,
        Err(error) => Err(error),
    };
    if let Err(error) = registered {
        tracing::warn!(
            error = format!("{error:#}"),
            "registering the git module's legacy projects in core failed"
        );
    }
    Some(host)
}

/// Binds the local socket of the instance the loopback listener's `port` names and serves
/// `application` on it until `shutdown` is cancelled; the loopback listener serves on alone when
/// the socket cannot be bound, such as while another mimux-server holds it.
async fn spawn_local_socket(
    port: u16,
    application: axum::Router,
    shutdown: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<anyhow::Result<()>>> {
    let bound = async {
        let endpoint = crate::local_socket::endpoint(port)?;
        let listener = crate::local_socket::bind(&endpoint).await?;
        Ok::<_, anyhow::Error>((endpoint, listener))
    }
    .await;
    let (endpoint, listener) = bound
        .inspect_err(|error| {
            tracing::error!(
                error = format!("{error:#}"),
                "serving without mimux-server's local socket"
            );
        })
        .ok()?;
    tracing::info!(
        socket = %endpoint.path().display(),
        "serving mimux-server's local socket"
    );
    Some(tokio::spawn(crate::local_socket::serve(
        listener,
        application,
        shutdown.clone().cancelled_owned(),
        LOCAL_SOCKET_SHUTDOWN_GRACE_PERIOD,
    )))
}

/// Tells the other boxes and this server's clients when this machine goes to sleep, shuts down, or
/// wakes, as logind reports it, until `shutdown`.
#[cfg(target_os = "linux")]
#[expect(
    clippy::unnecessary_wraps,
    reason = "other platforms have no power announcements to spawn"
)]
fn spawn_power_announcement(
    state: &AppState,
    transport: &std::sync::Arc<crate::webtransport::TransportRuntime>,
    shutdown: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    Some(tokio::spawn(crate::power_announcement::follow_power(
        mimux_infra::logind_power_events::LogindPowerEventSource::system(),
        crate::power_announcement::ServerPowerAnnouncer {
            state: state.clone(),
            transport: std::sync::Arc::clone(transport),
        },
        shutdown.clone(),
    )))
}

#[cfg(not(target_os = "linux"))]
const fn spawn_power_announcement(
    _state: &AppState,
    _transport: &std::sync::Arc<crate::webtransport::TransportRuntime>,
    _shutdown: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    None
}

/// Has the origin replication announces and the WebTransport listener follow whether Tailscale
/// Serve maps this server, until `shutdown`. Only a server that is not hermetic and whose listener
/// follows the access routes reads the mapping on its own; others read it while they have joined
/// peers or when a client asks, so tests and development servers leave this machine's Tailscale
/// alone.
fn spawn_tailscale_serve_follower(
    hermetic: bool,
    state: &AppState,
    transport: &std::sync::Arc<crate::webtransport::TransportRuntime>,
    security: &crate::connections::ConnectionSecurity,
    shutdown: &tokio_util::sync::CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let security = security.clone();
    tokio::spawn(
        crate::tailscale_serve::TailscaleServe::new(
            state.workspace.clone(),
            std::sync::Arc::clone(transport),
        )
        .follow(
            move || {
                let security = security.clone();
                async move { security.tailscale_status().await }
            },
            !hermetic && transport.follows_routes(),
            shutdown.clone(),
        ),
    )
}

/// Starts what serves the other boxes and clients beside the gRPC listener: workspace replication,
/// the WebTransport listener, and the follower of the Tailscale Serve mapping both track.
fn spawn_connection_workers(
    hermetic: bool,
    state: &AppState,
    security: crate::connections::ConnectionSecurity,
    transport: std::sync::Arc<crate::webtransport::TransportRuntime>,
    shutdown: &tokio_util::sync::CancellationToken,
) -> [(&'static str, tokio::task::JoinHandle<()>); 3] {
    [
        (
            "joining the Tailscale Serve follower",
            spawn_tailscale_serve_follower(hermetic, state, &transport, &security, shutdown),
        ),
        (
            "joining workspace replication",
            tokio::spawn(state.workspace.clone().run(
                state.clone(),
                security.clone(),
                shutdown.clone(),
            )),
        ),
        (
            "joining WebTransport listener",
            tokio::spawn(transport.run(state.clone(), security, shutdown.clone())),
        ),
    ]
}

/// Records this machine's name in the database before anything reads its saved tabs, naming the
/// tabs an earlier Mimux or an imported snapshot left without one.
async fn adopt_local_machine_name(
    pool: &sqlx::SqlitePool,
    local_machine: &mimux_models::MachineName,
) -> anyhow::Result<()> {
    let mut connection = pool
        .acquire()
        .await
        .context("acquiring database connection for this machine's name")?;
    let adopted = adopt_local_machine_name::execute(
        adopt_local_machine_name::AdoptLocalMachineName {
            name: local_machine.clone(),
        },
        &mut connection,
    )
    .await
    .context("recording this machine's name in the database")?;
    if adopted.terminal_tabs_named > 0 {
        tracing::info!(
            machine = %local_machine,
            tabs = adopted.terminal_tabs_named,
            "named this machine's saved tabs"
        );
    }
    if let Some(name_previous) = adopted.name_previous {
        tracing::warn!(
            machine = %local_machine,
            machine_previous = %name_previous,
            "`remote.name` changed; saved tabs on the previous name now read as that machine's"
        );
    }
    Ok(())
}

/// Opens the replica store once this machine's name is recorded, versioning what the triggers
/// could not: a new or imported database's records.
async fn open_replica_store(
    db: &mimux_infra::app_db::SqliteAppDb,
) -> anyhow::Result<mimux_replica_application::ports::ReplicaStoreIdentity> {
    let opened = open_replica_store::execute(
        open_replica_store::OpenReplicaStore {
            fresh_incarnation: mimux_replica_infra::random_incarnation()?,
        },
        db,
        &crate::workspace_replication::record_kinds(db)?,
    )
    .await
    .context("opening the replica store")?;
    if opened.records_stamped > 0 || opened.records_tombstoned > 0 {
        tracing::info!(
            stamped = opened.records_stamped,
            tombstoned = opened.records_tombstoned,
            sync_rev = opened.identity.sync_rev.get(),
            "versioned replica records"
        );
    }
    Ok(opened.identity)
}

async fn saved_startup_lifecycle(
    pool: &sqlx::SqlitePool,
) -> anyhow::Result<TerminalShellLifecycle> {
    let mut connection = pool
        .acquire()
        .await
        .context("acquiring database connection for startup settings")?;
    Ok(
        get_system_settings::execute(get_system_settings::GetSystemSettings, &mut connection)
            .await
            .context("reading startup system settings")?
            .terminal_shell_lifecycle(),
    )
}

/// Opens the agent thread store as `host`, restores this host's threads into the agent monitor,
/// replays the reports spooled while the server was down, and registers the sessions that ran
/// meanwhile without reporting, as the records in `homes` show them.
async fn compose_agents(
    state: AppState,
    host: mimux_models::agents::AgentHostName,
    database_path: &std::path::Path,
    homes: mimux_infra::agent_processes::AgentHomes,
    turn_question_detector: Option<mimux_infra::agent_turn_questions::ClaudeTurnQuestionDetector>,
) -> anyhow::Result<AppState> {
    let store = open_agent_store::execute(
        open_agent_store::OpenAgentStore {
            host,
            fresh_incarnation: mimux_infra::agent_threads::random_incarnation()?,
            now: crate::agents::now(),
        },
        &state.db,
    )
    .await
    .context("opening the agent thread store")?;
    // The CLI finds the spool beside the database it reads the host credential next to.
    let spool = database_path
        .with_file_name(mimux_wire::agents::report_spool::AGENT_REPORT_SPOOL_FILE_NAME);
    let state = state.with_agents(store, spool, homes, turn_question_detector);
    state.agents.replay_spool().await;
    state.agents.recover_sessions().await;
    Ok(state)
}

/// What the line on standard output that reports the server ready starts with, before its address.
const READY_LINE_PREFIX: &str = "mimux-server up: http://";

/// The address a server's ready line reports it listening at, which `demo` reads from its server.
pub(crate) fn ready_line_address(line: &str) -> Option<SocketAddr> {
    line.strip_prefix(READY_LINE_PREFIX)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn report_ready(bound_address: SocketAddr, data_root: &std::path::Path, hermetic: bool) {
    println!("{READY_LINE_PREFIX}{bound_address} (session picker)");
    if hermetic {
        eprintln!(
            "mimux-server hermetic: data={} port={}",
            data_root.display(),
            bound_address.port()
        );
    }
    tracing::info!(
        event = "ready",
        address = %bound_address,
        data_root = %data_root.display(),
        hermetic = hermetic,
        "mimux-server lifecycle"
    );
}

async fn compose_connections(
    state: &AppState,
    database_path: &std::path::Path,
    bound_address: SocketAddr,
    proxy_origin: Option<mimux_models::connections::HttpsConnectionOrigin>,
    transport: &std::sync::Arc<crate::webtransport::TransportRuntime>,
    modules: ModuleRoutes,
) -> anyhow::Result<(
    axum::Router,
    axum::Router,
    crate::grpc::GrpcHealth,
    crate::connections::ConnectionSecurity,
)> {
    let credential_directory = database_path
        .parent()
        .context("resolving the connection state directory")?;
    let credential = mimux_infra::connections::host_credential(credential_directory)?;
    let origin =
        mimux_models::connections::ConnectionOrigin::parse(&format!("http://{bound_address}"))?;
    let cli_executable =
        std::env::current_exe()?.with_file_name(if cfg!(windows) { "mimux.exe" } else { "mimux" });
    let tailscale = mimux_infra::connections::tailscale::TailscaleCli::new(
        cli_executable,
        bound_address.port(),
    );
    let security = crate::connections::ConnectionSecurity::new(
        &credential,
        state.database.clone(),
        origin,
        proxy_origin,
        tailscale,
    );
    let grpc_api = crate::grpc::GrpcApi::build(state.clone(), modules)
        .await?
        .with_connections(
            security.clone(),
            transport.clone(),
            state.local_machine.clone(),
        );
    let (grpc_router, local_application, grpc_health) = grpc_api.into_parts();
    let protect =
        axum::middleware::from_fn_with_state(security.clone(), crate::connections::protect);
    // Outside `protect`, so the requests it rejects count too; `identify_traffic`, inside it,
    // names the paired device a request authenticated as.
    let count_traffic =
        axum::middleware::from_fn_with_state(state.traffic.clone(), crate::traffic::count_http);
    let identify_traffic = axum::middleware::from_fn(crate::traffic::identify_http_client);
    // The cross-origin layer would answer app frames' `null`-origin preflights itself, so app
    // routes join outside it and `protect` answers them.
    let application = crate::http::router(state.clone())
        .merge(grpc_router)
        .layer(identify_traffic.clone())
        .layer(protect.clone())
        .layer(count_traffic.clone())
        .route_layer(crate::connections::cross_origin_layer())
        .merge(
            crate::http::apps::router(state.clone())
                .layer(identify_traffic)
                .layer(protect)
                .layer(count_traffic),
        );
    Ok((application, local_application, grpc_health, security))
}

/// The activity monitor and the client of the lifecycle that supplies this machine's activity.
struct LocalActivity {
    monitor: Option<crate::terminal_activity::TerminalActivityMonitor>,
    tmux: Option<mimux_infra::tmux::Tmux>,
    herdr_core: Option<mimux_infra::herdr_core::HerdrCoreActivity>,
}

/// Starts the activity monitor on the lifecycle's client, when the lifecycle supplies activity.
fn spawn_activity_monitor<F, R>(
    local: LocalActivity,
    remote: crate::terminal_activity::RemoteActivitySources<F>,
    push: crate::terminal_activity::AttentionPushDispatch<mimux_infra::web_push::WebPushGateway>,
    cancellation: tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>>
where
    F: Fn(mimux_models::RemoteHost) -> R + Send + 'static,
    R: mimux_application::ports::terminal_activity_client::HostActivityClient,
{
    let monitor = local.monitor?;
    Some(match (local.tmux, local.herdr_core) {
        (Some(tmux), _) => tokio::spawn(monitor.run(tmux, remote, push, cancellation)),
        (None, Some(herdr_core)) => {
            tokio::spawn(monitor.run(herdr_core, remote, push, cancellation))
        }
        (None, None) => return None,
    })
}

/// Follows the apps' items, filed under the projects' paths, and pushes those that start needing
/// the user.
fn spawn_app_items(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> [(&'static str, tokio::task::JoinHandle<()>); 3] {
    let (paths, paths_receiver) =
        tokio::sync::watch::channel(mimux_models::apps::items::AppProjectPaths::default());
    let paths_worker = tokio::spawn(crate::app_items::follow_project_paths(
        state.db.clone(),
        state.database.clone(),
        state.committed_changes.subscribe(),
        paths,
        cancellation.clone(),
    ));
    let items_worker = tokio::spawn(
        state
            .app_items
            .clone()
            .run(paths_receiver, cancellation.clone()),
    );
    let pushes_worker = tokio::spawn(state.app_items.clone().push_items(
        crate::app_items::AppItemPushDispatch {
            database: state.database.clone(),
            db: state.db.clone(),
            gateway: state.push.clone(),
            committed_changes: state.committed_changes.subscribe(),
        },
        cancellation.clone(),
    ));
    [
        ("joining app items monitor", items_worker),
        ("joining app item pushes", pushes_worker),
        ("joining app project paths", paths_worker),
    ]
}

async fn serve_application(
    state: AppState,
    listener: tokio::net::TcpListener,
    application: axum::Router,
    grpc_health: crate::grpc::GrpcHealth,
    shutdown: tokio_util::sync::CancellationToken,
) -> anyhow::Result<()> {
    state.resource_monitors.resume().await;
    let activity_cancellation = tokio_util::sync::CancellationToken::new();
    let remote_activity = crate::terminal_activity::RemoteActivitySources {
        hosts: state.remote_hosts.clone(),
        clients: {
            let remote_hosts = state.remote_hosts.client.clone();
            move |host| remote_hosts.host_activity(host)
        },
    };
    let remote_hosts_worker = tokio::spawn(
        state
            .remote_hosts
            .clone()
            .run(activity_cancellation.clone()),
    );
    let host_wake_worker = spawn_host_wake_presence(&state, &activity_cancellation);
    let agents_worker = tokio::spawn(state.agents.clone().run(activity_cancellation.clone()));
    // Stops before the agent monitor, so its last store holds every report the replay applied.
    let spool_cancellation = tokio_util::sync::CancellationToken::new();
    let spool_replay = tokio::spawn({
        let agents = state.agents.clone();
        let cancellation = spool_cancellation.clone();
        async move { agents.replay_spool_until(&cancellation).await }
    });
    let app_items_workers = spawn_app_items(&state, &activity_cancellation);
    let workspace_store_worker = tokio::spawn(state.workspace.clone().follow_store(
        state.db.clone(),
        state.committed_changes.subscribe(),
        activity_cancellation.clone(),
    ));
    let usage_worker = spawn_usage(&state, &activity_cancellation);
    let wake_relay_worker = spawn_wake_relay_certificates(&state, &activity_cancellation);
    let transcripts_worker = spawn_agent_transcripts(&state, &activity_cancellation);
    let sleep_hold_worker = spawn_sleep_hold(&state, &activity_cancellation);
    let phone_card_worker = spawn_phone_card(
        &state.phone_card,
        state.phone_card.publisher(),
        state.agents.clone(),
        &activity_cancellation,
    );
    let activity_worker = spawn_activity_monitor(
        LocalActivity {
            monitor: state.terminal_activity,
            tmux: state.terminal_activity_client,
            herdr_core: state.herdr_core_activity,
        },
        remote_activity,
        crate::terminal_activity::AttentionPushDispatch {
            machine: state.local_machine.clone(),
            database: state.database,
            gateway: state.push,
            committed_changes: state.committed_changes.subscribe(),
            local_agents: state.agents.subscribe_local(),
        },
        activity_cancellation.clone(),
    );
    let result = crate::grpc::serve(
        listener,
        application,
        grpc_health,
        shutdown.cancelled_owned(),
        Duration::from_secs(2),
    )
    .await;
    // Stops sampling before slower shutdown work, so no recording samples or ends meanwhile.
    state.resource_monitors.shutdown().await;
    spool_cancellation.cancel();
    let replayed = join_workers([("joining the agent report spool replay", spool_replay)]).await;
    activity_cancellation.cancel();
    state.app_starts.shutdown().await;
    let mut workers = Vec::new();
    if let Some(worker) = activity_worker {
        workers.push(("joining terminal activity monitor", worker));
    }
    workers.extend(transcripts_worker.map(|worker| ("joining the transcript index", worker)));
    workers.extend(sleep_hold_worker.map(|worker| ("joining the sleep hold", worker)));
    workers.extend(phone_card_worker.map(|worker| ("joining the phone card", worker)));
    workers.extend(
        wake_relay_worker.map(|worker| ("joining the wake relay certificate reader", worker)),
    );
    workers.extend([
        ("joining remote host listings", remote_hosts_worker),
        ("joining the host wake presence", host_wake_worker),
        ("joining agent monitor", agents_worker),
        (
            "joining the usage monitor and display follower",
            usage_worker,
        ),
        (
            "joining the workspace store follower",
            workspace_store_worker,
        ),
    ]);
    workers.extend(app_items_workers);
    let joined = join_workers(workers).await;
    replayed.and(joined)?;
    result
}

/// Tells this machine's peers which hosts it can wake now, until `cancellation`.
fn spawn_host_wake_presence(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let workspace = state.workspace.clone();
    tokio::spawn(crate::remote_hosts::tell_peers_wakeable_hosts(
        state.remote_hosts.subscribe(),
        move |hosts| match mimux_wire::host_wake::host_wake_presence(hosts) {
            Ok(list) => workspace.presence().publish(list),
            Err(error) => tracing::warn!(
                error = format!("{:#}", anyhow::Error::from(error)),
                "the hosts this machine can wake fit no presence list"
            ),
        },
        cancellation.clone(),
    ))
}

/// Reads the configured wake relay's certificates, which this machine passes to the clients it
/// authenticates, until `cancellation`; without a relay nothing runs.
fn spawn_wake_relay_certificates(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let relay = state.remote_hosts.wake_relay()?.clone();
    let source =
        match mimux_infra::connections::wake_relay_certificates::WakeRelayCertificateSource::new() {
            Ok(source) => source,
            Err(error) => {
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::from(error)),
                    "the wake relay's certificates cannot be read"
                );
                return None;
            }
        };
    Some(tokio::spawn(state.wake_relay_certificates.clone().follow(
        source,
        relay,
        cancellation.clone(),
    )))
}

/// Refreshes usage and follows the saved account choice until `cancellation`.
fn spawn_usage(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> tokio::task::JoinHandle<()> {
    let usage = state.claude_usage.clone().run(cancellation.clone());
    let display = state.usage_display.clone().run(cancellation.clone());
    tokio::spawn(async move {
        tokio::join!(usage, display);
    })
}

/// Holds this machine's sleep off through logind and GNOME's session manager while its agents
/// work, and its desktop's idle suspend off while its terminals are in use, telling its peers
/// what holds it, until `cancellation`.
#[cfg(target_os = "linux")]
#[expect(
    clippy::unnecessary_wraps,
    reason = "other platforms have no sleep hold to spawn"
)]
fn spawn_sleep_hold(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let (mode, active) = tokio::sync::watch::channel(mimux_models::system_settings::KeepAwake::Off);
    let settings = crate::sleep_hold::follow_settings(
        state.database.clone(),
        state.committed_changes.subscribe(),
        mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor::system(),
        mode,
        cancellation.clone(),
    );
    let agents = crate::sleep_hold::follow_agents(
        mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor::system(),
        state.agents.subscribe_local(),
        active.clone(),
        state.sleep_holds.clone(),
        cancellation.clone(),
    );
    let terminal_use = crate::sleep_hold::follow_terminal_use(
        mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor::system(),
        active,
        state.sleep_holds.clone(),
        cancellation.clone(),
    );
    let workspace = state.workspace.clone();
    let peers = crate::sleep_hold::tell_peers(
        state.sleep_holds.clone(),
        move |holds| match mimux_wire::sleep_hold::sleep_hold_presence(holds) {
            Ok(list) => {
                workspace.presence().publish(list);
            }
            Err(error) => tracing::warn!(
                error = format!("{:#}", anyhow::Error::from(error)),
                "what holds this machine's sleep off fits no presence list"
            ),
        },
        cancellation.clone(),
    );
    Some(tokio::spawn(async move {
        tokio::join!(settings, agents, terminal_use, peers);
    }))
}

#[cfg(not(target_os = "linux"))]
const fn spawn_sleep_hold(
    _state: &AppState,
    _cancellation: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    None
}

/// Shows the phone card while a client has it on, until `cancellation`, which ends it; without a
/// publisher nothing runs.
fn spawn_phone_card<Publisher: PhoneCardPublisher>(
    phone_card: &PhoneCardMonitor,
    publisher: Option<Publisher>,
    agents: impl PhoneCardAgents,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    Some(tokio::spawn(phone_card.clone().run(
        publisher?,
        agents,
        crate::agents::now,
        cancellation.clone(),
    )))
}

/// Keeps the transcript index caught up until `cancellation`.
fn spawn_agent_transcripts(
    state: &AppState,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Option<tokio::task::JoinHandle<()>> {
    let transcripts = state.agent_transcripts.clone()?;
    Some(tokio::spawn(transcripts.run(cancellation.clone())))
}

/// Joins every worker, so a failed one keeps none of the others from finishing, such as the
/// agent monitor's last store; then reports the first failure, in the order given.
async fn join_workers(
    workers: impl IntoIterator<Item = (&'static str, tokio::task::JoinHandle<()>)>,
) -> anyhow::Result<()> {
    let mut joined = Ok(());
    for (context, worker) in workers {
        let outcome = worker.await.context(context);
        if joined.is_ok() {
            joined = outcome;
        }
    }
    joined
}

fn compose_push_gateway(
    isolation: ServeIsolation,
    config_path: &ServerConfigPath,
) -> anyhow::Result<mimux_infra::web_push::WebPushGateway> {
    Ok(if isolation.sends_push() {
        mimux_infra::web_push::WebPushGateway::new(configured_push_contact(config_path))?
    } else {
        mimux_infra::web_push::WebPushGateway::withholding()
    })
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

// Hide Task Scheduler's console while preserving a caller's shared terminal.
#[cfg(windows)]
fn release_owned_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};

    let mut process_ids = [0_u32; 2];
    // SAFETY: the length passed matches the process ID buffer.
    let attached = unsafe { GetConsoleProcessList(process_ids.as_mut_ptr(), 2) };
    if attached == 1 {
        // SAFETY: FreeConsole has no preconditions.
        unsafe { FreeConsole() };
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
                tracing::warn!(%error, "failed to install the SIGTERM handler");
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Resolves once standard input ends or fails to read. The read blocks a thread of its own, since a
/// blocking task would hold up the runtime's shutdown until it returned.
async fn input_ended() {
    let (ended, ended_receiver) = tokio::sync::oneshot::channel::<()>();
    let reader = std::thread::Builder::new()
        .name("input-end".to_owned())
        .spawn(move || {
            match std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink()) {
                Ok(_) => tracing::info!("standard input ended, so mimux-server stops"),
                Err(error) => {
                    tracing::warn!(%error, "reading standard input failed, so mimux-server stops");
                }
            }
            let _ = ended.send(());
        });
    if let Err(error) = reader {
        tracing::warn!(%error, "failed to watch standard input for its end");
        std::future::pending::<()>().await;
    }
    let _ = ended_receiver.await;
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::phone_card::stand_in::{self, StandInAgents, StandInPublisher};

    #[tokio::test]
    async fn a_failed_worker_is_reported_once_every_worker_finished() {
        let (finished, mut finishing) = tokio::sync::watch::channel(false);
        let failed = tokio::spawn(std::future::pending::<()>());
        failed.abort();
        let slow = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            finished.send_replace(true);
        });
        let joined = join_workers([
            ("joining the failed worker", failed),
            ("joining the slow worker", slow),
        ])
        .await;
        assert!(*finishing.borrow_and_update());
        let error = format!("{:#}", joined.unwrap_err());
        assert!(error.starts_with("joining the failed worker"), "{error}");
    }

    #[tokio::test(start_paused = true)]
    async fn joining_the_phone_card_at_shutdown_waits_for_its_end() {
        let phone_card = PhoneCardMonitor::new(None);
        let (publisher, mut requests) = StandInPublisher::new();
        let cancellation = tokio_util::sync::CancellationToken::new();
        let worker = spawn_phone_card(
            &phone_card,
            Some(publisher),
            StandInAgents::new(stand_in::local(Vec::new())),
            &cancellation,
        );
        assert!(phone_card.turn_on().await.unwrap().is_on());
        assert!(matches!(
            requests.try_recv(),
            Ok(stand_in::Request::Start(_))
        ));

        cancellation.cancel();
        join_workers(worker.map(|worker| ("joining the phone card", worker)))
            .await
            .unwrap();
        assert_eq!(requests.try_recv(), Ok(stand_in::Request::End));
    }

    #[tokio::test]
    async fn no_phone_card_runs_without_a_publisher() {
        let config_path =
            ServerConfigPath::from_override(true, Some("/nonexistent/config.toml".into())).unwrap();
        let publisher =
            crate::phone_card::compose_publisher(true, &config_path, Path::new("/nonexistent"));
        let worker = spawn_phone_card(
            &PhoneCardMonitor::new(None),
            publisher,
            StandInAgents::new(stand_in::local(Vec::new())),
            &tokio_util::sync::CancellationToken::new(),
        );
        assert!(worker.is_none());
    }

    #[test]
    fn linux_selects_xdg_home() {
        assert_eq!(
            xdg_home_for_platform(Some("/xdg/data".to_owned()), true),
            Some("/xdg/data".to_owned())
        );
    }

    #[test]
    fn non_linux_ignores_xdg_home() {
        assert_eq!(
            xdg_home_for_platform(Some("/xdg/data".to_owned()), false),
            None
        );
    }
}
