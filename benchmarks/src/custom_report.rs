//! The shared runner, environment, and baseline persistence of custom benchmark reports.
//!
//! A report implements [`LaunchReport`]: its workloads, one launch's measurement, and its
//! comparison rows. [`run`] owns everything else: baseline loading, progress, step timeouts,
//! `current.json`, the comparison table, budget enforcement, and baseline replacement.

use std::{
    fmt, fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    budget::BudgetFailure,
    comparison::Comparison,
    progress::{Progress, Step},
    report_options::{Launches, ReportOptions},
};

/// Bounds one measured step, so a hung browser or server fails the run instead of stalling it.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(180);

/// A custom benchmark report measured across independent launches and compared with a local
/// baseline.
pub trait LaunchReport {
    /// One recorded measurement, such as one launch or one gesture.
    type Sample: Serialize + DeserializeOwned;
    /// One measured step of every launch, such as a terminal count.
    type Workload;
    /// Report-level provenance stored beside the samples, or `()`.
    type Details: Serialize + DeserializeOwned;

    fn identity(&self) -> ReportIdentity;

    /// The steps each launch measures, in order.
    fn workloads(&self) -> &[Self::Workload];

    /// Names a workload in progress lines; a single-workload report leaves it empty.
    fn workload_label(&self, _workload: &Self::Workload) -> String {
        String::new()
    }

    /// Measures one workload in one launch, numbered from one.
    fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        workload: &Self::Workload,
    ) -> impl Future<Output = Result<Vec<Self::Sample>>>;

    /// Summarizes one step's samples in its progress result line.
    fn step_summary(&self, samples: &[Self::Sample]) -> String {
        format!("{} samples", samples.len())
    }

    fn details(&self) -> Self::Details;

    /// Adds the report's rows and their budgets.
    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Self::Sample, Self::Details>>);

    /// Rejects a baseline whose samples cannot be compared despite a matching header.
    fn check_baseline(
        &self,
        _baseline: &ReportEnvelope<Self::Sample, Self::Details>,
    ) -> Result<()> {
        Ok(())
    }

    /// Checks acceptance criteria other than budgets; only comparison runs enforce them.
    fn check_acceptance(
        &self,
        _current: &ReportEnvelope<Self::Sample, Self::Details>,
    ) -> Result<()> {
        Ok(())
    }
}

/// Where a report keeps its artifacts and which baselines it accepts.
pub struct ReportIdentity {
    /// Report name in comparison titles, such as `terminal-browser`.
    pub name: String,
    /// Artifact directory relative to the workspace root.
    pub directory: &'static str,
    /// Prefixes `baseline.json` and `current.json` when reports share a directory.
    pub file_prefix: &'static str,
    pub schema_version: u32,
    /// Workload parameters a compatible baseline shares, such as counts and browser version.
    pub workload: String,
}

/// The stored form of a custom report: identity, provenance, and raw samples.
#[derive(Deserialize, Serialize)]
pub struct ReportEnvelope<S, D = ()> {
    pub schema_version: u32,
    pub compatibility: ReportCompatibility,
    pub source: SourceIdentity,
    pub generated_unix_seconds: u64,
    #[serde(flatten)]
    pub details: D,
    pub samples: Vec<S>,
}

