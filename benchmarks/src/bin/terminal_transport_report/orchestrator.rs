use std::{
    collections::BTreeSet,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};

use super::model::{
    AcceptanceBudgets, BaselineReference, BenchmarkReport, CollectedSample, Compatibility, Finding,
    ProtocolMode, REPORT_SCHEMA_VERSION, RUN_COUNT, SourceIdentity, WorkerSample, WorkloadKind,
    WorkloadManifest,
};

const ARTIFACT_DIRECTORY: &str = ".artifacts/benchmarks";
const CURRENT_REPORT: &str = ".artifacts/benchmarks/current.json";
const BASELINE_REPORT: &str = ".artifacts/benchmarks/baseline.json";
const WORKER_START_TIMEOUT: Duration = Duration::from_secs(30);
const RESOURCE_SAMPLE_INTERVAL: Duration = Duration::from_millis(1);

pub fn run(update: bool) -> Result<()> {
    ensure!(
        cfg!(target_os = "linux"),
        "transport resource reports require Linux /proc"
    );
    let root = workspace_root()?;
    let compatibility = compatibility()?;
    let baseline_path = root.join(BASELINE_REPORT);
    let existing_baseline = load_baseline(&baseline_path, update, &compatibility)?;

    fs::create_dir_all(root.join(ARTIFACT_DIRECTORY))
        .context("creating the benchmark artifact directory")?;
    let samples = collect_samples(&root)?;
    ensure!(
        samples
            .iter()
            .all(|sample| sample.worker.semantic_probe_passed),
        "a transport benchmark semantic probe failed"
    );
    let budgets = AcceptanceBudgets::agreed();
    let findings = build_findings(&samples, &budgets)?;
    let all_budgets_passed = findings.iter().all(|finding| finding.passed);
    let report = BenchmarkReport {
        schema_version: REPORT_SCHEMA_VERSION,
        generated_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .context("system clock predates the Unix epoch")?
            .as_secs(),
        source: source_identity(&root)?,
        compatibility,
        budgets,
        baseline_reference: existing_baseline
            .as_ref()
            .map(|baseline| BaselineReference {
                revision: baseline.source.revision.clone(),
                compatible: true,
            }),
        samples,
        findings,
        all_budgets_passed,
        decision: if all_budgets_passed {
            "retain the Protobuf WebSocket terminal boundary; all agreed diagnostic budgets passed"
                .to_owned()
        } else {
            "retain the Protobuf WebSocket terminal boundary as directed; document exceeded budgets and investigate them without rollback"
                .to_owned()
        },
    };

    write_report_atomic(&root.join(CURRENT_REPORT), &report)?;
    print_report(&report, existing_baseline.as_ref());
    if update {
        write_report_atomic(&baseline_path, &report)?;
        println!("updated compatible local baseline at {BASELINE_REPORT}");
    }
    Ok(())
}

fn workspace_root() -> Result<PathBuf> {
    let current = std::env::current_dir().context("resolving benchmark working directory")?;
    current
        .ancestors()
        .find(|candidate| {
            candidate.join("Cargo.toml").is_file() && candidate.join("benchmarks").is_dir()
        })
        .map(Path::to_path_buf)
        .context("transport benchmark must run inside the Mimux workspace")
}

fn load_baseline(
    path: &Path,
    update: bool,
    compatibility: &Compatibility,
) -> Result<Option<BenchmarkReport>> {
    if !path.is_file() {
        ensure!(
            update,
            "{BASELINE_REPORT} is missing; establish it with `just bench-transport --update`"
        );
        return Ok(None);
    }
    let encoded = fs::read(path).context("reading the local transport benchmark baseline")?;
    let baseline = serde_json::from_slice::<BenchmarkReport>(&encoded)
        .context("decoding the local transport benchmark baseline")?;
    ensure!(
        baseline.schema_version == REPORT_SCHEMA_VERSION,
        "transport benchmark baseline schema {} is incompatible with schema {REPORT_SCHEMA_VERSION}",
        baseline.schema_version
    );
    ensure!(
        baseline.compatibility == *compatibility,
        "transport benchmark baseline is incompatible with this runner or workload"
    );
    Ok(Some(baseline))
}

