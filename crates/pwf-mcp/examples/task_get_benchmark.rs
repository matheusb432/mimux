use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context as _, ensure};
use prost::Message as _;
use pwf_client::pb;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[allow(
    dead_code,
    reason = "The shared stdio fixture also owns process-lifecycle test helpers."
)]
#[path = "../tests/stdio/support.rs"]
mod support;

const BODY_BYTES: [usize; 2] = [2 * 1024, 128 * 1024];
const WARMUP: usize = 3;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Configuration {
    schema: u32,
    samples: usize,
    body_bytes: [usize; 2],
    warmup: usize,
    runner: String,
}

#[derive(Deserialize, Serialize)]
struct Report {
    configuration: Configuration,
    executable_hashes: Vec<(String, String)>,
    cases: Vec<Case>,
}

#[derive(Deserialize, Serialize)]
struct Case {
    body_bytes: usize,
    include_body: bool,
    legacy_task_rpc_bytes: usize,
    inspection_task_rpc_bytes: usize,
    samples: Vec<Sample>,
}

#[derive(Deserialize, Serialize)]
struct Sample {
    latency_ms: f64,
    response_bytes: usize,
}

struct Arguments {
    update: bool,
    binaries: PathBuf,
    samples: usize,
}

fn main() -> anyhow::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let arguments = arguments(&root)?;
    let configuration = Configuration {
        schema: 1,
        samples: arguments.samples,
        body_bytes: BODY_BYTES,
        warmup: WARMUP,
        runner: "release MCP stdio; warm server and child; raw stdout capture; warn logging"
            .to_string(),
    };
    let artifacts = root.join(".artifacts/benchmarks/mcp-inspection");
    fs::create_dir_all(&artifacts)?;
    let baseline_path = artifacts.join("baseline.json");
    let baseline: Option<Report> = if baseline_path.exists() {
        Some(serde_json::from_reader(fs::File::open(&baseline_path)?)?)
    } else {
        None
    };
    if let Some(baseline) = &baseline {
        ensure!(
            baseline.cases.len() == BODY_BYTES.len() * 2
                && baseline
                    .cases
                    .iter()
                    .map(|case| (case.body_bytes, case.include_body))
                    .eq(BODY_BYTES.into_iter().flat_map(|body_bytes| [false, true]
                        .map(move |include_body| (body_bytes, include_body))))
                && baseline.cases.iter().all(|case| {
                    case.samples.len() == baseline.configuration.samples
                        && !case.samples.is_empty()
                        && case.samples.iter().all(|sample| {
                            sample.latency_ms.is_finite()
                                && sample.latency_ms >= 0.0
                                && sample.response_bytes > 0
                        })
                }),
            "MCP baseline samples are incomplete or invalid"
        );
    }
    if !arguments.update {
        let baseline = baseline
            .as_ref()
            .context("MCP baseline is missing; capture it with --update")?;
        ensure!(
            baseline.configuration == configuration,
            "MCP baseline configuration changed; recapture it with --update"
        );
    }
    let executable_hashes = ["pwf", "pwf-server", "pwf-mcp"]
        .into_iter()
        .map(|name| {
            Ok((
                name.to_string(),
                binary_hash(
                    &arguments
                        .binaries
                        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
                )?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let report = Report {
        configuration,
        executable_hashes,
        cases: measure(&arguments)?,
    };
    write_report(&artifacts.join("current.json"), &report)?;
    for case in &report.cases {
        let previous = baseline
            .as_ref()
            .filter(|baseline| baseline.configuration == report.configuration)
            .and_then(|baseline| {
                baseline.cases.iter().find(|previous| {
                    previous.body_bytes == case.body_bytes
                        && previous.include_body == case.include_body
                })
            });
        let median = percentile(case, 50);
        let before = previous.map_or(String::new(), |previous| {
            format!("{:.3} -> ", percentile(previous, 50))
        });
        println!(
            "{} KiB body={}: median {before}{median:.3} ms, p95 {:.3} ms; MCP JSON response {} bytes; task-read protobuf {} -> {} bytes",
            case.body_bytes / 1024,
            case.include_body,
            percentile(case, 95),
            case.samples[0].response_bytes,
            case.legacy_task_rpc_bytes,
            case.inspection_task_rpc_bytes
        );
    }
    println!(
        "Protobuf sizes are calculated from the production message shapes, excluding HTTP/2 framing and setup; MCP JSON byte counts and latency come from real tools/call responses."
    );
    if arguments.update {
        write_report(&baseline_path, &report)?;
    }
    Ok(())
}

fn measure(arguments: &Arguments) -> anyhow::Result<Vec<Case>> {
    let mut cases = Vec::new();
    for body_bytes in BODY_BYTES {
        let fixture = support::Fixture::with_binaries(arguments.binaries.clone())?;
        let project = fixture.add_project("MCP", "Synthetic")?;
        let mut session = fixture.mcp(&project.source)?;
        let path = fixture.path("tasks/Synthetic/MCP-0001.md");
        let body = "x".repeat(body_bytes);
        let source = format!(
            "---\nid: MCP-0001\ntitle: Inspect synthetic task\nstatus: active\npriority: high\n---\n{body}\n"
        );
        fs::write(&path, &source)?;
        for include_body in [false, true] {
            let params =
                json!({"name": "task_get", "arguments": {"id": "MCP-0001", "body": include_body}});
            for _ in 0..WARMUP {
                validate(
                    &session.request("tools/call", &params)?,
                    &body,
                    include_body,
                )?;
            }
            let mut samples = Vec::with_capacity(arguments.samples);
            for _ in 0..arguments.samples {
                let (result, elapsed, response_bytes) =
                    session.request_sample("tools/call", &params)?;
                validate(&result, &body, include_body)?;
                samples.push(Sample {
                    latency_ms: elapsed.as_secs_f64() * 1000.0,
                    response_bytes,
                });
            }
            let (legacy_task_rpc_bytes, inspection_task_rpc_bytes) =
                task_rpc_bytes(&path, &source, &body, include_body);
            cases.push(Case {
                body_bytes,
                include_body,
                legacy_task_rpc_bytes,
                inspection_task_rpc_bytes,
                samples,
            });
        }
        session.close()?;
    }
    Ok(cases)
}

fn arguments(root: &Path) -> anyhow::Result<Arguments> {
    let mut arguments = Arguments {
        update: false,
        binaries: root.join("target/release"),
        samples: 100,
    };
    let mut values = std::env::args_os().skip(1);
    while let Some(value) = values.next() {
        match value.to_str() {
            Some("--update") => arguments.update = true,
            Some("--binaries") => {
                arguments.binaries = values
                    .next()
                    .context("--binaries requires a directory")?
                    .into();
            }
            Some("--samples") => {
                arguments.samples = values
                    .next()
                    .context("--samples requires a count")?
                    .to_str()
                    .context("invalid sample count")?
                    .parse()?;
            }
            _ => anyhow::bail!("Expected --update, --binaries DIRECTORY, or --samples COUNT"),
        }
    }
    ensure!(
        (1..=10000).contains(&arguments.samples),
        "samples must be 1 through 10000"
    );
    arguments.binaries = arguments.binaries.canonicalize()?;
    Ok(arguments)
}

fn validate(result: &Value, body: &str, include_body: bool) -> anyhow::Result<()> {
    ensure!(
        result["isError"].as_bool() != Some(true),
        "task_get failed: {result}"
    );
    let text = result["content"][0]["text"]
        .as_str()
        .context("task_get omitted text")?;
    ensure!(
        text.starts_with("MCP-0001 [active] Inspect synthetic task\npriority: high\n"),
        "task_get metadata changed"
    );
    ensure!(
        text.contains("plan: ") && text.contains("docs: "),
        "task_get omitted paths"
    );
    ensure!(
        text.ends_with(&format!("{body}\n")) == include_body,
        "task_get body selection changed"
    );
    Ok(())
}

fn task_rpc_bytes(path: &Path, source: &str, body: &str, include_body: bool) -> (usize, usize) {
    let attachments = pb::TaskAttachments {
        plan_path: path
            .with_file_name("MCP-0001.plan.md")
            .to_string_lossy()
            .into_owned(),
        plan_exists: false,
        docs_path: path
            .with_file_name("MCP-0001")
            .to_string_lossy()
            .into_owned(),
        docs_exists: false,
    };
    let record = pb::GetTaskRecordResponse {
        record: Some(pb::TaskRecord {
            id: "MCP-0001".to_string(),
            title: "Inspect synthetic task".to_string(),
            status: pb::TaskStatus::Active as i32,
            priority: Some("high".to_string()),
            body: format!("{body}\n"),
            source: source.to_string(),
            locator: path.to_string_lossy().into_owned(),
            revision: "a".repeat(64),
            attachments: Some(attachments.clone()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let task = pb::GetTaskResponse {
        task: Some(pb::Task {
            id: "MCP-0001".to_string(),
            title: "Inspect synthetic task".to_string(),
            status: pb::TaskStatus::Active as i32,
            priority: Some(pb::PriorityTier::High as i32),
            body: format!("{body}\n"),
            revision: "a".repeat(64),
            ..Default::default()
        }),
    };
    let inspection = pb::GetTaskInspectionResponse {
        inspection: Some(pb::TaskInspection {
            id: "MCP-0001".to_string(),
            status: pb::TaskStatus::Active as i32,
            revision: "a".repeat(64),
            locator: path.to_string_lossy().into_owned(),
            attachments: Some(attachments),
            body: include_body.then(|| format!("{body}\n")),
            metadata: Some(pb::task_inspection::Metadata::Valid(
                pb::TaskInspectionMetadata {
                    title: "Inspect synthetic task".to_string(),
                    priority: Some(pb::PriorityTier::High as i32),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }),
        claim: None,
    };
    (
        record.encoded_len() + task.encoded_len(),
        inspection.encoded_len(),
    )
}

fn binary_hash(path: &Path) -> anyhow::Result<String> {
    let output = Command::new("sha256sum").arg(path).output()?;
    ensure!(output.status.success(), "Could not hash {}", path.display());
    Ok(String::from_utf8(output.stdout)?
        .split_whitespace()
        .next()
        .context("Missing executable hash")?
        .to_string())
}

fn percentile(case: &Case, percentage: usize) -> f64 {
    let mut values: Vec<_> = case
        .samples
        .iter()
        .map(|sample| sample.latency_ms)
        .collect();
    values.sort_by(f64::total_cmp);
    values[(values.len() * percentage).div_ceil(100).saturating_sub(1)]
}

fn write_report(path: &Path, report: &Report) -> anyhow::Result<()> {
    let mut staged =
        tempfile::NamedTempFile::new_in(path.parent().context("Report has no parent")?)?;
    serde_json::to_writer_pretty(staged.as_file_mut(), report)?;
    staged.persist(path)?;
    Ok(())
}