/// Measures `reports` in order across the selected launches, then compares each with its
/// baseline.
///
/// Every baseline loads before measuring, one progress bar spans every step, and each report
/// writes `current.json` as soon as it is measured.
///
/// # Errors
///
/// Returns an error when a baseline cannot be used, a step fails or exceeds [`STEP_TIMEOUT`], a
/// report cannot be stored, or a comparison run breaks a budget or acceptance criterion.
pub async fn run<R: LaunchReport>(options: &ReportOptions, reports: &[R]) -> Result<()> {
    let (mode, launches) = (options.mode(), options.launches());
    let root = workspace_root()?;
    let source = source_identity(&root)?;
    let mut stores = Vec::with_capacity(reports.len());
    for report in reports {
        stores.push(ReportStore::open(&root, report, mode)?);
    }
    let step_count = reports
        .iter()
        .map(|report| report.workloads().len())
        .sum::<usize>()
        .saturating_mul(launches.count());
    let progress = Progress::start(step_count)?;
    let mut recorded = Vec::with_capacity(reports.len());
    for (report, store) in reports.iter().zip(stores) {
        let name = (reports.len() > 1).then_some(store.name.as_str());
        let samples = measure_launches(&progress, launches, report, name).await?;
        let current = store.record(report, &source, samples)?;
        recorded.push((store, current));
    }
    progress.finish();
    let mut failures = Vec::new();
    for (report, (store, current)) in reports.iter().zip(&recorded) {
        failures.extend(store.compare(report, current, mode));
    }
    match mode {
        BaselineMode::Compare => ensure!(
            failures.is_empty(),
            "comparison failed:\n{}",
            failures
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        ),
        BaselineMode::Update => {
            for (store, current) in &recorded {
                save_baseline(&store.baseline_path, current)?;
            }
        }
    }
    Ok(())
}

async fn measure_launches<R: LaunchReport>(
    progress: &Progress,
    launches: Launches,
    report: &R,
    report_name: Option<&str>,
) -> Result<Vec<R::Sample>> {
    let mut samples = Vec::new();
    for launch in launches.numbers() {
        for workload in report.workloads() {
            let label = step_label(
                report_name,
                launch,
                launches,
                &report.workload_label(workload),
            );
            let mut step = progress.step(label.clone());
            let measured =
                tokio::time::timeout(STEP_TIMEOUT, report.measure(&mut step, launch, workload))
                    .await
                    .with_context(|| format!("{label} did not finish within {STEP_TIMEOUT:?}"))??;
            step.finish(format!("{label}: {}", report.step_summary(&measured)));
            samples.extend(measured);
        }
    }
    Ok(samples)
}