fn collect_samples(root: &Path) -> Result<Vec<CollectedSample>> {
    let mut samples = Vec::with_capacity(usize::from(RUN_COUNT) * 4);
    let executable = std::env::current_exe().context("resolving benchmark worker executable")?;
    let mut sequence = 0_u32;
    for launch in 1..=RUN_COUNT {
        let modes = if launch % 2 == 0 {
            [ProtocolMode::Protobuf, ProtocolMode::RawBaseline]
        } else {
            [ProtocolMode::RawBaseline, ProtocolMode::Protobuf]
        };
        samples.extend(collect_launch_samples(
            root,
            &executable,
            launch,
            modes,
            &mut sequence,
        )?);
    }
    Ok(samples)
}

fn collect_launch_samples(
    root: &Path,
    executable: &Path,
    launch: u8,
    modes: [ProtocolMode; 2],
    sequence: &mut u32,
) -> Result<Vec<CollectedSample>> {
    let mut samples = Vec::with_capacity(4);
    for workload in [WorkloadKind::Interactive, WorkloadKind::Bulk] {
        for &mode in &modes {
            *sequence = sequence.saturating_add(1);
            println!("measuring launch={launch}/{RUN_COUNT} workload={workload:?} mode={mode:?}");
            samples.push(run_worker(
                root, executable, launch, *sequence, mode, workload,
            )?);
        }
    }
    Ok(samples)
}

fn run_worker(
    root: &Path,
    executable: &Path,
    launch: u8,
    sequence: u32,
    mode: ProtocolMode,
    workload: WorkloadKind,
) -> Result<CollectedSample> {
    let sync_prefix = format!(".worker-{}-{sequence}", std::process::id());
    let ready_path = root
        .join(ARTIFACT_DIRECTORY)
        .join(format!("{sync_prefix}.ready"));
    let done_path = root
        .join(ARTIFACT_DIRECTORY)
        .join(format!("{sync_prefix}.done"));
    remove_signal_if_present(&ready_path)?;
    remove_signal_if_present(&done_path)?;

    let mut child = Command::new(executable)
        .current_dir(root)
        .env("MIMUX_BENCH_WORKER_MODE", mode.as_env())
        .env("MIMUX_BENCH_WORKER_WORKLOAD", workload.as_env())
        .env("MIMUX_BENCH_READY_PATH", &ready_path)
        .env("MIMUX_BENCH_DONE_PATH", &done_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("spawning a transport benchmark worker")?;

    wait_for_signal(&mut child, &ready_path, "ready")?;
    let mut resources = ResourceWindow::start(child.id())?;
    wait_for_done(&mut child, &done_path, &mut resources)?;
    resources.sample()?;
    let status = child
        .wait()
        .context("waiting for transport benchmark worker")?;
    let output = read_child_stdout(&mut child)?;
    remove_signal_if_present(&ready_path)?;
    remove_signal_if_present(&done_path)?;
    ensure_worker_success(status, &output)?;

    let worker = serde_json::from_str::<WorkerSample>(&output)
        .context("decoding transport benchmark worker sample")?;
    ensure!(
        worker.mode == mode && worker.workload == workload,
        "transport benchmark worker returned the wrong case"
    );
    Ok(CollectedSample {
        launch,
        peak_process_tree_rss_bytes: resources.peak_rss_bytes,
        worker,
    })
}

fn wait_for_signal(child: &mut Child, path: &Path, label: &str) -> Result<()> {
    let deadline = Instant::now() + WORKER_START_TIMEOUT;
    loop {
        if path.is_file() {
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .context("checking benchmark worker status")?
        {
            bail!("transport benchmark worker exited {status} before its {label} signal");
        }
        ensure!(
            Instant::now() < deadline,
            "transport benchmark worker did not emit its {label} signal within {WORKER_START_TIMEOUT:?}"
        );
        thread::sleep(RESOURCE_SAMPLE_INTERVAL);
    }
}

fn wait_for_done(child: &mut Child, path: &Path, resources: &mut ResourceWindow) -> Result<()> {
    loop {
        resources.sample()?;
        if path.is_file() {
            return Ok(());
        }
        if let Some(status) = child
            .try_wait()
            .context("checking benchmark worker status")?
        {
            bail!("transport benchmark worker exited {status} before its done signal");
        }
        thread::sleep(RESOURCE_SAMPLE_INTERVAL);
    }
}

fn read_child_stdout(child: &mut Child) -> Result<String> {
    let mut output = String::new();
    child
        .stdout
        .take()
        .context("benchmark worker stdout was not captured")?
        .read_to_string(&mut output)
        .context("reading benchmark worker output")?;
    Ok(output)
}

fn ensure_worker_success(status: ExitStatus, output: &str) -> Result<()> {
    ensure!(
        status.success(),
        "transport benchmark worker failed with {status}; stdout={output:?}"
    );
    ensure!(
        !output.trim().is_empty(),
        "transport benchmark worker returned no sample"
    );
    Ok(())
}

fn remove_signal_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("removing stale benchmark signal {}", path.display())),
    }
}

