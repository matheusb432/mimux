use std::path::PathBuf;

use anyhow::Result;
use mimux_benchmarks::{
    budget::Budget,
    comparison::{Comparison, Metric, Polarity},
    custom_report::{LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    statistics::{
        mean, measurement_f64, mebibytes_from_bytes, microseconds_from_nanoseconds,
        milliseconds_from_nanoseconds, percentile_95,
    },
};
use serde::{Deserialize, Serialize};

use super::workload::{self, BenchmarkFixture};

const REPORT_SCHEMA_VERSION: u32 = 3;
const ARTIFACT_DIRECTORY: &str = ".artifacts/benchmarks/file-ignore";

/// Peak memory may grow by 10% or 8 MiB, whichever is larger.
const PEAK_RSS_BUDGET: Budget = Budget::Growth {
    factor: 1.1,
    increase: 8.0,
};
const COLD_METRICS: [Metric<LaunchSample>; 2] = [
    Metric {
        name: "wall time (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::Ceiling(100.0)),
        measure: |sample| milliseconds_from_nanoseconds(sample.cold.wall_time_ns),
    },
    Metric {
        name: "peak process-tree RSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(PEAK_RSS_BUDGET),
        measure: |sample| mebibytes_from_bytes(sample.cold.peak_process_tree_rss_bytes),
    },
];
const CACHED_METRICS: [Metric<LaunchSample>; 5] = [
    Metric {
        name: "request latency (µs)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| mean(sample.cached.latencies_microseconds()).unwrap_or(f64::NAN),
    },
    Metric {
        name: "request latency p95 (µs)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(250.0)),
        measure: |sample| {
            percentile_95(&sample.cached.latencies_microseconds().collect::<Vec<_>>())
                .unwrap_or(f64::NAN)
        },
    },
    Metric {
        name: "server CPU per request (µs)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::factor(1.25)),
        measure: |sample| {
            microseconds_from_nanoseconds(sample.cached.server_cpu_time_ns)
                / measurement_f64(sample.cached.request_count)
        },
    },
    Metric {
        name: "peak process-tree RSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(PEAK_RSS_BUDGET),
        measure: |sample| mebibytes_from_bytes(sample.cached.peak_process_tree_rss_bytes),
    },
    Metric {
        name: "retained process-tree RSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| mebibytes_from_bytes(sample.cached.process_tree_rss_bytes_after),
    },
];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct WorkloadSample {
    pub(super) request_count: u64,
    pub(super) wall_time_ns: u64,
    pub(super) latency_samples_ns: Vec<u64>,
    pub(super) server_cpu_time_ns: u64,
    pub(super) peak_process_tree_rss_bytes: u64,
    pub(super) process_tree_rss_bytes_after: u64,
}

impl WorkloadSample {
    fn latencies_microseconds(&self) -> impl Iterator<Item = f64> {
        self.latency_samples_ns
            .iter()
            .copied()
            .map(microseconds_from_nanoseconds)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct LaunchSample {
    pub(super) launch: usize,
    pub(super) cold: WorkloadSample,
    pub(super) cached: WorkloadSample,
}

/// Lists one release-server project through its gRPC boundary, cold and then cached.
pub(super) struct FileIgnoreReport {
    pub(super) server_executable: PathBuf,
    pub(super) fixture: BenchmarkFixture,
}

impl LaunchReport for FileIgnoreReport {
    type Sample = LaunchSample;
    type Workload = ();
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "file-ignore".to_owned(),
            directory: ARTIFACT_DIRECTORY,
            file_prefix: "",
            schema_version: REPORT_SCHEMA_VERSION,
            workload: workload::identity(),
        }
    }

    fn workloads(&self) -> &[()] {
        &[()]
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        (): &(),
    ) -> Result<Vec<LaunchSample>> {
        let sample =
            super::collect_launch(step, launch, &self.server_executable, self.fixture.path())
                .await?;
        Ok(vec![sample])
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<LaunchSample>>) {
        comparison
            .metrics("cold listing", &COLD_METRICS, launches)
            .metrics("cached listings", &CACHED_METRICS, launches);
    }
}

fn launches(report: &ReportEnvelope<LaunchSample>) -> Vec<&LaunchSample> {
    report.samples.iter().collect()
}
