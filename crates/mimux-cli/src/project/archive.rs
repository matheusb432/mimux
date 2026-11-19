//! Writes project archives: a gitignore-aware walk of a project's directory into tar+zstd, and
//! the plain tar that holds a full export's per-project archives.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use ignore::WalkBuilder;
use mimux_models::ProjectArchiveCompressionLevel;

/// The files of a project's working tree an archive takes, and their total size.
pub(crate) struct CollectedFiles {
    paths: Vec<PathBuf>,
    pub(crate) input_size_bytes: u64,
}

impl CollectedFiles {
    pub(crate) const fn file_count(&self) -> usize {
        self.paths.len()
    }
}

/// Walks `target` honoring its ignore files, keeping hidden files, leaving out `.git`,
/// symbolic links, and `output`.
pub(crate) fn collect_files(target: &Path, output: &Path) -> Result<CollectedFiles> {
    let mut paths = Vec::new();
    let mut input_size_bytes = 0_u64;
    let walker = WalkBuilder::new(target)
        .standard_filters(true)
        .hidden(false)
        .follow_links(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build();
    for result in walker {
        let entry = result.context("walking the working tree")?;
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_file())
        {
            continue;
        }
        if entry.path() == output {
            continue;
        }
        let metadata = entry
            .metadata()
            .with_context(|| format!("inspecting {}", entry.path().display()))?;
        input_size_bytes = input_size_bytes.saturating_add(metadata.len());
        paths.push(entry.into_path());
    }
    Ok(CollectedFiles {
        paths,
        input_size_bytes,
    })
}

/// Writes `files`, named relative to `target`, and optionally `target`'s `.git`, as tar+zstd
/// to `output`, replacing it only once the archive is complete.
pub(crate) fn write_project_archive(
    output: &Path,
    files: &CollectedFiles,
    target: &Path,
    include_git: bool,
    level: ProjectArchiveCompressionLevel,
) -> Result<()> {
    atomic_write(output, |file| {
        let encoder = compression_encoder(file, files.input_size_bytes, include_git, level)?;
        let buffer = BufWriter::with_capacity(
            zstd::stream::write::Encoder::<File>::recommended_input_size(),
            encoder,
        );
        let mut tar = tar::Builder::new(buffer);
        for disk in &files.paths {
            let relative = disk
                .strip_prefix(target)
                .with_context(|| format!("{} is outside {}", disk.display(), target.display()))?;
            let mut file = open_archive_file(disk)?;
            tar.append_file(relative, &mut file)
                .with_context(|| format!("adding {}", disk.display()))?;
        }
        if include_git {
            append_git(&mut tar, target)?;
        }
        let encoder = tar
            .into_inner()
            .context("finalizing tar")?
            .into_inner()
            .map_err(io::IntoInnerError::into_error)
            .context("flushing tar buffer")?;
        encoder.finish().context("finalizing zstd stream")
    })
}

/// Writes a plain tar of `members`, each a file on disk and its name in the tar.
pub(crate) fn write_outer_tar(output: &Path, members: &[(PathBuf, PathBuf)]) -> Result<()> {
    atomic_write(output, |file| {
        let mut tar = tar::Builder::new(file);
        for (disk, name) in members {
            tar.append_path_with_name(disk, name)
                .with_context(|| format!("packing {}", name.display()))?;
        }
        tar.into_inner().context("finalizing outer tar")
    })
}