struct ResourceWindow {
    root_pid: u32,
    peak_rss_bytes: u64,
    page_size: u64,
}

impl ResourceWindow {
    fn start(root_pid: u32) -> Result<Self> {
        let page_size = system_configuration(libc::_SC_PAGESIZE, "page size")?;
        let mut window = Self {
            root_pid,
            peak_rss_bytes: 0,
            page_size,
        };
        let processes = process_tree(root_pid)?;
        window.record(&processes);
        Ok(window)
    }

    fn sample(&mut self) -> Result<()> {
        self.record(&process_tree(self.root_pid)?);
        Ok(())
    }

    fn record(&mut self, processes: &[ProcessSample]) {
        let rss_pages = processes
            .iter()
            .map(|process| process.rss_pages)
            .sum::<u64>();
        self.peak_rss_bytes = self
            .peak_rss_bytes
            .max(rss_pages.saturating_mul(self.page_size));
    }
}

#[derive(Clone, Copy)]
struct ProcessSample {
    pid: u32,
    parent_pid: u32,
    rss_pages: u64,
}

fn process_tree(root_pid: u32) -> Result<Vec<ProcessSample>> {
    let mut processes = Vec::new();
    for entry in fs::read_dir("/proc").context("reading /proc for benchmark resources")? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        if let Some(sample) = parse_process_stat(pid, &stat) {
            processes.push(sample);
        }
    }

    let mut included = BTreeSet::from([root_pid]);
    while include_process_children(&processes, &mut included) {}
    Ok(processes
        .into_iter()
        .filter(|process| included.contains(&process.pid))
        .collect())
}

fn include_process_children(processes: &[ProcessSample], included: &mut BTreeSet<u32>) -> bool {
    let before = included.len();
    for process in processes {
        if included.contains(&process.parent_pid) {
            included.insert(process.pid);
        }
    }
    included.len() != before
}

fn parse_process_stat(pid: u32, stat: &str) -> Option<ProcessSample> {
    let command_end = stat.rfind(')')?;
    let fields = stat
        .get(command_end + 2..)?
        .split_whitespace()
        .collect::<Vec<_>>();
    Some(ProcessSample {
        pid,
        parent_pid: fields.get(1)?.parse().ok()?,
        rss_pages: fields.get(21)?.parse::<u64>().ok()?,
    })
}

fn system_configuration(name: libc::c_int, label: &str) -> Result<u64> {
    // SAFETY: sysconf is read-only and these names return scalar process configuration values.
    let value = unsafe { libc::sysconf(name) };
    ensure!(value > 0, "could not read Linux {label}");
    u64::try_from(value).with_context(|| format!("Linux {label} does not fit u64"))
}

