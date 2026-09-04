use std::{fs, path::Path};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    custom_report::{ReportCompatibility, SourceIdentity, read_json},
    statistics::{median_u64, percentile_u64},
};
use serde::{Deserialize, Serialize};

use super::workload::{RUN_COUNT, SemanticObservation, WorkloadManifest};

const REPORT_SCHEMA_VERSION: u32 = 2;
pub(super) const ARTIFACT_DIRECTORY: &str = ".artifacts/benchmarks/file-ignore";
pub(super) const CURRENT_REPORT: &str = ".artifacts/benchmarks/file-ignore/current.json";
pub(super) const BASELINE_REPORT: &str = ".artifacts/benchmarks/file-ignore/baseline.json";

pub(super) type FileIgnoreCompatibility = ReportCompatibility<WorkloadManifest>;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct AcceptanceBudgets {
    cold_wall_time_ns_max: u64,
    cached_p95_extra_ns_max: u64,
    cached_cpu_ratio_percent_max: u64,
    peak_rss_ratio_percent_max: u64,
    peak_rss_extra_bytes_max: u64,
}

impl AcceptanceBudgets {
    const fn fixed() -> Self {
        Self {
            cold_wall_time_ns_max: 100_000_000,
            cached_p95_extra_ns_max: 250_000,
            cached_cpu_ratio_percent_max: 125,
            peak_rss_ratio_percent_max: 110,
            peak_rss_extra_bytes_max: 8 * 1_024 * 1_024,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct WorkloadSample {
    pub(super) request_count: u64,
    pub(super) wall_time_ns: u64,
    pub(super) latency_samples_ns: Vec<u64>,
    pub(super) server_cpu_time_ns: u64,
    pub(super) process_tree_rss_bytes_before: u64,
    pub(super) peak_process_tree_rss_bytes: u64,
    pub(super) process_tree_rss_bytes_after: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct LaunchSample {
    pub(super) launch: u8,
    pub(super) cold: WorkloadSample,
    pub(super) cached: WorkloadSample,
    pub(super) semantics: SemanticObservation,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct AggregateMetrics {
    cold_wall_time_ns_median: u64,
    cold_wall_time_ns_max: u64,
    cached_wall_time_ns_per_request_median: u64,
    cached_latency_ns_p50: u64,
    cached_latency_ns_p95: u64,
    cached_latency_ns_p99: u64,
    cached_server_cpu_time_ns_per_request_median: u64,
    peak_process_tree_rss_bytes_median: u64,
    retained_process_tree_rss_bytes_median: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Finding {
    metric: String,
    baseline_value: Option<u64>,
    current_value: u64,
    observed_value: u64,
    acceptance_limit: String,
    unit: String,
    passed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct BaselineReference {
    revision: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct BenchmarkReport {
    schema_version: u32,
    generated_unix_seconds: u64,
    source: SourceIdentity,
    compatibility: FileIgnoreCompatibility,
    budgets: AcceptanceBudgets,
    baseline_reference: Option<BaselineReference>,
    samples: Vec<LaunchSample>,
    aggregate: AggregateMetrics,
    findings: Vec<Finding>,
    all_budgets_passed: bool,
    decision: String,
}

impl BenchmarkReport {
    pub(super) fn build(
        generated_unix_seconds: u64,
        source: SourceIdentity,
        compatibility: FileIgnoreCompatibility,
        samples: Vec<LaunchSample>,
        baseline: Option<&Self>,
    ) -> Result<Self> {
        let aggregate = aggregate(&samples)?;
        let budgets = AcceptanceBudgets::fixed();
        let findings = build_findings(&aggregate, baseline, &budgets);
        let all_budgets_passed = findings.iter().all(|finding| finding.passed);
        Ok(Self {
            schema_version: REPORT_SCHEMA_VERSION,
            generated_unix_seconds,
            source,
            compatibility,
            budgets,
            baseline_reference: baseline.map(|report| BaselineReference {
                revision: report.source.revision().to_owned(),
            }),
            samples,
            aggregate,
            findings,
            all_budgets_passed,
            decision: decision(baseline.is_some(), all_budgets_passed),
        })
    }

    pub(super) const fn all_budgets_passed(&self) -> bool {
        self.all_budgets_passed
    }
}

fn aggregate(samples: &[LaunchSample]) -> Result<AggregateMetrics> {
    ensure!(
        samples.len() == usize::from(RUN_COUNT),
        "benchmark must contain {RUN_COUNT} launches"
    );
    let semantics = &samples[0].semantics;
    ensure!(
        samples.iter().all(|sample| sample.semantics == *semantics),
        "benchmark launches returned different directory listings"
    );
    let cached_latencies = samples
        .iter()
        .flat_map(|sample| sample.cached.latency_samples_ns.iter().copied())
        .collect::<Vec<_>>();
    let cold_wall_time_ns_max = samples
        .iter()
        .map(|sample| sample.cold.wall_time_ns)
        .max()
        .context("benchmark returned no cold samples")?;
    Ok(AggregateMetrics {
        cold_wall_time_ns_median: median_u64(
            samples.iter().map(|sample| sample.cold.wall_time_ns),
        )?,
        cold_wall_time_ns_max,
        cached_wall_time_ns_per_request_median: median_u64(
            samples
                .iter()
                .map(|sample| sample.cached.wall_time_ns / sample.cached.request_count),
        )?,
        cached_latency_ns_p50: percentile_u64(&cached_latencies, 50)?,
        cached_latency_ns_p95: percentile_u64(&cached_latencies, 95)?,
        cached_latency_ns_p99: percentile_u64(&cached_latencies, 99)?,
        cached_server_cpu_time_ns_per_request_median: median_u64(
            samples
                .iter()
                .map(|sample| sample.cached.server_cpu_time_ns / sample.cached.request_count),
        )?,
        peak_process_tree_rss_bytes_median: median_u64(samples.iter().map(|sample| {
            sample
                .cold
                .peak_process_tree_rss_bytes
                .max(sample.cached.peak_process_tree_rss_bytes)
        }))?,
        retained_process_tree_rss_bytes_median: median_u64(
            samples
                .iter()
                .map(|sample| sample.cached.process_tree_rss_bytes_after),
        )?,
    })
}

fn build_findings(
    current: &AggregateMetrics,
    baseline: Option<&BenchmarkReport>,
    budgets: &AcceptanceBudgets,
) -> Vec<Finding> {
    let baseline_metrics = baseline.map(|report| report.aggregate);
    let mut findings = vec![Finding {
        metric: "cold_wall_time".to_owned(),
        baseline_value: baseline_metrics.map(|metrics| metrics.cold_wall_time_ns_max),
        current_value: current.cold_wall_time_ns_max,
        observed_value: current.cold_wall_time_ns_max,
        acceptance_limit: format!("value <= {}", budgets.cold_wall_time_ns_max),
        unit: "nanoseconds".to_owned(),
        passed: current.cold_wall_time_ns_max <= budgets.cold_wall_time_ns_max,
    }];
    let Some(baseline) = baseline_metrics else {
        return findings;
    };

    let cached_p95_delta = current
        .cached_latency_ns_p95
        .saturating_sub(baseline.cached_latency_ns_p95);
    findings.push(Finding {
        metric: "cached_latency_p95".to_owned(),
        baseline_value: Some(baseline.cached_latency_ns_p95),
        current_value: current.cached_latency_ns_p95,
        observed_value: cached_p95_delta,
        acceptance_limit: format!("delta <= {}", budgets.cached_p95_extra_ns_max),
        unit: "nanoseconds".to_owned(),
        passed: cached_p95_delta <= budgets.cached_p95_extra_ns_max,
    });

    let cpu_limit = percentage_limit(
        baseline.cached_server_cpu_time_ns_per_request_median,
        budgets.cached_cpu_ratio_percent_max,
    );
    findings.push(Finding {
        metric: "cached_server_cpu_time_per_request".to_owned(),
        baseline_value: Some(baseline.cached_server_cpu_time_ns_per_request_median),
        current_value: current.cached_server_cpu_time_ns_per_request_median,
        observed_value: current.cached_server_cpu_time_ns_per_request_median,
        acceptance_limit: format!(
            "value <= {cpu_limit} ({}% of baseline)",
            budgets.cached_cpu_ratio_percent_max
        ),
        unit: "nanoseconds".to_owned(),
        passed: current.cached_server_cpu_time_ns_per_request_median <= cpu_limit,
    });

    let rss_ratio_limit = percentage_limit(
        baseline.peak_process_tree_rss_bytes_median,
        budgets.peak_rss_ratio_percent_max,
    );
    let rss_absolute_limit = baseline
        .peak_process_tree_rss_bytes_median
        .saturating_add(budgets.peak_rss_extra_bytes_max);
    let rss_limit = rss_ratio_limit.max(rss_absolute_limit);
    findings.push(Finding {
        metric: "peak_process_tree_rss".to_owned(),
        baseline_value: Some(baseline.peak_process_tree_rss_bytes_median),
        current_value: current.peak_process_tree_rss_bytes_median,
        observed_value: current.peak_process_tree_rss_bytes_median,
        acceptance_limit: format!(
            "value <= {rss_limit} ({}% or +{} bytes)",
            budgets.peak_rss_ratio_percent_max, budgets.peak_rss_extra_bytes_max
        ),
        unit: "bytes".to_owned(),
        passed: current.peak_process_tree_rss_bytes_median <= rss_limit,
    });
    findings
}

fn percentage_limit(value: u64, percentage: u64) -> u64 {
    let scaled = u128::from(value).saturating_mul(u128::from(percentage)) / 100;
    u64::try_from(scaled).unwrap_or(u64::MAX)
}

fn decision(has_baseline: bool, all_budgets_passed: bool) -> String {
    match (has_baseline, all_budgets_passed) {
        (false, true) => "capture the compatible file-ignore performance baseline".to_owned(),
        (true, true) => {
            "retain effective-directory filtering; semantics and resource budgets pass".to_owned()
        }
        (_, false) => "reject the measured implementation; a resource budget failed".to_owned(),
    }
}

pub(super) fn load_baseline(
    path: &Path,
    update: bool,
    compatibility: &FileIgnoreCompatibility,
) -> Result<Option<BenchmarkReport>> {
    if !path.is_file() {
        ensure!(
            update,
            "{BASELINE_REPORT} is missing; establish it with `just bench-files --update`"
        );
        return Ok(None);
    }
    let baseline = read_json::<BenchmarkReport>(path, "file-ignore benchmark baseline")?;
    ensure!(
        baseline.schema_version == REPORT_SCHEMA_VERSION,
        "file-ignore benchmark baseline schema {} is incompatible with schema {REPORT_SCHEMA_VERSION}",
        baseline.schema_version
    );
    ensure!(
        baseline.compatibility == *compatibility,
        "file-ignore benchmark baseline is incompatible with this runner or workload"
    );
    Ok(Some(baseline))
}

pub(super) fn create_artifact_directory(root: &Path) -> Result<()> {
    fs::create_dir_all(root.join(ARTIFACT_DIRECTORY))
        .context("creating the file-ignore benchmark artifact directory")
}

pub(super) fn print(report: &BenchmarkReport, baseline: Option<&BenchmarkReport>) {
    println!("file-ignore comparison source={}", report.source.revision());
    for sample in &report.samples {
        let cached_p95 = percentile_u64(&sample.cached.latency_samples_ns, 95).unwrap_or_default();
        println!(
            "sample launch={} cold_us={} cached_p95_us={} cached_cpu_ns_per_rpc={} peak_rss_kib={}",
            sample.launch,
            sample.cold.wall_time_ns / 1_000,
            cached_p95 / 1_000,
            sample.cached.server_cpu_time_ns / sample.cached.request_count,
            sample
                .cold
                .peak_process_tree_rss_bytes
                .max(sample.cached.peak_process_tree_rss_bytes)
                / 1_024,
        );
    }
    for finding in &report.findings {
        println!(
            "finding metric={} baseline={:?} current={} observed={} limit={} unit={} passed={}",
            finding.metric,
            finding.baseline_value,
            finding.current_value,
            finding.observed_value,
            finding.acceptance_limit,
            finding.unit,
            finding.passed,
        );
    }
    if let Some(baseline) = baseline {
        println!("compatible_baseline_source={}", baseline.source.revision());
    }
    println!("decision={}", report.decision);
    println!("current_report={CURRENT_REPORT}");
}
