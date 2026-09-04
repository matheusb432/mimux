use std::{collections::BTreeSet, fs, path::Path};

use anyhow::{Context as _, Result, ensure};
use mimux_wire::v1::ListDirectoryResponse;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

pub(super) const RUN_COUNT: u8 = 3;
pub(super) const CACHED_REQUEST_COUNT: u64 = 1_000;
const WORKLOAD_REVISION: &str = "project-gitignore-v2";
const SELF_IGNORED_DIRECTORY_COUNT: usize = 8;
const PROXY_IGNORED_DIRECTORY_COUNT: usize = 4;
const MIXED_DIRECTORY_COUNT: usize = 4;
const ORDINARY_DIRECTORY_COUNT: usize = 4;
const FILES_PER_IGNORED_DIRECTORY: usize = 512;
const DIRECTLY_IGNORED_FILE_COUNT: usize = 4_096;

pub(super) struct BenchmarkFixture {
    directory: TempDir,
}

impl BenchmarkFixture {
    pub(super) fn create() -> Result<Self> {
        let directory = tempfile::tempdir().context("creating the benchmark fixture root")?;
        let root = directory.path();
        fs::create_dir(root.join(".git")).context("creating the fixture Git marker")?;
        fs::write(root.join(".gitignore"), "directly-ignored/\n")
            .context("writing the fixture root ignore file")?;
        fs::write(root.join("visible.txt"), "visible\n")
            .context("writing the fixture visible file")?;

        let directly_ignored = root.join("directly-ignored");
        fs::create_dir(&directly_ignored).context("creating the directly ignored fixture")?;
        write_numbered_files(&directly_ignored, "ignored", DIRECTLY_IGNORED_FILE_COUNT)?;

        for index in 0..SELF_IGNORED_DIRECTORY_COUNT {
            let path = root.join(format!("self-ignored-{index:02}"));
            fs::create_dir(&path).context("creating a self-ignored fixture directory")?;
            fs::write(path.join(".gitignore"), "*\n")
                .context("writing a self-ignored fixture rule")?;
            write_numbered_files(&path, "ignored", FILES_PER_IGNORED_DIRECTORY)?;
        }

        for index in 0..PROXY_IGNORED_DIRECTORY_COUNT {
            let path = root.join(format!("proxy-ignored-{index:02}")).join("leaf");
            fs::create_dir_all(&path).context("creating a proxy-ignored fixture directory")?;
            fs::write(path.join(".gitignore"), "*\n")
                .context("writing a proxy-ignored fixture rule")?;
            write_numbered_files(&path, "ignored", FILES_PER_IGNORED_DIRECTORY)?;
        }

        for index in 0..MIXED_DIRECTORY_COUNT {
            let path = root.join(format!("mixed-{index:02}"));
            fs::create_dir(&path).context("creating a mixed fixture directory")?;
            fs::write(path.join(".gitignore"), "*\n!.gitignore\n!visible.txt\n")
                .context("writing a mixed fixture rule")?;
            write_numbered_files(&path, "ignored", FILES_PER_IGNORED_DIRECTORY)?;
            fs::write(path.join("visible.txt"), "visible\n")
                .context("writing a mixed fixture visible file")?;
        }

        for index in 0..ORDINARY_DIRECTORY_COUNT {
            let path = root.join(format!("ordinary-{index:02}"));
            fs::create_dir(&path).context("creating an ordinary fixture directory")?;
            fs::write(path.join("visible.txt"), "visible\n")
                .context("writing an ordinary fixture visible file")?;
        }

        Ok(Self { directory })
    }

    pub(super) fn path(&self) -> &Path {
        self.directory.path()
    }
}

fn write_numbered_files(directory: &Path, prefix: &str, count: usize) -> Result<()> {
    for index in 0..count {
        let path = directory.join(format!("{prefix}-{index:05}.txt"));
        fs::write(&path, b"x")
            .with_context(|| format!("writing benchmark fixture file {}", path.display()))?;
    }
    Ok(())
}

pub(super) fn inspect_response(response: &ListDirectoryResponse) -> Result<SemanticObservation> {
    let directory = response
        .directory
        .as_ref()
        .context("benchmark response omitted its directory listing")?;
    let mut names = directory
        .entries
        .iter()
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    names.sort_unstable();
    let expected = expected_entry_names();
    ensure!(
        names == expected,
        "directory listing mismatch; expected {expected:?}, received {names:?}"
    );
    Ok(SemanticObservation {
        root_entry_names: names,
    })
}

fn expected_entry_names() -> Vec<String> {
    let mut names = BTreeSet::from([".gitignore".to_owned(), "visible.txt".to_owned()]);
    for index in 0..MIXED_DIRECTORY_COUNT {
        names.insert(format!("mixed-{index:02}"));
    }
    for index in 0..ORDINARY_DIRECTORY_COUNT {
        names.insert(format!("ordinary-{index:02}"));
    }
    names.into_iter().collect()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct WorkloadManifest {
    revision: String,
    launches: u8,
    cached_requests_per_launch: u64,
    self_ignored_directories: usize,
    proxy_ignored_directories: usize,
    mixed_directories: usize,
    ordinary_directories: usize,
    files_per_ignored_directory: usize,
    directly_ignored_files: usize,
}

impl WorkloadManifest {
    pub(super) fn fixed() -> Self {
        Self {
            revision: WORKLOAD_REVISION.to_owned(),
            launches: RUN_COUNT,
            cached_requests_per_launch: CACHED_REQUEST_COUNT,
            self_ignored_directories: SELF_IGNORED_DIRECTORY_COUNT,
            proxy_ignored_directories: PROXY_IGNORED_DIRECTORY_COUNT,
            mixed_directories: MIXED_DIRECTORY_COUNT,
            ordinary_directories: ORDINARY_DIRECTORY_COUNT,
            files_per_ignored_directory: FILES_PER_IGNORED_DIRECTORY,
            directly_ignored_files: DIRECTLY_IGNORED_FILE_COUNT,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct SemanticObservation {
    root_entry_names: Vec<String>,
}