fn build_findings(
    samples: &[CollectedSample],
    budgets: &AcceptanceBudgets,
) -> Result<Vec<Finding>> {
    let raw_interactive = case_samples(
        samples,
        ProtocolMode::RawBaseline,
        WorkloadKind::Interactive,
    );
    let protobuf_interactive =
        case_samples(samples, ProtocolMode::Protobuf, WorkloadKind::Interactive);
    let raw_bulk = case_samples(samples, ProtocolMode::RawBaseline, WorkloadKind::Bulk);
    let protobuf_bulk = case_samples(samples, ProtocolMode::Protobuf, WorkloadKind::Bulk);
    for values in [
        &raw_interactive,
        &protobuf_interactive,
        &raw_bulk,
        &protobuf_bulk,
    ] {
        ensure!(
            values.len() == usize::from(RUN_COUNT),
            "each benchmark case must contain {RUN_COUNT} launches"
        );
    }

    let raw_p95 = latency_p95_ns(&raw_interactive)?;
    let protobuf_p95 = latency_p95_ns(&protobuf_interactive)?;
    let latency_delta = protobuf_p95 - raw_p95;
    let raw_throughput = median_f64(
        raw_bulk
            .iter()
            .map(|sample| throughput_bytes_per_second(sample)),
    )?;
    let protobuf_throughput = median_f64(
        protobuf_bulk
            .iter()
            .map(|sample| throughput_bytes_per_second(sample)),
    )?;
    let throughput_ratio = protobuf_throughput / raw_throughput;

    let mut findings = vec![
        Finding {
            metric: "interactive_p95".to_owned(),
            workload: WorkloadKind::Interactive,
            raw_value: raw_p95,
            protobuf_value: protobuf_p95,
            observed_ratio_or_delta: latency_delta,
            acceptance_limit: format!("delta <= {}", budgets.interactive_p95_extra_ns),
            unit: "nanoseconds".to_owned(),
            passed: latency_delta <= metric_f64(budgets.interactive_p95_extra_ns),
        },
        Finding {
            metric: "throughput".to_owned(),
            workload: WorkloadKind::Bulk,
            raw_value: raw_throughput,
            protobuf_value: protobuf_throughput,
            observed_ratio_or_delta: throughput_ratio,
            acceptance_limit: format!("ratio >= {:.2}", budgets.minimum_throughput_ratio),
            unit: "bytes_per_second".to_owned(),
            passed: throughput_ratio >= budgets.minimum_throughput_ratio,
        },
    ];

    for workload in [WorkloadKind::Interactive, WorkloadKind::Bulk] {
        findings.extend(resource_findings(samples, workload, budgets)?);
    }
    Ok(findings)
}

