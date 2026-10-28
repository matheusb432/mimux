use std::{fs, io::ErrorKind, path::Path};

use anyhow::{Context as _, Result};

use crate::task::{self, Step};

/// Where the server embeds the built client from.
const EMBEDDED_CLIENT_DIRECTORY: &str = "crates/mimux-server/browser-dist";

/// Whether the server has a built client to embed, which its tests serve.
pub(crate) fn is_built(root: &Path) -> bool {
    root.join(EMBEDDED_CLIENT_DIRECTORY)
        .join("index.html")
        .is_file()
}

pub(crate) fn build(root: &Path, arguments: &[String]) -> Result<()> {
    let staged = root.join(".artifacts/client-dist");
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
    promote(&staged, &root.join(EMBEDDED_CLIENT_DIRECTORY))
        .context("promoting the built client")?;
    restore_gitkeep(root)
}

// rust-embed tracks these files. Identical output must retain its modification time.
fn promote(staged: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(staged)? {
        let entry = entry?;
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            if target.is_file() {
                fs::remove_file(&target)?;
            }
            promote(&entry.path(), &target)?;
        } else {
            let contents = fs::read(entry.path())?;
            if target.is_dir() {
                fs::remove_dir_all(&target)?;
            }
            if !target.is_file() || fs::read(&target)? != contents {
                fs::write(&target, contents)?;
            }
        }
    }
    for entry in fs::read_dir(destination)? {
        let entry = entry?;
        if entry.file_name() == ".gitkeep" || staged.join(entry.file_name()).exists() {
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
