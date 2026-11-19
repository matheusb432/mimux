use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Context as _, Result};

use self::precompress::{BROTLI_SUFFIX, CompressionEffort, ZSTD_SUFFIX};
use crate::task::{self, Step};

mod precompress;

/// Where the server embeds the built client from.
const EMBEDDED_CLIENT_DIRECTORY: &str = "crates/mimux-server/browser-dist";
/// Where Trunk writes the client before it is promoted into the embedded directory. It is build
/// output, so it stays out of `.artifacts/`, which landing a worktree moves into the main checkout.
const STAGED_CLIENT_DIRECTORY: &str = "target/client-dist";
/// The effort that produced the embedded encodings, which identical content cannot reveal.
const ENCODING_EFFORT_RECORD: &str = "target/client-dist-encoding-effort";

/// Whether the server has a built client to embed, which its tests serve. `trunk serve` leaves the
/// shell uncompressed; a client build leaves only its encodings.
pub(crate) fn is_built(root: &Path) -> bool {
    let directory = root.join(EMBEDDED_CLIENT_DIRECTORY);
    directory.join("index.html").is_file()
        || directory
            .join(suffixed(OsStr::new("index.html"), ZSTD_SUFFIX))
            .is_file()
}

pub(crate) fn build(root: &Path, arguments: &[String]) -> Result<()> {
    let staged = root.join(STAGED_CLIENT_DIRECTORY);
    let mut args = vec![
        "--config".to_owned(),
        "crates/mimux-browser/Trunk.toml".to_owned(),
        "build".to_owned(),
    ];
    args.extend_from_slice(arguments);
    args.extend(["--dist".to_owned(), staged.display().to_string()]);
    task::run(
        &Step {
            label: "build client".into(),
            program: "trunk".into(),
            args,
            env_overrides: vec![("NO_COLOR", "true".into())],
        },
        root,
    )?;
    let effort = CompressionEffort::from_trunk_arguments(arguments);
    let effort_record = root.join(ENCODING_EFFORT_RECORD);
    let reuse_encodings = precompress::recorded_effort(&effort_record) == Some(effort);
    let mut pending = Vec::new();
    promote(
        &staged,
        &root.join(EMBEDDED_CLIENT_DIRECTORY),
        reuse_encodings,
        &mut pending,
    )
    .context("promoting the built client")?;
    if !pending.is_empty() {
        precompress::clear_recorded_effort(&effort_record)?;
        encode_all(pending, effort).context("precompressing the built client")?;
    }
    precompress::record_effort(&effort_record, effort)?;
    restore_gitkeep(root)
}

/// A compressible file whose embedded encodings are missing or stale.
struct PendingEncoding {
    source: PathBuf,
    brotli: PathBuf,
    zstd: PathBuf,
}

/// Mirrors the staged client into the embedded directory, replacing each compressible file with
/// its encodings, which `pending` collects for writing unless `reuse_encodings` lets current ones
/// stay. rust-embed tracks these files, so identical output must retain its modification time.
fn promote(
    staged: &Path,
    destination: &Path,
    reuse_encodings: bool,
    pending: &mut Vec<PendingEncoding>,
) -> Result<()> {
    fs::create_dir_all(destination)?;
    let mut promoted_names = HashSet::<OsString>::new();
    for entry in fs::read_dir(staged)? {
        let entry = entry?;
        let name = entry.file_name();
        let target = destination.join(&name);
        if entry.file_type()?.is_dir() {
            if target.is_file() {
                fs::remove_file(&target)?;
            }
            promote(&entry.path(), &target, reuse_encodings, pending)?;
            promoted_names.insert(name);
            continue;
        }
        let contents = fs::read(entry.path())?;
        if precompress::is_compressible(&entry.path()) {
            let brotli_name = suffixed(&name, BROTLI_SUFFIX);
            let zstd_name = suffixed(&name, ZSTD_SUFFIX);
            let brotli = destination.join(&brotli_name);
            let zstd = destination.join(&zstd_name);
            let is_current = reuse_encodings
                && brotli.is_file()
                && zstd.is_file()
                && precompress::zstd_holds(&fs::read(&zstd)?, &contents);
            if !is_current {
                pending.push(PendingEncoding {
                    source: entry.path(),
                    brotli,
                    zstd,
                });
            }
            promoted_names.extend([brotli_name, zstd_name]);
        } else {
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            if !target.is_file() || fs::read(&target)? != contents {
                fs::write(&target, contents)?;
            }
            promoted_names.insert(name);
        }
    }
    for entry in fs::read_dir(destination)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".gitkeep" || promoted_names.contains(&name) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

/// Shares pending files across workers; the release wasm's brotli pass bounds the wall time.
fn encode_all(pending: Vec<PendingEncoding>, effort: CompressionEffort) -> Result<()> {
    let worker_count = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(pending.len());
    let queue = Mutex::new(pending.into_iter());
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..worker_count)
            .map(|_| scope.spawn(|| encode_queued(&queue, effort)))
            .collect();
        workers.into_iter().try_for_each(|worker| {
            worker
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    })
}

fn encode_queued(
    queue: &Mutex<impl Iterator<Item = PendingEncoding>>,
    effort: CompressionEffort,
) -> Result<()> {
    loop {
        let next = queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next();
        let Some(file) = next else {
            return Ok(());
        };
        write_encodings(&file, effort)
            .with_context(|| format!("encoding {}", file.source.display()))?;
    }
}

fn write_encodings(file: &PendingEncoding, effort: CompressionEffort) -> Result<()> {
    let encodings = precompress::encode(&fs::read(&file.source)?, effort)?;
    for target in [&file.brotli, &file.zstd] {
        if target.is_dir() {
            fs::remove_dir_all(target)?;
        }
    }
    fs::write(&file.brotli, encodings.brotli)?;
    fs::write(&file.zstd, encodings.zstd)?;
    Ok(())
}

fn suffixed(name: &OsStr, suffix: &str) -> OsString {
    let mut suffixed = name.to_owned();
    suffixed.push(suffix);
    suffixed
}

pub(crate) fn serve_step(release: bool, port: u16) -> Step {
    let mut arguments = vec![
        "--config".to_owned(),
        "crates/mimux-browser/Trunk.toml".to_owned(),
        "serve".to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ];
    if release {
        arguments.push("--release".to_owned());
    }
    Step {
        label: "serve client with Trunk".into(),
        program: "trunk".into(),
        args: arguments,
        env_overrides: vec![("NO_COLOR", "true".into())],
    }
}

pub(crate) fn restore_gitkeep(root: &Path) -> Result<()> {
    let path = root.join(EMBEDDED_CLIENT_DIRECTORY).join(".gitkeep");
    match fs::File::create_new(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error.into()),
    }
}
