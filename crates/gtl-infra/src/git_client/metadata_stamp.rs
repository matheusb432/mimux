use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read as _,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

use gix::bstr::ByteSlice as _;

/// File metadata of the Git state behind a status: `HEAD`, the index, configuration, packed
/// refs, the checked-out branch, and the given loose references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryMetadataStamp(Vec<(PathBuf, Option<FileStamp>)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    entry: FileMetadataStamp,
    target: Option<FileMetadataStamp>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileMetadataStamp {
    modified: Option<SystemTime>,
    length: u64,
    #[cfg(unix)]
    inode: u64,
}

impl RepositoryMetadataStamp {
    /// Allows reusing divergence between immutable commit IDs while this stamp stays current.
    /// Repositories overriding commit parentage must instead run Git's traversal again.
    #[must_use]
    pub fn worktree_divergence_reuse(root: &Path) -> Option<Self> {
        if [
            "GIT_GRAFT_FILE",
            "GIT_SHALLOW_FILE",
            "GIT_REPLACE_REF_BASE",
            "GIT_DIR",
            "GIT_COMMON_DIR",
            "GIT_NAMESPACE",
        ]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some())
        {
            return None;
        }
        let dot_git = root.join(".git");
        let (git_dir, common_dir) = git_directories(root, &dot_git)?;
        let overrides = [
            common_dir.join("shallow"),
            common_dir.join("info/grafts"),
            common_dir.join("refs/replace"),
            common_dir.join("reftable"),
        ];
        let packed = common_dir.join("packed-refs");
        let stamp = Self::from_paths(
            [
                dot_git,
                git_dir.join("commondir"),
                packed.clone(),
                common_dir.clone(),
                common_dir.join("info"),
                common_dir.join("refs"),
            ]
            .into_iter()
            .chain(overrides.iter().cloned()),
        );
        for path in overrides {
            match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) | Err(_) => return None,
            }
        }
        if !packed_references_allow_reuse(&packed) {
            return None;
        }
        stamp.is_current().then_some(stamp)
    }

    pub(super) fn configuration(repository: &gix::Repository) -> Self {
        let config = repository.config_snapshot();
        let mut paths = BTreeSet::from([
            repository.git_dir().join("HEAD"),
            repository.git_dir().join("config"),
            repository.git_dir().join("config.worktree"),
            repository.common_dir().join("config"),
            repository.common_dir().join("info/exclude"),
        ]);
        for source in [
            gix::config::Source::GitInstallation,
            gix::config::Source::System,
            gix::config::Source::Git,
            gix::config::Source::User,
        ] {
            paths.extend(source.storage_location(&mut |name| std::env::var_os(name)));
        }
        for section in config.plumbing().sections() {
            paths.extend(section.meta().path.clone());
        }
        for section in ["include", "includeIf"].into_iter().flat_map(|name| {
            config
                .plumbing()
                .sections_by_name(name)
                .into_iter()
                .flatten()
        }) {
            for value in section.values("path") {
                paths.extend(included_configuration_path(
                    value.as_bstr(),
                    section.meta().path.as_deref(),
                ));
            }
        }
        paths.extend(config.trusted_path("core.excludesFile").ok().flatten());
        paths.extend(config.trusted_path("core.attributesFile").ok().flatten());
        if let Some(global) = gix::config::Source::Git.storage_location(&mut |name| {
            if name == "GIT_CONFIG_GLOBAL" {
                None
            } else {
                std::env::var_os(name)
            }
        }) && let Some(directory) = global.parent()
        {
            paths.insert(directory.join("ignore"));
            paths.insert(directory.join("attributes"));
        }
        Self::from_paths(paths)
    }

    pub(crate) fn configuration_for_root(root: &Path) -> Self {
        const ROOTS_MAX: usize = 256;
        static SOURCES: OnceLock<Mutex<BTreeMap<PathBuf, RepositoryMetadataStamp>>> =
            OnceLock::new();
        let mut sources = SOURCES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(stamp) = sources.get(root).filter(|stamp| stamp.is_current()) {
            return stamp.clone();
        }
        let stamp = gix::open(root).map_or_else(
            |_| Self::from_paths([root.join(".git")]),
            |repository| Self::configuration(&repository),
        );
        if sources.len() >= ROOTS_MAX {
            sources.pop_first();
        }
        sources.insert(root.to_path_buf(), stamp.clone());
        stamp
    }

    /// Reads the stamp of the worktree at `root`; `references` are paths such as `refs/heads/main`,
    /// and a symbolic one, such as `refs/remotes/origin/HEAD`, also stamps the reference it names.
    #[must_use]
    pub fn read<'reference>(
        root: &Path,
        references: impl IntoIterator<Item = &'reference str>,
    ) -> Self {
        let dot_git = root.join(".git");
        let Some((git_dir, common_dir)) = git_directories(root, &dot_git) else {
            return Self::from_paths([dot_git]);
        };
        let head = head_reference(&git_dir).map(|reference| common_dir.join(reference));
        Self::from_paths(
            [
                dot_git,
                git_dir.join("HEAD"),
                git_dir.join("index"),
                git_dir.join("config.worktree"),
                common_dir.join("config"),
                common_dir.join("packed-refs"),
                common_dir.join("shallow"),
                common_dir.join("info/grafts"),
                common_dir.join("refs/replace"),
            ]
            .into_iter()
            .chain(
                Self::configuration_for_root(root)
                    .0
                    .into_iter()
                    .map(|(path, _)| path),
            )
            .chain(head)
            .chain(
                references
                    .into_iter()
                    .filter(|reference| reference.starts_with("refs/") && !reference.contains(".."))
                    .flat_map(|reference| {
                        let path = common_dir.join(reference);
                        let target = symbolic_target(&path).map(|target| common_dir.join(target));
                        std::iter::once(path).chain(target)
                    }),
            ),
        )
    }

    /// Whether every stamped file still has the metadata it had when read.
    #[must_use]
    pub fn is_current(&self) -> bool {
        self.0
            .iter()
            .all(|(path, stamp)| file_stamp(path) == *stamp)
    }

    pub(crate) fn from_paths(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        Self(
            paths
                .into_iter()
                .map(|path| {
                    let stamp = file_stamp(&path);
                    (path, stamp)
                })
                .collect(),
        )
    }
}

