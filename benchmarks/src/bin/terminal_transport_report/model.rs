use serde::{Deserialize, Serialize};

pub const REPORT_SCHEMA_VERSION: u32 = 3;
pub const WORKLOAD_REVISION: &str = "mux-0169-v1";
pub const RUN_COUNT: u8 = 3;
pub const INTERACTIVE_MESSAGE_COUNT: u64 = 1_000;
pub const INTERACTIVE_PAYLOAD_BYTES: usize = 64;
pub const BULK_TOTAL_BYTES: usize = 32 * 1024 * 1024;
pub const BULK_PAYLOAD_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtocolMode {
    RawBaseline,
    Protobuf,
}

impl ProtocolMode {
    pub const fn as_env(self) -> &'static str {
        match self {
            Self::RawBaseline => "raw_baseline",
            Self::Protobuf => "protobuf",
        }
    }

    pub fn from_env(value: &str) -> anyhow::Result<Self> {
        match value {
            "raw_baseline" => Ok(Self::RawBaseline),
            "protobuf" => Ok(Self::Protobuf),
            _ => anyhow::bail!("unknown benchmark protocol mode {value}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadKind {
    Interactive,
    Bulk,
}

impl WorkloadKind {
    pub const fn as_env(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Bulk => "bulk",
        }
    }

    pub fn from_env(value: &str) -> anyhow::Result<Self> {
        match value {
            "interactive" => Ok(Self::Interactive),
            "bulk" => Ok(Self::Bulk),
            _ => anyhow::bail!("unknown benchmark workload {value}"),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AllocationMetrics {
    pub operations: u64,
    pub allocated_bytes: u64,
    pub peak_live_bytes_increase: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkerSample {
    pub mode: ProtocolMode,
    pub workload: WorkloadKind,
    pub message_count: u64,
    pub output_frame_count: u64,
    pub payload_bytes_per_message: usize,
    pub total_payload_bytes: u64,
    pub wall_time_ns: u64,
    #[serde(default)]
    pub process_cpu_time_ns: u64,
    pub latency_samples_ns: Vec<u64>,
    pub allocations: AllocationMetrics,
    pub semantic_probe_passed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CollectedSample {
    pub launch: u8,
    pub peak_process_tree_rss_bytes: u64,
    #[serde(flatten)]
    pub worker: WorkerSample,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkloadManifest {
    pub revision: String,
    pub launches_per_case: u8,
    pub interactive_messages: u64,
    pub interactive_payload_bytes: usize,
    pub bulk_total_bytes: usize,
    pub bulk_payload_bytes: usize,
    pub codec_payload_bytes: Vec<usize>,
    pub websocket_message_limit_bytes: usize,
    pub terminal_data_limit_bytes: usize,
}

impl WorkloadManifest {
    pub fn fixed() -> Self {
        Self {
            revision: WORKLOAD_REVISION.to_owned(),
            launches_per_case: RUN_COUNT,
            interactive_messages: INTERACTIVE_MESSAGE_COUNT,
            interactive_payload_bytes: INTERACTIVE_PAYLOAD_BYTES,
            bulk_total_bytes: BULK_TOTAL_BYTES,
            bulk_payload_bytes: BULK_PAYLOAD_BYTES,
            codec_payload_bytes: vec![1, 64, 8 * 1024, 64 * 1024],
            websocket_message_limit_bytes: 1024 * 1024,
            terminal_data_limit_bytes: 64 * 1024,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Compatibility {
    pub target_triple: String,
    pub target_arch: String,
    pub target_os: String,
    pub kernel_release: String,
    pub cpu_model: String,
    pub rustc: String,
    pub cargo: String,
    pub build_profile: String,
    pub workload: WorkloadManifest,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SourceIdentity {
    pub revision: String,
    pub worktree_dirty: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AcceptanceBudgets {
    pub interactive_p95_extra_ns: u64,
    pub minimum_throughput_ratio: f64,
    pub maximum_cpu_ratio: f64,
    pub maximum_rss_ratio: f64,
    pub maximum_rss_extra_bytes: u64,
    pub maximum_extra_payload_allocations_per_data_frame: f64,
    pub non_payload_allocation_allowance_per_envelope_bytes: u64,
}

impl AcceptanceBudgets {
    pub const fn agreed() -> Self {
        Self {
            interactive_p95_extra_ns: 1_000_000,
            minimum_throughput_ratio: 0.90,
            maximum_cpu_ratio: 1.15,
            maximum_rss_ratio: 1.10,
            maximum_rss_extra_bytes: 8 * 1024 * 1024,
            maximum_extra_payload_allocations_per_data_frame: 1.0,
            non_payload_allocation_allowance_per_envelope_bytes: 64,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Finding {
    pub metric: String,
    pub workload: WorkloadKind,
    pub raw_value: f64,
    pub protobuf_value: f64,
    pub observed_ratio_or_delta: f64,
    pub acceptance_limit: String,
    pub unit: String,
    pub passed: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BaselineReference {
    pub revision: String,
    pub compatible: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct BenchmarkReport {
    pub schema_version: u32,
    pub generated_unix_seconds: u64,
    pub source: SourceIdentity,
    pub compatibility: Compatibility,
    pub budgets: AcceptanceBudgets,
    pub baseline_reference: Option<BaselineReference>,
    pub samples: Vec<CollectedSample>,
    pub findings: Vec<Finding>,
    pub all_budgets_passed: bool,
    pub decision: String,
}
