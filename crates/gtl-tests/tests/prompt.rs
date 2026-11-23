use std::{
    fs,
    os::unix::fs::DirBuilderExt as _,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use assert_cmd::Command;

use crate::common;

fn prompt(directory: &Path) -> Command {
    let mut command = Command::new(common::cli_binary());
    command
        .args(["prompt", "--deadline-ms", "10000"])
        .current_dir(directory);
    command
}

fn git(directory: &Path, arguments: &[&str]) -> Result<()> {
    let status = std::process::Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .status()
        .with_context(|| format!("run git {arguments:?}"))?;
    anyhow::ensure!(status.success(), "git {arguments:?} failed");
    Ok(())
}

fn init_repository(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    git(path, &["init", "--template=", "-b", "trunk"])?;
    git(path, &["config", "user.name", "Example"])?;
    git(path, &["config", "user.email", "example@example.invalid"])?;
    git(path, &["config", "commit.gpgsign", "false"])?;
    fs::write(path.join("base.txt"), "base\n")?;
    git(path, &["add", "."])?;
    git(path, &["commit", "-m", "base"])
}

#[test]
fn prints_changes_and_commits_ahead_for_managed_and_unmanaged_repositories() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let remote = directory.path().join("remote.git");
    git(
        directory.path(),
        &["init", "--bare", "--template=", "remote.git"],
    )?;
    let managed = directory.path().join("managed");
    init_repository(&managed)?;
    git(
        &managed,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    )?;
    git(&managed, &["push", "-q", "-u", "origin", "trunk"])?;
    let nested = managed.join("src");
    fs::create_dir(&nested)?;
    let unmanaged = directory.path().join("unmanaged");
    init_repository(&unmanaged)?;
    let _server = common::ServerHarness::start(None, Some(&managed))?;

    prompt(&nested).assert().success().stdout("").stderr("");

    fs::write(managed.join("base.txt"), "edited\n")?;
    fs::write(managed.join("new.txt"), "new\n")?;
    git(&managed, &["commit", "-q", "--allow-empty", "-m", "ahead"])?;
    prompt(&nested)
        .assert()
        .success()
        .stdout("!?⇡1\n")
        .stderr("");

    fs::write(unmanaged.join("new.txt"), "new\n")?;
    prompt(&unmanaged)
        .assert()
        .success()
        .stdout("?\n")
        .stderr("");

    prompt(directory.path())
        .assert()
        .code(3)
        .stdout("")
        .stderr("");
    Ok(())
}

#[test]
fn prints_nothing_when_gtl_server_is_missing_or_does_not_answer() -> Result<()> {
    let repository = tempfile::tempdir()?;
    init_repository(repository.path())?;

    let missing = tempfile::tempdir()?;
    prompt(repository.path())
        .env("MIMUX_RUNTIME_DIR", missing.path())
        .assert()
        .code(4)
        .stdout("")
        .stderr("");

    let hung = tempfile::tempdir()?;
    let runtime = hung.path().join("runtime");
    let port = mimux_local_transport::ConfiguredServerPort::DEFAULT;
    let socket = mimux_local_transport::LocalEndpoint::from_runtime_directory(&runtime, port)?;
    fs::DirBuilder::new().recursive(true).mode(0o700).create(
        socket
            .path()
            .parent()
            .context("the socket has a directory")?,
    )?;
    let _listener = std::os::unix::net::UnixListener::bind(socket.path())?;
    let started = Instant::now();
    Command::new(common::cli_binary())
        .args(["prompt", "--deadline-ms", "100"])
        .current_dir(repository.path())
        .env("MIMUX_RUNTIME_DIR", &runtime)
        .env("MIMUX_PORT", port.to_string())
        .assert()
        .code(4)
        .stdout("")
        .stderr("");
    assert!(
        started.elapsed() < Duration::from_millis(900),
        "the deadline must end the wait before the client's 1 s connect timeout"
    );
    Ok(())
}