fn packed_references_allow_reuse(path: &Path) -> bool {
    const BYTES_MAX: u64 = 1024 * 1024;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return error.kind() == std::io::ErrorKind::NotFound,
    };
    let mut contents = String::new();
    if file
        .take(BYTES_MAX + 1)
        .read_to_string(&mut contents)
        .is_err()
        || contents.len() as u64 > BYTES_MAX
    {
        return false;
    }
    !contents.lines().any(|line| {
        line.split_ascii_whitespace()
            .nth(1)
            .is_some_and(|reference| reference.starts_with("refs/replace/"))
    })
}

fn included_configuration_path(value: &gix::bstr::BStr, source: Option<&Path>) -> Option<PathBuf> {
    let path = gix::path::from_bstr(value).ok()?.into_owned();
    if let Ok(relative) = path.strip_prefix("~/") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(relative))
    } else if path.is_absolute() {
        Some(path)
    } else {
        source.and_then(Path::parent).map(|base| base.join(path))
    }
}

fn git_directories(root: &Path, dot_git: &Path) -> Option<(PathBuf, PathBuf)> {
    let git_dir = if dot_git.is_dir() {
        dot_git.to_path_buf()
    } else {
        let link = std::fs::read_to_string(dot_git).ok()?;
        root.join(link.strip_prefix("gitdir:")?.trim())
    };
    let common_dir = std::fs::read_to_string(git_dir.join("commondir"))
        .map_or_else(|_| git_dir.clone(), |common| git_dir.join(common.trim()));
    Some((git_dir, common_dir))
}

fn head_reference(git_dir: &Path) -> Option<String> {
    symbolic_target(&git_dir.join("HEAD"))
}

/// The reference a loose symbolic reference file names; packed references are never symbolic.
fn symbolic_target(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let reference = content.strip_prefix("ref:")?.trim();
    (reference.starts_with("refs/") && !reference.contains("..")).then(|| reference.to_owned())
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    Some(FileStamp {
        entry: FileMetadataStamp::from_metadata(&metadata),
        target: if metadata.file_type().is_symlink() {
            std::fs::metadata(path)
                .ok()
                .map(|target| FileMetadataStamp::from_metadata(&target))
        } else {
            None
        },
    })
}

