//! Shared environment and persistence support for custom benchmark reports.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportCompatibility<W> {
    #[serde(flatten)]
    environment: Environment,
    workload: W,
}

impl<W> ReportCompatibility<W> {
    /// Captures the current host and toolchain for a release benchmark workload.
    ///
    /// # Errors
    ///
    /// Returns an error when the host or toolchain identity cannot be read.
    pub fn release(workload: W) -> Result<Self> {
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
    #[must_use]
    pub fn revision(&self) -> &str {
        &self.revision
    }
}

/// Accepts either no arguments or one `--update` flag.
///
/// # Errors
///
/// Returns an error when the process received any other argument shape.
pub fn parse_update_flag(usage: &str) -> Result<bool> {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    match arguments.as_slice() {
        [] => Ok(false),
        [argument] if argument == "--update" => Ok(true),
        _ => bail!("usage: {usage}"),
    }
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
///
/// # Errors
///
/// Returns an error when Git cannot inspect `root`.
pub fn source_identity(root: &Path) -> Result<SourceIdentity> {
    let revision = command_output(root, "git", &["rev-parse", "HEAD"])?;
    let status = command_output(root, "git", &["status", "--porcelain=v1"])?;
    Ok(SourceIdentity {
        revision,
        worktree_dirty: !status.is_empty(),
    })
}

/// Returns the current Unix timestamp in whole seconds.
///
/// # Errors
///
/// Returns an error when the system clock predates the Unix epoch.
pub fn generated_unix_seconds() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock predates the Unix epoch")?
        .as_secs())
}

#[must_use]
pub fn duration_ns(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// Decodes a JSON report from `path`.
///
/// # Errors
///
/// Returns an error when the file cannot be read or decoded as `T`.
pub fn read_json<T: DeserializeOwned>(path: &Path, description: &str) -> Result<T> {
    let encoded = fs::read(path).with_context(|| format!("reading {description}"))?;
    serde_json::from_slice(&encoded).with_context(|| format!("decoding {description}"))
}

/// Replaces `path` atomically with a pretty-printed JSON value.
///
/// # Errors
///
/// Returns an error when encoding, writing, or replacing the report fails.
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T, description: &str) -> Result<()> {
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
