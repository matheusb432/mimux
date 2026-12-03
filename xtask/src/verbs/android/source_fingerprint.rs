//! The fingerprint of the sources an Android build compiles: the files Git would track under each
//! workspace package the app depends on, and the workspace's build files, as they are on disk.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context as _, Result, bail};
use cargo_metadata::{DependencyKind, MetadataCommand, PackageId};

const APPLICATION_PACKAGE: &str = "mimux-android";
/// Files outside the packages that change what the build compiles or how.
const BUILD_FILES: [&str; 5] = [
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/config.toml",
    ".cargo/zig-cc.toml",
    "just/android.justfile",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceFingerprint(String);

impl SourceFingerprint {
    const LENGTH: usize = 12;

    pub(crate) fn from_checkout(root: &Path) -> Result<Self> {
        let mut paths = application_package_directories(root)?;
        paths.extend(BUILD_FILES.iter().map(PathBuf::from));
        Self::from_files(root, &paths)
    }

    /// Reads the fingerprint after the `+` of a version name, such as `0.1.0+0123456789ab`.
    pub(crate) fn from_version_name(version_name: &str) -> Option<Self> {
        let (_, fingerprint) = version_name.split_once('+')?;
        let valid = fingerprint.len() == Self::LENGTH
            && fingerprint
                .chars()
                .all(|character| character.is_ascii_digit() || ('a'..='f').contains(&character));
        valid.then(|| Self(fingerprint.to_owned()))
    }

    /// Hashes each file under `paths` that Git tracks or would track, relative to `root`, as
    /// its content is on disk, so uncommitted changes count and ignored build output does not.
    fn from_files(root: &Path, paths: &[PathBuf]) -> Result<Self> {
        let mut listing = Command::new("git");
        listing
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
            ])
            .args(paths)
            .current_dir(root);
        let listed = command_output(&mut listing, None)?;
        // A tracked file deleted on disk drops out, which changes the fingerprint as its removal
        // does.
        let files = listed
            .split('\0')
            .filter(|file| !file.is_empty() && root.join(file).is_file())
            .collect::<BTreeSet<_>>();
        if files.iter().any(|file| file.contains('\n')) {
            bail!(
                "a source file's name holds a line break, which git hash-object --stdin-paths cannot read"
            );
        }
        let mut file_list = String::new();
        for file in &files {
            file_list.push_str(file);
            file_list.push('\n');
        }
        let mut hashing = Command::new("git");
        hashing
            .args(["hash-object", "--no-filters", "--stdin-paths"])
            .current_dir(root);
        let object_ids = command_output(&mut hashing, Some(file_list))?;
        let mut manifest = String::new();
        for (file, object_id) in files.iter().zip(object_ids.lines()) {
            manifest.push_str(object_id);
            manifest.push(' ');
            manifest.push_str(file);
            manifest.push('\n');
        }
        let mut manifest_hashing = Command::new("git");
        manifest_hashing
            .args(["hash-object", "--stdin"])
            .current_dir(root);
        let manifest_id = command_output(&mut manifest_hashing, Some(manifest))?;
        let fingerprint = manifest_id
            .trim()
            .get(..Self::LENGTH)
            .context("git hash-object printed no object ID")?;
        Ok(Self(fingerprint.to_owned()))
    }
}

