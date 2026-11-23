//! Release-server project Git-ignore benchmark with cold-cache and cached workloads.

mod report;
mod workload;

use std::{
    fs::{self, File},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::{
    custom_report, linux_process::ProcessTree, progress::Step, report_options::ReportOptions,
    statistics::duration_ns,
};
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ViewableFileExtensions,
};
use mimux_wire::pb::{
    CreateProjectRequest, ListDirectoryRequest, ListDirectoryResponse, ProjectDirectory,
    file_service_client::FileServiceClient, list_directory_request,
    project_service_client::ProjectServiceClient,
};
use report::{FileIgnoreReport, LaunchSample, WorkloadSample};
use tempfile::TempDir;
use tonic::transport::Endpoint;
use workload::{BenchmarkFixture, CACHED_REQUEST_COUNT};

const SERVER_START_TIMEOUT: Duration = Duration::from_secs(30);
const RESOURCE_SAMPLE_INTERVAL: Duration = Duration::from_millis(1);

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("file-ignore benchmark failed: {error:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-files");
    ensure!(
        cfg!(target_os = "linux"),
        "file-ignore resource reports require Linux /proc"
    );
    let report = FileIgnoreReport {
        server_executable: server_executable()?,
        fixture: BenchmarkFixture::create()?,
    };
    custom_report::run(&options, &[report]).await
}

struct ServerProcess {
    child: Child,
    port: u16,
    log_path: PathBuf,
    state_directory: TempDir,
    _home_directory: TempDir,
}

impl ServerProcess {
    fn spawn(executable: &Path) -> Result<Self> {
        let state_directory = tempfile::tempdir().context("creating isolated server state")?;
        let home_directory = tempfile::tempdir().context("creating isolated server home")?;
        let port = reserve_loopback_port()?;
        let log_path = state_directory.path().join("server.log");
        let log = File::create(&log_path).context("creating the benchmark server log")?;
        // A hermetic server reads this machine's name only from `MIMUX_CONFIG`.
        let config_path = state_directory.path().join("config.toml");
        std::fs::write(&config_path, "[remote]\nname = \"benchmark-host\"\n")
            .context("writing the benchmark server's configuration")?;
        let child = Command::new(executable)
            .args([
                "--hermetic",
                "--interface",
                "127.0.0.1",
                "--port",
                &port.to_string(),
            ])
            .env("HOME", home_directory.path())
            .env("MIMUX_CONFIG", config_path)
            .env(
                "MIMUX_RUNTIME_DIR",
                state_directory.path().join("mimux-runtime"),
            )
            .current_dir(state_directory.path())
            .stdout(Stdio::from(
                log.try_clone().context("cloning the server log handle")?,
            ))
            .stderr(Stdio::from(log))
            .spawn()
            .context("spawning the release server")?;
        Ok(Self {
            child,
            port,
            log_path,
            state_directory,
            _home_directory: home_directory,
        })
    }

