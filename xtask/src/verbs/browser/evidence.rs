//! The browser smokes' evidence root: what a run prunes before it starts and
//! what it reports after it ends.
//!
//! The specs write `.artifacts/e2e/<outcome>/<engine>/<spec>.png`; this module
//! owns the run-level view of that gitignored tree so no file from an earlier
//! run is mistaken for a current one, and so the run says which engine
//! directories contain its evidence.

use std::{
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// Gitignored root for browser evidence, matching `sapp_e2e::evidence`.
const ARTIFACT_ROOT: &str = ".artifacts/e2e";

/// Outcome directories, in report order.
const OUTCOMES: [&str; 2] = ["success", "fail"];

/// Removes the outcome directories this run can write.
///
/// A non-evidence run writes only failures, so it prunes only `fail/` and
/// leaves whatever evidence a previous run left behind.
///
/// # Errors
///
/// Returns an error when an existing directory cannot be removed.
pub(super) fn prune(root: &Path, evidences: bool) -> Result<()> {
    let outcomes: &[&str] = if evidences { &OUTCOMES } else { &["fail"] };
    for outcome in outcomes {
        let directory = root.join(ARTIFACT_ROOT).join(outcome);
        match fs::remove_dir_all(&directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("pruning {}", directory.display()));
            }
        }
    }
    Ok(())
}

/// Every PNG-containing engine directory the current mode can write, sorted
/// relative to the artifact root.
///
/// The tree is exactly `<outcome>/<engine>/<file>`, so the walk is two levels
/// deep rather than recursive.
///
/// # Errors
///
/// Returns an error when a present directory cannot be read.
fn collect(root: &Path, evidences: bool) -> Result<Vec<PathBuf>> {
    let artifacts = root.join(ARTIFACT_ROOT);
    let mut directories = Vec::new();
    let outcomes: &[&str] = if evidences { &OUTCOMES } else { &["fail"] };
    for outcome in outcomes {
        for engine in entries_of(&artifacts.join(outcome))? {
            let contains_png = entries_of(&engine)?
                .iter()
                .any(|path| path.extension().is_some_and(|extension| extension == "png"));
            if contains_png && let Ok(relative) = engine.strip_prefix(&artifacts) {
                directories.push(relative.to_path_buf());
            }
        }
    }
    directories.sort();
    Ok(directories)
}

/// The paths directly inside `directory`, or none when it does not exist.
fn entries_of(directory: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", directory.display()));
        }
    };
    entries
        .map(|entry| {
            entry
                .map(|entry| entry.path())
                .with_context(|| format!("reading {}", directory.display()))
        })
        .collect()
}

/// Prints the evidence report for a finished run.
///
/// An unreadable artifact root is reported on stderr rather than returned: the
/// run's own verdict is what the caller must propagate.
pub(crate) fn print_report(root: &Path, evidences: bool) {
    match report(root, evidences) {
        Ok(report) => println!("{report}"),
        Err(error) => eprintln!("evidence report unavailable: {error:#}"),
    }
}

/// The evidence report for a finished run: which directories contain PNGs, or
/// a single line saying the run wrote nothing.
///
/// # Errors
///
/// Returns an error when the artifact root cannot be read.
fn report(root: &Path, evidences: bool) -> Result<String> {
    Ok(render(
        &root.join(ARTIFACT_ROOT),
        &collect(root, evidences)?,
    ))
}

fn render(artifacts: &Path, directories: &[PathBuf]) -> String {
    let artifacts = artifacts.display();
    if directories.is_empty() {
        return format!("evidence: none written under {artifacts}");
    }
    let mut report = format!(
        "evidence: {} directories under {artifacts}",
        directories.len()
    );
    for directory in directories {
        let _ = write!(report, "\n  {}", directory.display());
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(ARTIFACT_ROOT).join(relative);
        fs::create_dir_all(path.parent().expect("evidence files sit in a directory"))
            .expect("creating an evidence directory");
        fs::write(&path, "evidence").expect("writing an evidence file");
        path
    }

    #[test]
    fn an_evidence_run_prunes_both_outcomes() {
        let root = tempfile::tempdir().expect("tempdir");
        let success = write(root.path(), "success/chromium/files_tab.png");
        let failure = write(root.path(), "fail/webkit/files_tab.zip");

        prune(root.path(), true).expect("pruning");

        assert!(!success.exists());
        assert!(!failure.exists());
    }

    #[test]
    fn a_plain_run_prunes_only_what_it_can_write() {
        let root = tempfile::tempdir().expect("tempdir");
        let success = write(root.path(), "success/chromium/files_tab.png");
        let failure = write(root.path(), "fail/webkit/files_tab.zip");

        prune(root.path(), false).expect("pruning");

        assert!(success.exists(), "a plain run writes no passing evidence");
        assert!(!failure.exists());
    }

    #[test]
    fn pruning_a_missing_root_is_not_an_error() {
        let root = tempfile::tempdir().expect("tempdir");
        prune(root.path(), true).expect("pruning");
    }

    #[test]
    fn the_report_names_png_parent_directories_once() {
        let root = tempfile::tempdir().expect("tempdir");
        write(root.path(), "success/chromium/files_tab.png");
        write(root.path(), "success/chromium/files_tab.zip");
        write(root.path(), "success/chromium/terminal_touch.png");
        write(root.path(), "success/webkit/files_tab.png");
        write(root.path(), "fail/webkit/files_tab.zip");

        let report = report(root.path(), true).expect("report");

        assert_eq!(
            report,
            format!(
                "evidence: 2 directories under {}\n  success/chromium\n  success/webkit",
                root.path().join(ARTIFACT_ROOT).display()
            )
        );
    }

    #[test]
    fn an_empty_root_reports_that_nothing_was_written() {
        let root = tempfile::tempdir().expect("tempdir");
        let report = report(root.path(), false).expect("report");
        assert!(report.starts_with("evidence: none written under"));
    }

    #[test]
    fn a_plain_report_excludes_preserved_success_evidence() {
        let root = tempfile::tempdir().expect("tempdir");
        write(root.path(), "success/chromium/files_tab.png");

        assert_eq!(
            report(root.path(), false).expect("report"),
            format!(
                "evidence: none written under {}",
                root.path().join(ARTIFACT_ROOT).display()
            )
        );
    }
}