fn resource_findings(
    samples: &[CollectedSample],
    workload: WorkloadKind,
    budgets: &AcceptanceBudgets,
) -> Result<[Finding; 3]> {
    let raw = case_samples(samples, ProtocolMode::RawBaseline, workload);
    let protobuf = case_samples(samples, ProtocolMode::Protobuf, workload);
    let raw_cpu = metric_f64(median_u64(
        raw.iter().map(|sample| sample.worker.process_cpu_time_ns),
    )?);
    let protobuf_cpu = metric_f64(median_u64(
        protobuf
            .iter()
            .map(|sample| sample.worker.process_cpu_time_ns),
    )?);
    let cpu_ratio = ratio(protobuf_cpu, raw_cpu);

    let raw_rss = metric_f64(median_u64(
        raw.iter().map(|sample| sample.peak_process_tree_rss_bytes),
    )?);
    let protobuf_rss = metric_f64(median_u64(
        protobuf
            .iter()
            .map(|sample| sample.peak_process_tree_rss_bytes),
    )?);
    let rss_delta = (protobuf_rss - raw_rss).max(0.0);
    let rss_limit = (raw_rss * (budgets.maximum_rss_ratio - 1.0))
        .max(metric_f64(budgets.maximum_rss_extra_bytes));

    let raw_allocated_bytes = metric_f64(median_u64(
        raw.iter()
            .map(|sample| sample.worker.allocations.allocated_bytes),
    )?);
    let protobuf_allocated_bytes = metric_f64(median_u64(
        protobuf
            .iter()
            .map(|sample| sample.worker.allocations.allocated_bytes),
    )?);
    let allocation_delta = (protobuf_allocated_bytes - raw_allocated_bytes).max(0.0);
    let directional_payload_bytes = metric_f64(
        median_u64(
            protobuf
                .iter()
                .map(|sample| sample.worker.total_payload_bytes),
        )?
        .saturating_mul(2),
    );
    let envelope_count = median_u64(protobuf.iter().map(|sample| {
        sample
            .worker
            .message_count
            .saturating_add(sample.worker.output_frame_count)
    }))?;
    let metadata_allowance = metric_f64(
        envelope_count.saturating_mul(budgets.non_payload_allocation_allowance_per_envelope_bytes),
    );
    let allocation_limit = directional_payload_bytes
        * budgets.maximum_extra_payload_allocations_per_data_frame
        + metadata_allowance;
    Ok([
        Finding {
            metric: "process_cpu_time".to_owned(),
            workload,
            raw_value: raw_cpu,
            protobuf_value: protobuf_cpu,
            observed_ratio_or_delta: cpu_ratio,
            acceptance_limit: format!("ratio <= {:.2}", budgets.maximum_cpu_ratio),
            unit: "nanoseconds".to_owned(),
            passed: cpu_ratio <= budgets.maximum_cpu_ratio,
        },
        Finding {
            metric: "peak_process_tree_rss".to_owned(),
            workload,
            raw_value: raw_rss,
            protobuf_value: protobuf_rss,
            observed_ratio_or_delta: rss_delta,
            acceptance_limit: format!("delta <= {rss_limit:.0}"),
            unit: "bytes".to_owned(),
            passed: rss_delta <= rss_limit,
        },
        Finding {
            metric: "allocated_bytes_above_raw".to_owned(),
            workload,
            raw_value: raw_allocated_bytes,
            protobuf_value: protobuf_allocated_bytes,
            observed_ratio_or_delta: allocation_delta,
            acceptance_limit: format!(
                "delta <= {allocation_limit:.0} (one payload allocation per directional data frame plus {} metadata bytes per envelope)",
                budgets.non_payload_allocation_allowance_per_envelope_bytes
            ),
            unit: "allocated_bytes".to_owned(),
            passed: allocation_delta <= allocation_limit,
        },
    ])
}

fn case_samples(
    samples: &[CollectedSample],
    mode: ProtocolMode,
    workload: WorkloadKind,
) -> Vec<&CollectedSample> {
    samples
        .iter()
        .filter(|sample| sample.worker.mode == mode && sample.worker.workload == workload)
        .collect()
}

fn latency_p95_ns(samples: &[&CollectedSample]) -> Result<f64> {
    let mut values = samples
        .iter()
        .flat_map(|sample| sample.worker.latency_samples_ns.iter().copied())
        .collect::<Vec<_>>();
    ensure!(
        !values.is_empty(),
        "interactive workload returned no latency samples"
    );
    values.sort_unstable();
    let rank = values.len().saturating_mul(95).div_ceil(100);
    Ok(metric_f64(values[rank.saturating_sub(1)]))
}

fn throughput_bytes_per_second(sample: &CollectedSample) -> f64 {
    let seconds = metric_f64(sample.worker.wall_time_ns) / 1_000_000_000.0;
    metric_f64(sample.worker.total_payload_bytes) / seconds
}

#[allow(
    clippy::cast_precision_loss,
    reason = "human-readable benchmark ratios intentionally use approximate floating-point metrics"
)]
fn metric_f64(value: u64) -> f64 {
    value as f64
}

