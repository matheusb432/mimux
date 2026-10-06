use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_browser_benchmarks::app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed};

pub(super) struct Tmux {
    executable: PathBuf,
    socket: PathBuf,
}

impl Drop for Tmux {
    fn drop(&mut self) {
        let _ = status(
            Command::new(&self.executable)
                .arg("-S")
                .arg(&self.socket)
                .arg("kill-server")
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }
}

fn status(command: &mut Command) -> Result<ExitStatus> {
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    anyhow::bail!("benchmark tmux command timed out")
}

fn shell_quote(value: &Path) -> Result<String> {
    Ok(format!(
        "'{}'",
        value
            .to_str()
            .context("non-UTF-8 fixture path")?
            .replace('\'', "'\\''")
    ))
}

pub(super) fn create(workspace: &Path, terminals: usize) -> Result<(ServerOptions, Tmux)> {
    let executable = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join("tmux"))
        .find(|path| path.is_file())
        .context("the stream benchmark requires tmux")?;
    let socket = workspace.join("tmux.sock");
    let mut tmux = Tmux { executable, socket };
    let projects = (0..terminals)
        .map(|index| {
            let name = format!("stream-{index:02}");
            let path = workspace.join(&name);
            fs::create_dir(&path)?;
            let id = format!("S{}", char::from(b'A' + u8::try_from(index)?));
            Ok(TrackedProjectSeed::new(path, id, &name, &name))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut options = ServerOptions::tracked_profile(
        "Streams",
        projects,
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.stream_network = true;
    let fixture = options
        .multiplexer
        .as_ref()
        .context("missing multiplexer fixture")?
        .directory
        .path();
    let producer = workspace.join("producer.py");
    fs::write(&producer, include_str!("producer.py"))?;
    for index in 0..terminals {
        let name = format!("stream-{index:02}");
        let workload = if index > 0 && index <= 2 {
            "busy"
        } else {
            "idle"
        };
        let command = format!("exec python3 -u {} {workload}", shell_quote(&producer)?);
        let status = status(
            Command::new(&tmux.executable)
                .arg("-S")
                .arg(&tmux.socket)
                .args([
                    "-f",
                    "/dev/null",
                    "new-session",
                    "-d",
                    "-s",
                    &name,
                    "-x",
                    "80",
                    "-y",
                    "24",
                    &command,
                ])
                .env_remove("TMUX"),
        )?;
        ensure!(status.success(), "creating benchmark tmux session failed");
    }
    // Version-manager shims may stop resolving after the server isolates XDG configuration.
    let pid_path = workspace.join("tmux.pid");
    let result = status(
        Command::new(&tmux.executable)
            .arg("-S")
            .arg(&tmux.socket)
            .args(["display-message", "-p", "#{pid}"])
            .stdout(fs::File::create(&pid_path)?),
    )?;
    ensure!(result.success(), "resolving benchmark tmux process failed");
    let pid = fs::read_to_string(pid_path)?.trim().parse::<u32>()?;
    tmux.executable = fs::read_link(format!("/proc/{pid}/exe"))?;
    fs::write(
        fixture.join("tmux"),
        format!(
            "#!/bin/sh\nexec {} -S {} -f /dev/null \"$@\"\n",
            shell_quote(&tmux.executable)?,
            shell_quote(&tmux.socket)?
        ),
    )?;
    let status = status(
        Command::new(&tmux.executable)
            .arg("-S")
            .arg(&tmux.socket)
            .args(["set-option", "-g", "status", "off"]),
    )?;
    ensure!(status.success(), "disabling benchmark tmux status failed");
    Ok((options, tmux))
}