    async fn connect(&mut self) -> Result<Channel> {
        let endpoint = Endpoint::from_shared(format!("http://127.0.0.1:{}", self.port))?
            .connect_timeout(Duration::from_millis(100));
        let deadline = Instant::now() + SERVER_START_TIMEOUT;
        loop {
            let error = match self.try_connect(&endpoint).await {
                Ok(channel) => return Ok(channel),
                Err(error) => error,
            };
            self.ensure_running()?;
            ensure!(
                Instant::now() < deadline,
                "benchmark server did not become ready within {SERVER_START_TIMEOUT:?}: {error:#}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Connects and authorizes; the server may accept connections before writing its credential.
    async fn try_connect(&self, endpoint: &Endpoint) -> Result<Channel> {
        let channel = endpoint.clone().connect().await?;
        let credential = mimux_infra::connections::read_host_credential(
            &self
                .state_directory
                .path()
                .join(".run/dev-state/data/mimux"),
        )?;
        let authorization =
            BenchmarkAuthorization(format!("Bearer {}", credential.expose()).parse()?);
        Ok(Channel::new(channel, authorization))
    }

    fn ensure_running(&mut self) -> Result<()> {
        let Some(status) = self
            .child
            .try_wait()
            .context("checking the benchmark server process")?
        else {
            return Ok(());
        };
        let log = fs::read_to_string(&self.log_path).unwrap_or_default();
        bail!("benchmark server exited {status}: {log}")
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn reserve_loopback_port() -> Result<u16> {
    let listener =
        TcpListener::bind(("127.0.0.1", 0)).context("reserving a benchmark loopback port")?;
    listener
        .local_addr()
        .context("reading the benchmark loopback address")
        .map(|address| address.port())
}

async fn collect_launch(
    step: &mut Step<'_>,
    launch: usize,
    server_executable: &Path,
    fixture_root: &Path,
) -> Result<LaunchSample> {
    step.phase("starting server");
    let mut server = ServerProcess::spawn(server_executable)?;
    let channel = server.connect().await?;
    let project = NewProject {
        viewable_extensions: ViewableFileExtensions::try_new(Vec::<String>::new())?,
        ..NewProject::new(
            ProjectId::try_new("BNCH".to_owned())?,
            ProjectName::try_new("File ignore benchmark".to_owned())?,
            ProjectPath::try_new(fixture_root.to_path_buf())?,
            ProjectMuxSessionName::try_new("file-ignore-benchmark".to_owned())?,
        )
    };
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            project: Some((&project).into()),
            profile_id: None,
        })
        .await
        .context("creating the benchmark project")?;

    let request = ListDirectoryRequest {
        show_hidden_files: true,
        target: Some(list_directory_request::Target::Project(ProjectDirectory {
            project_id: "BNCH".to_owned(),
            path: fixture_root.to_string_lossy().into_owned(),
        })),
        ..Default::default()
    };
    let mut client = FileServiceClient::new(channel);
    step.phase("cold listing");
    let (cold, cold_response) = measure_listings(&mut client, &request, 1, server.pid()).await?;
    workload::ensure_expected_listing(&cold_response)?;
    step.phase(format!("{CACHED_REQUEST_COUNT} cached listings"));
    let (cached, cached_response) =
        measure_listings(&mut client, &request, CACHED_REQUEST_COUNT, server.pid()).await?;
    workload::ensure_expected_listing(&cached_response)?;

    Ok(LaunchSample {
        launch,
        cold,
        cached,
    })
}

async fn measure_listings(
    client: &mut FileServiceClient<Channel>,
    request: &ListDirectoryRequest,
    request_count: u64,
    server_pid: u32,
) -> Result<(WorkloadSample, ListDirectoryResponse)> {
    ensure!(
        request_count > 0,
        "benchmark request count must be positive"
    );
    let resources = ResourceMeasurement::start(server_pid)?;
    let sample_capacity = usize::try_from(request_count)
        .context("benchmark request count does not fit into memory")?;
    let mut latency_samples_ns = Vec::with_capacity(sample_capacity);
    let mut last_response = None;
    let workload_started = Instant::now();
    for _ in 0..request_count {
        let request_started = Instant::now();
        let response = client
            .list_directory(request.clone())
            .await
            .context("listing the benchmark project directory")?
            .into_inner();
        latency_samples_ns.push(duration_ns(request_started.elapsed()));
        last_response = Some(response);
    }
    let wall_time_ns = duration_ns(workload_started.elapsed());
    let resource_sample = resources.finish()?;
    Ok((
        WorkloadSample {
            request_count,
            wall_time_ns,
            latency_samples_ns,
            server_cpu_time_ns: resource_sample.cpu_time_ns,
            peak_process_tree_rss_bytes: resource_sample.peak_rss_bytes,
            process_tree_rss_bytes_after: resource_sample.rss_bytes_after,
        },
        last_response.context("benchmark produced no directory response")?,
    ))
}

struct ResourceMeasurement {
    process_tree: ProcessTree,
    cpu_time_ns_before: u64,
    monitor: ResourceMonitor,
}

impl ResourceMeasurement {
    fn start(server_pid: u32) -> Result<Self> {
        let process_tree = ProcessTree::new(server_pid)?;
        let rss_bytes_before = process_tree.rss_bytes()?;
        Ok(Self {
            process_tree,
            cpu_time_ns_before: process_tree.cpu_time_ns()?,
            monitor: ResourceMonitor::start(process_tree, rss_bytes_before),
        })
    }

    fn finish(self) -> Result<ResourceSample> {
        let cpu_time_ns_after = self.process_tree.cpu_time_ns()?;
        let rss_bytes_after = self.process_tree.rss_bytes()?;
        let peak_rss_bytes = self
            .monitor
            .finish()?
            .max(self.process_tree.high_water_rss_bytes()?);
        Ok(ResourceSample {
            cpu_time_ns: cpu_time_ns_after.saturating_sub(self.cpu_time_ns_before),
            peak_rss_bytes,
            rss_bytes_after,
        })
    }
}

struct ResourceSample {
    cpu_time_ns: u64,
    peak_rss_bytes: u64,
    rss_bytes_after: u64,
}

struct ResourceMonitor {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<Result<u64>>>,
}

impl ResourceMonitor {
    fn start(process_tree: ProcessTree, initial_rss_bytes: u64) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let monitor_stop = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            monitor_process_tree_rss(process_tree, initial_rss_bytes, &monitor_stop)
        });
        Self {
            stop,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Result<u64> {
        self.stop.store(true, Ordering::Release);
        self.thread
            .take()
            .context("resource monitor thread was already joined")?
            .join()
            .map_err(|_| anyhow::anyhow!("resource monitor thread panicked"))?
    }
}

impl Drop for ResourceMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn monitor_process_tree_rss(
    process_tree: ProcessTree,
    initial_rss_bytes: u64,
    stop: &AtomicBool,
) -> Result<u64> {
    let mut peak_rss_bytes = initial_rss_bytes;
    loop {
        peak_rss_bytes = peak_rss_bytes.max(process_tree.rss_bytes()?);
        if stop.load(Ordering::Acquire) {
            return Ok(peak_rss_bytes);
        }
        thread::sleep(RESOURCE_SAMPLE_INTERVAL);
    }
}

fn server_executable() -> Result<PathBuf> {
    let current = std::env::current_exe().context("resolving benchmark executable")?;
    let executable = current
        .parent()
        .context("benchmark executable has no parent directory")?
        .join("mimux-dev");
    ensure!(
        executable.is_file(),
        "release server is missing at {}; run `just bench-files`",
        executable.display()
    );
    Ok(executable)
}

#[derive(Clone)]
struct BenchmarkAuthorization(tonic::metadata::MetadataValue<tonic::metadata::Ascii>);

impl tonic::service::Interceptor for BenchmarkAuthorization {
    fn call(
        &mut self,
        mut request: tonic::Request<()>,
    ) -> Result<tonic::Request<()>, tonic::Status> {
        request
            .metadata_mut()
            .insert("authorization", self.0.clone());
        Ok(request)
    }
}

type Channel = tonic::service::interceptor::InterceptedService<
    tonic::transport::Channel,
    BenchmarkAuthorization,
>;

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn dropping_resource_monitor_stops_and_joins_its_sampler() -> Result<()> {
        let process_tree = ProcessTree::new(std::process::id())?;
        let monitor = ResourceMonitor::start(process_tree, process_tree.rss_bytes()?);
        let stop = Arc::clone(&monitor.stop);

        drop(monitor);

        assert!(stop.load(Ordering::Acquire));
        assert_eq!(Arc::strong_count(&stop), 1);
        Ok(())
    }
}