/// Names a step such as `files swipes, launch 2/3, 12 projects, idle`, omitting absent parts.
fn step_label(
    report_name: Option<&str>,
    launch: usize,
    launches: Launches,
    workload_label: &str,
) -> String {
    let launch = format!("launch {launch}/{launches}");
    [report_name, Some(launch.as_str()), Some(workload_label)]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

/// One report's artifact paths, compatibility, and loaded baseline.
struct ReportStore<S, D> {
    name: String,
    schema_version: u32,
    compatibility: ReportCompatibility,
    current_path: PathBuf,
    baseline_path: PathBuf,
    baseline: Option<ReportEnvelope<S, D>>,
}

impl<S, D> ReportStore<S, D>
where
    S: Serialize + DeserializeOwned,
    D: Serialize + DeserializeOwned,
{
    fn open<R>(root: &Path, report: &R, mode: BaselineMode) -> Result<Self>
    where
        R: LaunchReport<Sample = S, Details = D>,
    {
        let identity = report.identity();
        let directory = root.join(identity.directory);
        fs::create_dir_all(&directory)
            .with_context(|| format!("creating report directory {}", directory.display()))?;
        let compatibility = ReportCompatibility::release(identity.workload)?;
        let baseline_path = directory.join(format!("{}baseline.json", identity.file_prefix));
        let baseline = load_baseline(
            &baseline_path,
            mode,
            identity.schema_version,
            &compatibility,
            |baseline| report.check_baseline(baseline),
        )?;
        Ok(Self {
            name: identity.name,
            schema_version: identity.schema_version,
            compatibility,
            current_path: directory.join(format!("{}current.json", identity.file_prefix)),
            baseline_path,
            baseline,
        })
    }

    fn record<R>(
        &self,
        report: &R,
        source: &SourceIdentity,
        samples: Vec<S>,
    ) -> Result<ReportEnvelope<S, D>>
    where
        R: LaunchReport<Sample = S, Details = D>,
    {
        let current = ReportEnvelope {
            schema_version: self.schema_version,
            compatibility: self.compatibility.clone(),
            source: source.clone(),
            generated_unix_seconds: generated_unix_seconds()?,
            details: report.details(),
            samples,
        };
        write_json_atomic(
            &self.current_path,
            &current,
            &format!("{} report", self.name),
        )?;
        Ok(current)
    }

    /// Prints the comparison table and returns what fails a comparison run.
    fn compare<R>(
        &self,
        report: &R,
        current: &ReportEnvelope<S, D>,
        mode: BaselineMode,
    ) -> Vec<ComparisonFailure>
    where
        R: LaunchReport<Sample = S, Details = D>,
    {
        let title = comparison_title(
            &self.name,
            self.baseline.as_ref().map(|baseline| &baseline.source),
            &current.source,
        );
        let mut comparison = Comparison::new(title, self.baseline.as_ref(), current);
        report.compare(&mut comparison);
        println!("{comparison}");
        if mode == BaselineMode::Update {
            return Vec::new();
        }
        let mut failures = comparison
            .budget_failures()
            .into_iter()
            .map(|failure| ComparisonFailure::Budget {
                report: self.name.clone(),
                failure,
            })
            .collect::<Vec<_>>();
        if let Err(error) = report.check_acceptance(current) {
            failures.push(ComparisonFailure::Acceptance {
                report: self.name.clone(),
                error,
            });
        }
        failures
    }
}

/// Why a comparison run fails after measuring.
enum ComparisonFailure {
    Budget {
        report: String,
        failure: BudgetFailure,
    },
    Acceptance {
        report: String,
        error: anyhow::Error,
    },
}

impl fmt::Display for ComparisonFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget { report, failure } => write!(formatter, "  {report}: {failure}"),
            Self::Acceptance { report, error } => write!(formatter, "  {report}: {error:#}"),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportCompatibility {
    #[serde(flatten)]
    environment: Environment,
    workload: String,
}

impl ReportCompatibility {
    /// Captures the current host and toolchain for a release benchmark workload.
    fn release(workload: String) -> Result<Self> {
        Ok(Self {
            environment: Environment::release()?,
            workload,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Environment {
    target_triple: String,
    target_arch: String,
    target_os: String,
    kernel_release: String,
    cpu_model: String,
    rustc: String,
    cargo: String,
    build_profile: String,
}

impl Environment {
    fn release() -> Result<Self> {
        let rustc = command_output(Path::new("."), "rustc", &["-Vv"])?;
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
        Ok(Self {
            target_triple,
            target_arch: std::env::consts::ARCH.to_owned(),
            target_os: std::env::consts::OS.to_owned(),
            kernel_release: command_output(Path::new("."), "uname", &["-r"])?,
            cpu_model,
            rustc,
            cargo: command_output(Path::new("."), "cargo", &["-Vv"])?,
            build_profile: "release".to_owned(),
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SourceIdentity {
    revision: String,
    worktree_dirty: bool,
}

impl SourceIdentity {
    /// Abbreviates the revision for titles, marking uncommitted changes.
    fn short(&self) -> String {
        let revision = self.revision.get(..7).unwrap_or(&self.revision);
        if self.worktree_dirty {
            format!("{revision}+dirty")
        } else {
            revision.to_owned()
        }
    }
}

/// Names the compared sources, such as `terminal-browser: baseline 1604ea9 → current c82c443`.
fn comparison_title(
    report: &str,
    baseline: Option<&SourceIdentity>,
    current: &SourceIdentity,
) -> String {
    match baseline {
        Some(baseline) => format!(
            "{report}: baseline {} → current {}",
            baseline.short(),
            current.short()
        ),
        None => format!(
            "{report}: current {} (no compatible baseline)",
            current.short()
        ),
    }
}

/// Whether a report run compares against its local baseline or replaces it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BaselineMode {
    /// Requires a compatible baseline and enforces the report's comparison budgets.
    Compare,
    /// Captures a new baseline; a compatible predecessor is shown for reference only.
    Update,
}

/// Loads the baseline at `path` when it matches `schema_version` and `compatibility` and `check`
/// accepts its samples.
///
/// Update runs discard a missing, unreadable, or incompatible baseline and name the replaced
/// fields on stderr. Compare runs return an error naming what differs instead.
fn load_baseline<R: DeserializeOwned>(
    path: &Path,
    mode: BaselineMode,
    schema_version: u32,
    compatibility: &ReportCompatibility,
    check: impl FnOnce(&R) -> Result<()>,
) -> Result<Option<R>> {
    let expected = BaselineHeader {
        schema_version,
        compatibility: serde_json::to_value(compatibility)
            .context("encoding the current report compatibility")?,
    };
    let rejection = match fs::read(path) {
        Ok(encoded) => match decode_baseline(&encoded, &expected, check) {
            Ok(baseline) => return Ok(Some(baseline)),
            Err(rejection) => rejection,
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            ensure!(
                mode == BaselineMode::Update,
                "no baseline at {}; capture one at the pre-change revision with --update",
                path.display()
            );
            return Ok(None);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading baseline {}", path.display()));
        }
    };
    match mode {
        BaselineMode::Compare => bail!(
            "baseline {} cannot be compared with this run:\n{rejection}\nre-capture it at the pre-change revision with --update",
            path.display()
        ),
        BaselineMode::Update => {
            eprintln!("replacing baseline {}:\n{rejection}", path.display());
            Ok(None)
        }
    }
}

/// Replaces the baseline at `path` atomically and reports its location.
fn save_baseline<T: Serialize>(path: &Path, report: &T) -> Result<()> {
    write_json_atomic(path, report, "baseline")?;
    println!("saved baseline {}", path.display());
    Ok(())
}

#[derive(Deserialize)]
struct BaselineHeader {
    schema_version: u32,
    compatibility: serde_json::Value,
}

/// Why a stored baseline cannot be compared with the current run.
#[derive(Debug)]
enum BaselineRejection {
    /// The schema version or compatibility header cannot be decoded.
    UnreadableHeader(serde_json::Error),
    /// The schema version or compatibility fields differ from the current run.
    Incompatible(Vec<HeaderDifference>),
    /// The header matches, but the samples cannot be decoded.
    UnreadableSamples(serde_json::Error),
    /// The report's own check rejected the decoded samples.
    RejectedSamples(anyhow::Error),
}

/// Lists one indented reason per line, below the baseline path.
impl fmt::Display for BaselineRejection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnreadableHeader(error) => write!(formatter, "  unreadable header: {error}"),
            Self::Incompatible(differences) => write_indented_lines(formatter, differences),
            Self::UnreadableSamples(error) => write!(formatter, "  unreadable samples: {error}"),
            Self::RejectedSamples(error) => write!(formatter, "  rejected samples: {error:#}"),
        }
    }
}

fn write_indented_lines(
    formatter: &mut fmt::Formatter<'_>,
    lines: &[impl fmt::Display],
) -> fmt::Result {
    lines.iter().enumerate().try_for_each(|(index, line)| {
        let separator = if index == 0 { "" } else { "\n" };
        write!(formatter, "{separator}  {line}")
    })
}

/// One header field whose stored value differs from the current run.
#[derive(Debug, Eq, PartialEq)]
struct HeaderDifference {
    field: String,
    /// The stored value, or its first differing line for multi-line values.
    stored: String,
    /// The current value, or its first differing line for multi-line values.
    expected: String,
}

impl HeaderDifference {
    /// Describes a changed field, showing the first differing line of multi-line values such as
    /// `rustc -Vv`.
    fn new(
        field: impl Into<String>,
        stored: Option<&serde_json::Value>,
        expected: Option<&serde_json::Value>,
    ) -> Self {
        use serde_json::Value;

        let describe = |value: Option<&Value>| match value {
            None => "(absent)".to_owned(),
            Some(Value::String(value)) => value.clone(),
            Some(value) => value.to_string(),
        };
        let (stored, expected) = if let (
            Some(Value::String(stored)),
            Some(Value::String(expected)),
        ) = (stored, expected)
        {
            let (stored, expected) = stored
                .lines()
                .zip(expected.lines())
                .find(|(stored, expected)| stored != expected)
                .unwrap_or((stored, expected));
            (stored.to_owned(), expected.to_owned())
        } else {
            (describe(stored), describe(expected))
        };
        Self {
            field: field.into(),
            stored,
            expected,
        }
    }
}

impl fmt::Display for HeaderDifference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: {} -> {}",
            self.field, self.stored, self.expected
        )
    }
}

fn decode_baseline<R: DeserializeOwned>(
    encoded: &[u8],
    expected: &BaselineHeader,
    check: impl FnOnce(&R) -> Result<()>,
) -> Result<R, BaselineRejection> {
    let stored = serde_json::from_slice::<BaselineHeader>(encoded)
        .map_err(BaselineRejection::UnreadableHeader)?;
    let differences = header_differences(&stored, expected);
    if !differences.is_empty() {
        return Err(BaselineRejection::Incompatible(differences));
    }
    let baseline =
        serde_json::from_slice::<R>(encoded).map_err(BaselineRejection::UnreadableSamples)?;
    check(&baseline).map_err(BaselineRejection::RejectedSamples)?;
    Ok(baseline)
}

fn header_differences(stored: &BaselineHeader, expected: &BaselineHeader) -> Vec<HeaderDifference> {
    let mut differences = Vec::new();
    if stored.schema_version != expected.schema_version {
        differences.push(HeaderDifference::new(
            "schema_version",
            Some(&stored.schema_version.into()),
            Some(&expected.schema_version.into()),
        ));
    }
    match (
        stored.compatibility.as_object(),
        expected.compatibility.as_object(),
    ) {
        (Some(stored_fields), Some(expected_fields)) => {
            let names = stored_fields
                .keys()
                .chain(expected_fields.keys())
                .collect::<std::collections::BTreeSet<_>>();
            for name in names {
                let (stored_value, expected_value) =
                    (stored_fields.get(name), expected_fields.get(name));
                if stored_value != expected_value {
                    differences.push(HeaderDifference::new(
                        name.as_str(),
                        stored_value,
                        expected_value,
                    ));
                }
            }
        }
        _ if stored.compatibility != expected.compatibility => {
            differences.push(HeaderDifference::new(
                "compatibility",
                Some(&stored.compatibility),
                Some(&expected.compatibility),
            ));
        }
        _ => {}
    }
    differences
}

/// Finds the Mimux workspace containing the current directory.
///
/// # Errors
///
/// Returns an error outside a workspace containing `Cargo.toml` and `benchmarks`.
pub fn workspace_root() -> Result<PathBuf> {
    let current = std::env::current_dir().context("resolving benchmark working directory")?;
    current
        .ancestors()
        .find(|candidate| {
            candidate.join("Cargo.toml").is_file() && candidate.join("benchmarks").is_dir()
        })
        .map(Path::to_path_buf)
        .context("benchmark must run inside the Mimux workspace")
}

/// Reads the current Git revision and dirty state.
fn source_identity(root: &Path) -> Result<SourceIdentity> {
    let revision = command_output(root, "git", &["rev-parse", "HEAD"])?;
    let status = command_output(root, "git", &["status", "--porcelain=v1"])?;
    Ok(SourceIdentity {
        revision,
        worktree_dirty: !status.is_empty(),
    })
}

fn generated_unix_seconds() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock predates the Unix epoch")?
        .as_secs())
}