fn compression_encoder<Writer: Write>(
    writer: Writer,
    input_size_bytes: u64,
    include_git: bool,
    level: ProjectArchiveCompressionLevel,
) -> Result<zstd::stream::write::Encoder<'static, Writer>> {
    use zstd::zstd_safe::CParameter;

    const WORKERS_MAX: usize = 4;
    const PARALLEL_INPUT_BYTES_MIN: u64 = 16 * 1024 * 1024;
    const HIGH_LEVEL_MIN: i32 = 19;
    const HIGH_LEVEL_CHAIN_LOG_MAX: u32 = 21;
    const HIGH_LEVEL_HASH_LOG_MAX: u32 = 20;

    let mut encoder = zstd::stream::write::Encoder::new(writer, level.value())
        .context("initializing zstd encoder")?;
    encoder
        .include_checksum(true)
        .context("enabling zstd checksums")?;
    // Git history is not counted in the input size, so an archive that carries it counts as large.
    if include_git || input_size_bytes >= PARALLEL_INPUT_BYTES_MIN {
        let workers =
            std::thread::available_parallelism().map_or(1, |count| count.get().min(WORKERS_MAX));
        encoder
            .multithread(u32::try_from(workers).unwrap_or(1))
            .context("enabling zstd multithreading")?;
    }
    if level.value() >= HIGH_LEVEL_MIN {
        // Bounds each worker's match tables, which the highest levels size for far larger inputs.
        encoder
            .set_parameter(CParameter::ChainLog(HIGH_LEVEL_CHAIN_LOG_MAX))
            .context("setting compression chain table size")?;
        encoder
            .set_parameter(CParameter::HashLog(HIGH_LEVEL_HASH_LOG_MAX))
            .context("setting compression hash table size")?;
    }
    Ok(encoder)
}

fn open_archive_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        // Rejects a file replaced by a link since the walk, and a FIFO, without blocking on it.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    if !file
        .metadata()
        .with_context(|| format!("inspecting {}", path.display()))?
        .is_file()
    {
        bail!("{} is not a regular file", path.display());
    }
    Ok(file)
}

