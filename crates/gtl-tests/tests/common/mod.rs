use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};

/// The project catalogue the test process's module reads, which stands in for core's.
static CATALOGUE: OnceLock<Arc<gtl_server::InMemoryProjectCatalogue>> = OnceLock::new();

fn catalogue() -> &'static Arc<gtl_server::InMemoryProjectCatalogue> {
    CATALOGUE.get_or_init(Arc::default)
}

/// Sets the box's default project scope, as activating a mimux profile with `ids` would; `None`
/// leaves no profile active.
pub fn set_default_scope(ids: Option<&[&str]>) -> Result<()> {
    let scope = ids
        .map(|ids| {
            gtl_models::projects::scope::ProjectScope::try_new(
                ids.iter()
                    .map(|id| gtl_models::projects::catalogue::ProjectId::try_new(*id))
                    .collect::<Result<_, _>>()?,
            )
            .map_err(anyhow::Error::from)
        })
        .transpose()?;
    catalogue().set_default_scope(scope);
    Ok(())
}

/// Sets whether `project push --all` leaves the project `id` out, through `gtl project settings`.
pub fn set_excluded_from_push_all(id: &str, excluded: bool) -> Result<()> {
    let membership = if excluded { "exclude" } else { "include" };
    let output = std::process::Command::new(cli_binary())
        .args(["project", "settings", id, "--push-all", membership])
        .env("NO_COLOR", "1")
        .output()
        .context("run gtl project settings")?;
    if !output.status.success() {
        bail!(
            "gtl project settings failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

pub fn cli_binary() -> std::ffi::OsString {
    std::env::var_os("GTL_CLI_TEST_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_gtl-tests-git-tools").into())
}

pub struct ServerHarness {
    _data_root: tempfile::TempDir,
}

impl ServerHarness {
    pub fn start(settings_path: Option<&Path>, project_repository: Option<&Path>) -> Result<Self> {
        let data_root = tempfile::tempdir().context("create the git module's data root")?;
        // Without a fixture, settings live in an absent file beside the data so neither the
        // server nor the CLI reads this machine's configuration.
        let isolated_settings = data_root.path().join("config.toml");
        let settings_path = settings_path.unwrap_or(&isolated_settings);
        // Each integration-test file is a separate process with one server test, so these
        // process-wide variables are established before either the server thread or CLI child.
        unsafe {
            std::env::set_var("GIT_TOOLS_DATA_DIR", data_root.path());
            std::env::set_var("MIMUX_RUNTIME_DIR", data_root.path().join("runtime"));
            std::env::set_var(
                "MIMUX_PORT",
                mimux_local_transport::ConfiguredServerPort::DEFAULT.to_string(),
            );
            std::env::set_var("GIT_TOOLS_CONFIG", settings_path);
        }
        let (failure_tx, failure_rx) = std::sync::mpsc::sync_channel(1);
        let server_data_root = data_root.path().to_path_buf();
        let server_settings = settings_path.to_path_buf();
        std::thread::spawn(move || {
            report_server_failure(&failure_tx, &server_data_root, &server_settings);
        });

        wait_for_server_endpoint(data_root.path(), &failure_rx)?;
        if let Some(repository) = project_repository {
            register_project("RP", "repo", repository)?;
        }
        Ok(Self {
            _data_root: data_root,
        })
    }
}

fn report_server_failure(
    failure: &std::sync::mpsc::SyncSender<String>,
    data_root: &Path,
    settings_path: &Path,
) {
    if let Err(error) = run_server(data_root, settings_path) {
        drop(failure.send(error.to_string()));
    }
}

/// Serves the git module as mimux-server does, until the test process exits.
fn run_server(data_root: &Path, settings_path: &Path) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("build git module test runtime")?;
    runtime.block_on(async {
        let _server = gtl_server::ServerHarness::start_with_catalogue(
            data_root,
            Some(settings_path.to_path_buf()),
            gtl_server::GitPeers::default(),
            catalogue().clone(),
        )
        .await
        .context("start the git module for a CLI integration test")?;
        std::future::pending::<()>().await;
        Ok(())
    })
}

fn wait_for_server_endpoint(
    data_root: &Path,
    failure: &std::sync::mpsc::Receiver<String>,
) -> Result<()> {
    let endpoint = mimux_local_transport::LocalEndpoint::from_runtime_directory(
        data_root.join("runtime"),
        mimux_local_transport::ConfiguredServerPort::DEFAULT,
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("build server readiness runtime")?;
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(15) {
        check_server_failure(failure)?;
        if runtime
            .block_on(gtl_client::GtlClient::connect(&endpoint))
            .is_ok()
        {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("the git module did not become ready within 15 seconds")
}

fn check_server_failure(failure: &std::sync::mpsc::Receiver<String>) -> Result<()> {
    match failure.try_recv() {
        Ok(error) => bail!(error),
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            bail!("the git module's test thread exited before publishing its endpoint");
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => Ok(()),
    }
}

pub fn register_project(id: &str, title: &str, repository: &Path) -> Result<()> {
    use gtl_wire::v1;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = gtl_client::GtlClient::connect_local().await?;
        client
            .create_project(v1::CreateProjectRequest {
                project_id: id.into(),
                project: Some(v1::ProjectCreation {
                    title: title.into(),
                    source: Some(v1::ProjectSource {
                        source: Some(v1::project_source::Source::Directory(v1::DirectorySource {
                            path: repository.to_string_lossy().into_owned(),
                        })),
                    }),
                    git_remote: None,
                    color: None,
                    groups: Vec::new(),
                    include_in_full_export: None,
                }),
            })
            .await?;
        Ok(())
    })
}
