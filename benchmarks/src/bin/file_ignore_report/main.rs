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
    custom_report::{
        ReportCompatibility, duration_ns, generated_unix_seconds, parse_update_flag,
        source_identity, workspace_root, write_json_atomic,
    },
    linux_process::ProcessTree,
};
use mimux_wire::pb::{
    CreateProjectRequest, ListDirectoryRequest, ListDirectoryResponse, ProjectDirectory,
    ProjectFileIgnoreMode, file_service_client::FileServiceClient, list_directory_request,
    project_service_client::ProjectServiceClient,
};
use report::{BASELINE_REPORT, BenchmarkReport, CURRENT_REPORT, LaunchSample, WorkloadSample};
use tempfile::TempDir;
use tonic::transport::Endpoint;
use workload::{BenchmarkFixture, CACHED_REQUEST_COUNT, RUN_COUNT, WorkloadManifest};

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
    ensure!(
        cfg!(target_os = "linux"),
        "file-ignore resource reports require Linux /proc"
    );
    let update = parse_update_flag("just bench-files [--update]")?;
    let workspace_root = workspace_root()?;
    let compatibility = ReportCompatibility::release(WorkloadManifest::fixed())?;
    let baseline_path = workspace_root.join(BASELINE_REPORT);
    let baseline = report::load_baseline(&baseline_path, update, &compatibility)?;
    let fixture = BenchmarkFixture::create()?;
    let server_executable = server_executable()?;

    let mut samples = Vec::with_capacity(usize::from(RUN_COUNT));
    for launch in 1..=RUN_COUNT {
        println!("measuring launch={launch}/{RUN_COUNT}");
        samples.push(collect_launch(launch, &server_executable, fixture.path()).await?);
    }

    let report = BenchmarkReport::build(
        generated_unix_seconds()?,
        source_identity(&workspace_root)?,
        compatibility,
        samples,
        baseline.as_ref(),
    )?;
    report::create_artifact_directory(&workspace_root)?;
    write_json_atomic(
        &workspace_root.join(CURRENT_REPORT),
        &report,
        "file-ignore benchmark report",
    )?;
    report::print(&report, baseline.as_ref());
    if update {
        ensure!(
            report.all_budgets_passed(),
            "file-ignore benchmark budgets failed; the baseline was not replaced"
        );
        write_json_atomic(&baseline_path, &report, "file-ignore benchmark report")?;
        println!("updated compatible local baseline at {BASELINE_REPORT}");
    }
    Ok(())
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
        let child = Command::new(executable)
            .args([
                "--hermetic",
                "--interface",
                "127.0.0.1",
                "--port",
                &port.to_string(),
            ])
            .env("HOME", home_directory.path())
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
            let error = match endpoint.clone().connect().await {
                Ok(channel) => {
                    let credential = mimux_infra::connections::read_host_credential(
                        &self
                            .state_directory
                            .path()
                            .join(".run/dev-state/data/mimux"),
                    )?;
                    let authorization =
                        BenchmarkAuthorization(format!("Bearer {}", credential.expose()).parse()?);
                    return Ok(Channel::new(channel, authorization));
                }
                Err(error) => error,
            };
            self.ensure_running()?;
            ensure!(
                Instant::now() < deadline,
                "benchmark server did not accept connections within {SERVER_START_TIMEOUT:?}: {error}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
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
    launch: u8,
    server_executable: &Path,
    fixture_root: &Path,
) -> Result<LaunchSample> {
    let mut server = ServerProcess::spawn(server_executable)?;
    let channel = server.connect().await?;
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            profile_id: None,
            terminal_layout: None,
            upload_directory: None,
            project_id: "BNCH".to_owned(),
            display_name: "File ignore benchmark".to_owned(),
            directory: fixture_root.to_string_lossy().into_owned(),
            mux_session_name: "file-ignore-benchmark".to_owned(),
            color: None,
            viewable_extensions: Vec::new(),
            file_ignore_mode: ProjectFileIgnoreMode::GitIgnore.into(),
            push_notifications: None,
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
    let (cold, cold_response) = measure_listings(&mut client, &request, 1, server.pid()).await?;
    let cold_semantics = workload::inspect_response(&cold_response)?;
    let (cached, cached_response) =
        measure_listings(&mut client, &request, CACHED_REQUEST_COUNT, server.pid()).await?;
    let cached_semantics = workload::inspect_response(&cached_response)?;
    ensure!(
        cached_semantics == cold_semantics,
        "cold and cached directory listings returned different entries"
    );

    Ok(LaunchSample {
        launch,
        cold,
        cached,
        semantics: cold_semantics,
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
            process_tree_rss_bytes_before: resource_sample.rss_bytes_before,
            peak_process_tree_rss_bytes: resource_sample.peak_rss_bytes,
            process_tree_rss_bytes_after: resource_sample.rss_bytes_after,
        },
        last_response.context("benchmark produced no directory response")?,
    ))
}

struct ResourceMeasurement {
    process_tree: ProcessTree,
    cpu_time_ns_before: u64,
    rss_bytes_before: u64,
    monitor: ResourceMonitor,
}

impl ResourceMeasurement {
    fn start(server_pid: u32) -> Result<Self> {
        let process_tree = ProcessTree::new(server_pid)?;
        let rss_bytes_before = process_tree.rss_bytes()?;
        Ok(Self {
            process_tree,
            cpu_time_ns_before: process_tree.cpu_time_ns()?,
            rss_bytes_before,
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
            rss_bytes_before: self.rss_bytes_before,
            peak_rss_bytes,
            rss_bytes_after,
        })
    }
}

struct ResourceSample {
    cpu_time_ns: u64,
    rss_bytes_before: u64,
    peak_rss_bytes: u64,
    rss_bytes_after: u64,
}

struct ResourceMonitor {
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<Result<u64>>,
}

impl ResourceMonitor {
    fn start(process_tree: ProcessTree, initial_rss_bytes: u64) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let monitor_stop = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            monitor_process_tree_rss(process_tree, initial_rss_bytes, &monitor_stop)
        });
        Self { stop, thread }
    }

    fn finish(self) -> Result<u64> {
        self.stop.store(true, Ordering::Release);
        self.thread
            .join()
            .map_err(|_| anyhow::anyhow!("resource monitor thread panicked"))?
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
        .join("mimux-server");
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