fn append_git<Writer: Write>(tar: &mut tar::Builder<Writer>, target: &Path) -> Result<()> {
    tar.follow_symlinks(false);
    let git = target.join(".git");
    match std::fs::symlink_metadata(&git) {
        Ok(metadata) if metadata.file_type().is_symlink() => bail!(".git is a symbolic link"),
        Ok(metadata) if metadata.is_dir() => tar
            .append_dir_all(".git", &git)
            .context("appending .git history"),
        Ok(metadata) if metadata.is_file() => {
            let mut file = open_archive_file(&git).context("opening .git pointer file")?;
            tar.append_file(".git", &mut file)
                .context("appending .git pointer")
        }
        Ok(_) => bail!(".git is not a regular file or directory"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("inspecting .git history"),
    }
}

/// Builds the file at a fresh temporary path beside `path` and renames it over `path`, removing
/// the temporary file when building fails.
fn atomic_write(path: &Path, build: impl FnOnce(File) -> Result<File>) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating parent directory {}", parent.display()))?;
    }
    let temporary = temporary_path(path);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .with_context(|| format!("creating {}", temporary.display()))?;
    let result = build(file).and_then(|file| {
        file.sync_all()
            .with_context(|| format!("flushing {}", temporary.display()))?;
        std::fs::rename(&temporary, path)
            .with_context(|| format!("renaming {} to {}", temporary.display(), path.display()))
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

fn temporary_path(path: &Path) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let mut value = path.as_os_str().to_os_string();
    value.push(format!(".tmp-{}-{nonce}", std::process::id()));
    value.into()
}

/// A size in binary units, for progress and reports.
#[expect(
    clippy::cast_precision_loss,
    reason = "display-only rounding; the loss past 2^53 bytes never shows at one decimal"
)]
pub(crate) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, io::Read as _};

    use super::*;

    fn read_archive(path: &Path) -> BTreeMap<PathBuf, (Vec<u8>, u32)> {
        let decoder = zstd::stream::read::Decoder::new(File::open(path).unwrap()).unwrap();
        tar::Archive::new(decoder)
            .entries()
            .unwrap()
            .map(|entry| {
                let mut entry = entry.unwrap();
                let path = entry.path().unwrap().into_owned();
                let mut contents = Vec::new();
                entry.read_to_end(&mut contents).unwrap();
                (path, (contents, entry.header().mode().unwrap()))
            })
            .collect()
    }

    fn level(value: i32) -> ProjectArchiveCompressionLevel {
        ProjectArchiveCompressionLevel::try_new(value).unwrap()
    }

    #[test]
    fn human_size_uses_binary_units() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(1024 * 1024), "1.0 MiB");
    }

    #[cfg(unix)]
    #[test]
    fn archive_honors_ignore_files_keeps_modes_and_takes_git_on_request() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("project");
        let output = target.join("export.tar.zst");
        std::fs::create_dir_all(target.join(".git")).unwrap();
        std::fs::create_dir_all(target.join("ignored")).unwrap();
        std::fs::create_dir_all(target.join("src")).unwrap();
        std::fs::write(target.join(".git/HEAD"), b"ref: refs/heads/main\n").unwrap();
        std::fs::write(target.join(".gitignore"), b"ignored/\n*.log\n").unwrap();
        std::fs::write(target.join("ignored/cache"), b"skip").unwrap();
        std::fs::write(target.join("debug.log"), b"skip").unwrap();
        std::fs::write(target.join(".hidden"), b"include").unwrap();
        std::fs::write(&output, b"old archive").unwrap();
        let script = PathBuf::from("src").join("long-name-".repeat(15));
        std::fs::write(target.join(&script), b"source").unwrap();
        std::fs::set_permissions(target.join(&script), std::fs::Permissions::from_mode(0o751))
            .unwrap();
        std::os::unix::fs::symlink(".hidden", target.join("symlink")).unwrap();

        for include_git in [false, true] {
            let files = collect_files(&target, &output).unwrap();
            write_project_archive(&output, &files, &target, include_git, level(3)).unwrap();

            let contents = read_archive(&output);
            assert_eq!(contents[&script].0, b"source");
            assert_eq!(contents[&script].1 & 0o7777, 0o751);
            assert_eq!(contents[Path::new(".hidden")].0, b"include");
            assert!(contents.contains_key(Path::new(".gitignore")));
            assert_eq!(contents.contains_key(Path::new(".git/HEAD")), include_git);
            for absent in ["export.tar.zst", "debug.log", "ignored/cache", "symlink"] {
                assert!(!contents.contains_key(Path::new(absent)), "{absent}");
            }
        }
    }

    #[test]
    fn high_levels_archive_an_empty_directory_and_repeated_content() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("project");
        let output = directory.path().join("export.tar.zst");
        std::fs::create_dir(&target).unwrap();
        let files = collect_files(&target, &output).unwrap();
        write_project_archive(&output, &files, &target, false, level(22)).unwrap();
        assert!(read_archive(&output).is_empty());

        let mut contents = vec![0_u8; 2 * 1024 * 1024];
        let mut random = 0x1234_5678_u32;
        for byte in &mut contents {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            *byte = random.to_le_bytes()[0];
        }
        for name in ["first", "second", "third"] {
            std::fs::write(target.join(name), &contents).unwrap();
        }
        let files = collect_files(&target, &output).unwrap();
        write_project_archive(&output, &files, &target, false, level(19)).unwrap();
        assert_eq!(read_archive(&output).len(), 3);
        assert!(output.metadata().unwrap().len() < 3 * 1024 * 1024);
    }

    #[test]
    fn a_failed_archive_keeps_the_existing_output_and_leaves_no_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("project");
        let output = directory.path().join("export.tar.zst");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("source"), b"source").unwrap();
        std::fs::write(&output, b"existing archive").unwrap();
        let files = collect_files(&target, &output).unwrap();
        std::fs::remove_file(target.join("source")).unwrap();

        assert!(write_project_archive(&output, &files, &target, false, level(3)).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), b"existing archive");
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn git_history_refuses_a_linked_git_directory() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("project");
        let victim = directory.path().join("victim");
        std::fs::create_dir(&target).unwrap();
        std::fs::create_dir(&victim).unwrap();
        std::os::unix::fs::symlink(&victim, target.join(".git")).unwrap();

        assert!(append_git(&mut tar::Builder::new(Vec::new()), &target).is_err());
    }
}