fn median_u64(values: impl Iterator<Item = u64>) -> Result<u64> {
    let mut values = values.collect::<Vec<_>>();
    ensure!(
        !values.is_empty(),
        "cannot summarize an empty integer series"
    );
    values.sort_unstable();
    Ok(values[values.len() / 2])
}

fn median_f64(values: impl Iterator<Item = f64>) -> Result<f64> {
    let mut values = values.collect::<Vec<_>>();
    ensure!(
        !values.is_empty(),
        "cannot summarize an empty floating-point series"
    );
    ensure!(
        values.iter().all(|value| value.is_finite()),
        "benchmark series contains a non-finite value"
    );
    values.sort_by(f64::total_cmp);
    Ok(values[values.len() / 2])
}

fn ratio(numerator: f64, denominator: f64) -> f64 {
    if denominator == 0.0 {
        if numerator == 0.0 { 1.0 } else { f64::INFINITY }
    } else {
        numerator / denominator
    }
}

fn compatibility() -> Result<Compatibility> {
    let rustc = command_output("rustc", &["-Vv"])?;
    let target_triple = rustc
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .context("rustc -Vv did not report its host target")?
        .to_owned();
    let cpu_model = fs::read_to_string("/proc/cpuinfo")
        .context("reading Linux CPU identity")?
        .lines()
        .find_map(|line| line.strip_prefix("model name\t: "))
        .unwrap_or("unknown CPU")
        .to_owned();
    Ok(Compatibility {
        target_triple,
        target_arch: std::env::consts::ARCH.to_owned(),
        target_os: std::env::consts::OS.to_owned(),
        kernel_release: command_output("uname", &["-r"])?,
        cpu_model,
        rustc,
        cargo: command_output("cargo", &["-Vv"])?,
        build_profile: "release".to_owned(),
        workload: WorkloadManifest::fixed(),
    })
}

fn source_identity(root: &Path) -> Result<SourceIdentity> {
    let revision = command_output_in(root, "git", &["rev-parse", "HEAD"])?;
    let status = command_output_in(root, "git", &["status", "--porcelain=v1"])?;
    Ok(SourceIdentity {
        revision,
        worktree_dirty: !status.is_empty(),
    })
}

fn command_output(program: &str, arguments: &[&str]) -> Result<String> {
    command_output_in(Path::new("."), program, arguments)
}

fn command_output_in(directory: &Path, program: &str, arguments: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .output()
        .with_context(|| format!("running {program}"))?;
    ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    String::from_utf8(output.stdout)
        .context("command output was not UTF-8")
        .map(|value| value.trim().to_owned())
}

fn write_report_atomic(path: &Path, report: &BenchmarkReport) -> Result<()> {
    let encoded =
        serde_json::to_vec_pretty(report).context("encoding transport benchmark report")?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, encoded)
        .with_context(|| format!("writing temporary report {}", temporary.display()))?;
    fs::rename(&temporary, path)
        .with_context(|| format!("atomically replacing report {}", path.display()))
}

fn print_report(report: &BenchmarkReport, baseline: Option<&BenchmarkReport>) {
    println!("transport comparison source={}", report.source.revision);
    for finding in &report.findings {
        println!(
            "finding metric={} workload={:?} raw={:.3} protobuf={:.3} observed={:.3} limit={} passed={}",
            finding.metric,
            finding.workload,
            finding.raw_value,
            finding.protobuf_value,
            finding.observed_ratio_or_delta,
            finding.acceptance_limit,
            finding.passed,
        );
    }
    if let Some(baseline) = baseline {
        println!(
            "compatible baseline source={} current_budget_passed={} baseline_budget_passed={}",
            baseline.source.revision, report.all_budgets_passed, baseline.all_budgets_passed
        );
    }
    println!("decision={}", report.decision);
    println!("current_report={CURRENT_REPORT}");
}