impl fmt::Display for SourceFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The directories, relative to `root`, of the app's package and every workspace or path package
/// it builds against on any target.
fn application_package_directories(root: &Path) -> Result<Vec<PathBuf>> {
    let metadata = MetadataCommand::new()
        .current_dir(root)
        .exec()
        .context("reading the workspace's Cargo metadata")?;
    let resolve = metadata
        .resolve
        .as_ref()
        .context("Cargo metadata has no dependency graph")?;
    let nodes = resolve
        .nodes
        .iter()
        .map(|node| (&node.id, node))
        .collect::<HashMap<&PackageId, _>>();
    let application = metadata
        .packages
        .iter()
        .find(|package| package.name.as_ref() == APPLICATION_PACKAGE)
        .with_context(|| format!("the workspace has no {APPLICATION_PACKAGE} package"))?;
    let mut reached = HashSet::from([&application.id]);
    let mut pending = vec![&application.id];
    while let Some(id) = pending.pop() {
        let node = nodes
            .get(id)
            .with_context(|| format!("Cargo metadata has no node for {id}"))?;
        for dependency in &node.deps {
            let built_against = dependency
                .dep_kinds
                .iter()
                .any(|kind| matches!(kind.kind, DependencyKind::Normal | DependencyKind::Build));
            if built_against && reached.insert(&dependency.pkg) {
                pending.push(&dependency.pkg);
            }
        }
    }
    let workspace_root = metadata.workspace_root.as_std_path();
    metadata
        .packages
        .iter()
        .filter(|package| package.source.is_none() && reached.contains(&package.id))
        .map(|package| {
            let directory = package
                .manifest_path
                .parent()
                .context("a package manifest has no directory")?
                .as_std_path();
            let relative = directory
                .strip_prefix(workspace_root)
                .with_context(|| format!("{} lies outside the workspace", directory.display()))?;
            Ok(if relative.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                relative.to_path_buf()
            })
        })
        .collect()
}

fn command_output(command: &mut Command, input: Option<String>) -> Result<String> {
    let description = format!("{command:?}");
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("{description} could not start"))?;
    // Git writes an object ID for each path it reads, so the input goes in from its own thread
    // while this one reads the output.
    let writer = input
        .zip(child.stdin.take())
        .map(|(input, mut stdin)| std::thread::spawn(move || stdin.write_all(input.as_bytes())));
    let output = child
        .wait_with_output()
        .with_context(|| format!("{description} did not finish"))?;
    if let Some(writer) = writer {
        writer
            .join()
            .map_err(|_| anyhow::anyhow!("writing to {description} panicked"))?
            .with_context(|| format!("writing to {description}"))?;
    }
    if !output.status.success() {
        bail!(
            "{description} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("{description} printed non-UTF-8 output"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn source_checkout() -> tempfile::TempDir {
        let checkout = tempfile::tempdir().unwrap();
        let status = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(checkout.path())
            .status()
            .unwrap();
        assert!(status.success());
        fs::create_dir_all(checkout.path().join("app/build")).unwrap();
        fs::write(checkout.path().join(".gitignore"), "build/\n").unwrap();
        fs::write(checkout.path().join("app/lib.rs"), "fn main() {}\n").unwrap();
        fs::write(checkout.path().join("app/build/output"), "first").unwrap();
        fs::write(checkout.path().join("elsewhere.rs"), "first").unwrap();
        checkout
    }

    fn fingerprint(checkout: &tempfile::TempDir) -> SourceFingerprint {
        SourceFingerprint::from_files(checkout.path(), &[PathBuf::from("app")]).unwrap()
    }

    #[test]
    fn the_fingerprint_follows_the_sources_on_disk_alone() {
        let checkout = source_checkout();
        let unchanged = fingerprint(&checkout);

        fs::write(checkout.path().join("app/build/output"), "second").unwrap();
        fs::write(checkout.path().join("elsewhere.rs"), "second").unwrap();
        assert_eq!(fingerprint(&checkout), unchanged);

        fs::write(checkout.path().join("app/lib.rs"), "fn main() { }\n").unwrap();
        let edited = fingerprint(&checkout);
        assert_ne!(edited, unchanged);

        fs::write(checkout.path().join("app/new.rs"), "").unwrap();
        assert_ne!(fingerprint(&checkout), edited);
    }

    #[test]
    fn the_version_name_carries_the_fingerprint_after_its_plus() {
        let fingerprint = SourceFingerprint::from_version_name("0.1.0+0123456789ab").unwrap();

        assert_eq!(fingerprint.to_string(), "0123456789ab");
        assert_eq!(SourceFingerprint::from_version_name("0.1.0"), None);
        assert_eq!(SourceFingerprint::from_version_name("0.1.0+0123"), None);
        assert_eq!(
            SourceFingerprint::from_version_name("0.1.0+0123456789AB"),
            None
        );
    }
}