/// Replaces `path` atomically with a pretty-printed JSON value.
fn write_json_atomic<T: Serialize>(path: &Path, value: &T, description: &str) -> Result<()> {
    let encoded =
        serde_json::to_vec_pretty(value).with_context(|| format!("encoding {description}"))?;
    let temporary = path.with_extension(format!("json.tmp-{}", std::process::id()));
    fs::write(&temporary, encoded)
        .with_context(|| format!("writing temporary report {}", temporary.display()))?;
    fs::rename(&temporary, path)
        .with_context(|| format!("atomically replacing report {}", path.display()))
}

fn command_output(directory: &Path, program: &str, arguments: &[&str]) -> Result<String> {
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

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use anyhow::{Result, ensure};
    use serde::{Deserialize, Serialize};

    use super::{
        BaselineHeader, BaselineMode, BaselineRejection, Environment, HeaderDifference, Launches,
        ReportCompatibility, ReportEnvelope, SourceIdentity, decode_baseline, load_baseline,
        step_label, write_json_atomic,
    };

    #[derive(Deserialize, Serialize)]
    struct Report {
        schema_version: u32,
        compatibility: ReportCompatibility,
        samples: Vec<u64>,
    }

    fn compatibility(kernel_release: &str) -> ReportCompatibility {
        ReportCompatibility {
            environment: Environment {
                target_triple: "x86_64-unknown-linux-gnu".to_owned(),
                target_arch: "x86_64".to_owned(),
                target_os: "linux".to_owned(),
                kernel_release: kernel_release.to_owned(),
                cpu_model: "test CPU".to_owned(),
                rustc: "rustc 1.98.1\nLLVM version: 22.1.8".to_owned(),
                cargo: "cargo 1.98.1".to_owned(),
                build_profile: "release".to_owned(),
            },
            workload: "workload-v1".to_owned(),
        }
    }

    fn write_report(path: &Path, schema_version: u32, kernel_release: &str) {
        let report = Report {
            schema_version,
            compatibility: compatibility(kernel_release),
            samples: vec![1, 2, 3],
        };
        write_json_atomic(path, &report, "test baseline").unwrap();
    }

    fn load(path: &Path, mode: BaselineMode, kernel_release: &str) -> Result<Option<Report>> {
        load_baseline(
            path,
            mode,
            1,
            &compatibility(kernel_release),
            accept_samples(),
        )
    }

    /// Decodes the baseline at `path` against the current `compatibility`, expecting a rejection.
    fn rejection(
        path: &Path,
        compatibility: &ReportCompatibility,
        check: impl FnOnce(&Report) -> Result<()>,
    ) -> BaselineRejection {
        let expected = BaselineHeader {
            schema_version: 1,
            compatibility: serde_json::to_value(compatibility).unwrap(),
        };
        decode_baseline::<Report>(&std::fs::read(path).unwrap(), &expected, check)
            .err()
            .unwrap()
    }

    fn accept_samples() -> impl FnOnce(&Report) -> Result<()> {
        |_| Ok(())
    }

    fn difference(field: &str, stored: &str, expected: &str) -> HeaderDifference {
        HeaderDifference {
            field: field.to_owned(),
            stored: stored.to_owned(),
            expected: expected.to_owned(),
        }
    }

    #[test]
    fn compare_returns_a_compatible_baseline() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        write_report(&path, 1, "7.0.0-34-generic");

        let baseline = load(&path, BaselineMode::Compare, "7.0.0-34-generic").unwrap();

        assert_eq!(baseline.unwrap().samples, [1, 2, 3]);
    }

    #[test]
    fn compare_names_each_incompatible_field() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        write_report(&path, 1, "7.0.0-31-generic");
        let current = compatibility("7.0.0-34-generic");

        let rejection = rejection(&path, &current, accept_samples());

        assert!(load(&path, BaselineMode::Compare, "7.0.0-34-generic").is_err());
        assert!(
            matches!(
                &rejection,
                BaselineRejection::Incompatible(differences)
                    if *differences == [difference("kernel_release", "7.0.0-31-generic", "7.0.0-34-generic")]
            ),
            "{rejection:?}"
        );
    }

    #[test]
    fn rejections_list_one_indented_reason_per_line() {
        let rejection = BaselineRejection::Incompatible(vec![
            difference("schema_version", "0", "1"),
            difference("kernel_release", "7.0.0-31-generic", "7.0.0-34-generic"),
        ]);

        assert_eq!(
            rejection.to_string(),
            "  schema_version: 0 -> 1\n  kernel_release: 7.0.0-31-generic -> 7.0.0-34-generic"
        );
    }

    #[test]
    fn update_replaces_an_incompatible_baseline() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        write_report(&path, 1, "7.0.0-31-generic");

        let baseline = load(&path, BaselineMode::Update, "7.0.0-34-generic").unwrap();

        assert!(baseline.is_none());
    }

    #[test]
    fn schema_changes_are_reported_before_decoding_samples() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        let previous_schema = serde_json::json!({
            "schema_version": 0,
            "compatibility": compatibility("7.0.0-34-generic"),
            "samples": "incompatible layout",
        });
        write_json_atomic(&path, &previous_schema, "test baseline").unwrap();

        let rejection = rejection(&path, &compatibility("7.0.0-34-generic"), accept_samples());
        let replaced = load(&path, BaselineMode::Update, "7.0.0-34-generic").unwrap();

        assert!(
            matches!(
                &rejection,
                BaselineRejection::Incompatible(differences)
                    if *differences == [difference("schema_version", "0", "1")]
            ),
            "{rejection:?}"
        );
        assert!(replaced.is_none());
    }

    #[test]
    fn missing_baselines_are_required_only_for_comparison() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");

        assert!(load(&path, BaselineMode::Compare, "7.0.0-34-generic").is_err());
        assert!(
            load(&path, BaselineMode::Update, "7.0.0-34-generic")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn multi_line_fields_show_their_first_differing_line() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        write_report(&path, 1, "7.0.0-34-generic");
        let mut current = compatibility("7.0.0-34-generic");
        current.environment.rustc = "rustc 1.98.1\nLLVM version: 22.1.9".to_owned();

        let rejection = rejection(&path, &current, accept_samples());

        assert!(
            matches!(
                &rejection,
                BaselineRejection::Incompatible(differences)
                    if *differences == [difference("rustc", "LLVM version: 22.1.8", "LLVM version: 22.1.9")]
            ),
            "{rejection:?}"
        );
    }

    #[test]
    fn rejected_samples_block_comparison_but_not_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("baseline.json");
        write_report(&path, 1, "7.0.0-34-generic");
        let current = compatibility("7.0.0-34-generic");
        let check = |report: &Report| {
            ensure!(report.samples.len() == 4, "expected four samples");
            Ok(())
        };

        let compared = load_baseline(&path, BaselineMode::Compare, 1, &current, check);
        let replaced = load_baseline(&path, BaselineMode::Update, 1, &current, check).unwrap();
        let rejection = rejection(&path, &current, check);

        assert!(compared.is_err());
        assert!(replaced.is_none());
        assert!(
            matches!(rejection, BaselineRejection::RejectedSamples(_)),
            "{rejection:?}"
        );
    }

    #[test]
    fn envelopes_without_details_store_only_the_shared_fields() {
        let envelope = ReportEnvelope {
            schema_version: 1,
            compatibility: compatibility("7.0.0-34-generic"),
            source: SourceIdentity {
                revision: "1604ea9".to_owned(),
                worktree_dirty: false,
            },
            generated_unix_seconds: 7,
            details: (),
            samples: vec![1_u64, 2],
        };

        let encoded = serde_json::to_value(&envelope).unwrap();
        let fields = encoded
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>();
        let decoded = serde_json::from_value::<ReportEnvelope<u64>>(encoded).unwrap();

        assert_eq!(
            fields,
            [
                "compatibility",
                "generated_unix_seconds",
                "samples",
                "schema_version",
                "source"
            ]
            .map(str::to_owned)
            .into()
        );
        assert_eq!(decoded.samples, [1, 2]);
    }

    #[test]
    fn step_labels_name_only_the_parts_a_run_distinguishes() {
        let launches = "3".parse::<Launches>().unwrap();

        assert_eq!(step_label(None, 1, launches, ""), "launch 1/3");
        assert_eq!(
            step_label(Some("files swipes"), 2, launches, "12 projects, idle"),
            "files swipes, launch 2/3, 12 projects, idle"
        );
    }
}