impl FileMetadataStamp {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        Self {
            modified: metadata.modified().ok(),
            length: metadata.len(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TestRepository;

    #[test]
    fn divergence_reuse_rejects_parentage_overrides_and_detects_transient_changes()
    -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write("file", "initial");
        repository.commit_all("initial");
        let root = repository.path();
        for relative in ["shallow", "info/grafts", "refs/replace"] {
            let stamp = RepositoryMetadataStamp::worktree_divergence_reuse(root).unwrap();
            let path = root.join(".git").join(relative);
            if relative == "refs/replace" {
                std::fs::create_dir(&path)?;
            } else {
                std::fs::write(&path, "override\n")?;
            }
            assert!(RepositoryMetadataStamp::worktree_divergence_reuse(root).is_none());
            if relative == "refs/replace" {
                std::fs::remove_dir(path)?;
            } else {
                std::fs::remove_file(path)?;
            }
            assert!(!stamp.is_current(), "transient {relative}");
            assert!(RepositoryMetadataStamp::worktree_divergence_reuse(root).is_some());
        }
        let head = repository.git(&["rev-parse", "HEAD"]);
        std::fs::write(
            root.join(".git/packed-refs"),
            format!("{head} refs/replace/{head}\n"),
        )?;
        assert!(RepositoryMetadataStamp::worktree_divergence_reuse(root).is_none());
        std::fs::write(root.join(".git/packed-refs"), vec![b'#'; 1024 * 1024 + 1])?;
        assert!(RepositoryMetadataStamp::worktree_divergence_reuse(root).is_none());
        Ok(())
    }

    #[test]
    fn graph_override_changes_invalidate_repository_metadata() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write("file", "initial");
        repository.commit_all("initial");
        for relative in ["shallow", "info/grafts", "refs/replace"] {
            let path = repository.path().join(".git").join(relative);
            let stamp = RepositoryMetadataStamp::read(repository.path(), []);
            if relative == "refs/replace" {
                std::fs::create_dir(&path)?;
            } else {
                std::fs::write(&path, "graph override\n")?;
            }
            assert!(!stamp.is_current(), "{relative} creation");
            let stamp = RepositoryMetadataStamp::read(repository.path(), []);
            if relative == "refs/replace" {
                std::fs::remove_dir(&path)?;
            } else {
                std::fs::remove_file(&path)?;
            }
            assert!(!stamp.is_current(), "{relative} removal");
        }
        Ok(())
    }

    #[test]
    fn a_symbolic_reference_also_stamps_the_branch_it_names() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TestRepository::init(directory.path().join("repository"));
        repository.write("file", "initial");
        repository.commit_all("initial");
        repository.add_bare_origin(directory.path().join("origin.git"));
        repository.git(&["remote", "set-head", "origin", "main"]);
        repository.write("file", "ahead");
        repository.commit_all("ahead");
        let stamp = RepositoryMetadataStamp::read(repository.path(), ["refs/remotes/origin/HEAD"]);
        assert!(stamp.is_current());
        repository.git(&["push", "-q"]);
        assert!(!stamp.is_current());
    }

    #[test]
    fn git_operations_change_the_stamp_and_worktree_edits_do_not() {
        let directory = tempfile::tempdir().unwrap();
        let repository = TestRepository::init(directory.path().join("repository"));
        repository.write("file", "initial");
        repository.commit_all("initial");
        repository.add_bare_origin(directory.path().join("origin.git"));
        let read =
            || RepositoryMetadataStamp::read(repository.path(), ["refs/remotes/origin/main"]);

        let stamp = read();
        repository.write("file", "edited");
        assert!(stamp.is_current());
        for operation in [
            &["add", "file"][..],
            &["commit", "-qm", "edit"],
            &["push", "-q"],
            &["checkout", "-qb", "feature"],
            &["branch", "--set-upstream-to", "origin/main"],
        ] {
            let stamp = read();
            repository.git(operation);
            assert!(!stamp.is_current(), "{operation:?}");
        }
        let linked = directory.path().join("linked");
        repository.git(&["worktree", "add", "-q", linked.to_str().unwrap(), "main"]);
        let linked = TestRepository::open(linked);
        let stamp = RepositoryMetadataStamp::read(linked.path(), []);
        linked.write("file", "linked edit");
        linked.git(&["commit", "-qam", "linked"]);
        assert!(!stamp.is_current());
    }
}
