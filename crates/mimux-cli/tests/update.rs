use std::{fs, os::unix::fs::PermissionsExt as _, path::Path, process::Command, time::Duration};

use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    net::TcpListener,
};

use crate::support::{CliFixture, TestResult};

const RELEASE: &str = "1.2.3";
const PROGRAM: &str = r#"#!/bin/sh
case "$1" in
    --version) echo "$(basename "$0") 1.2.3";;
    *) echo "$1" >> "$MIMUX_TEST_LOG";;
esac
"#;

const DESKTOP: &str = r#"#!/bin/sh
test -z "$GITHUB_TOKEN" || exit 1
case "$*" in
    "quake status") if [ ! -f "$HOME/stopped" ]; then echo "running (pid 123, quake)"; fi;;
    "ask status") echo "No Ask window is running.";;
    "quake stop") touch "$HOME/stopped";;
    "quake --background") echo "quake restarted" >> "$MIMUX_TEST_LOG"; rm "$HOME/stopped";;
    "restart") echo "pet restarted" >> "$MIMUX_TEST_LOG";;
    *) exit 1;;
esac
"#;

fn release(root: &Path) -> TestResult<[String; 2]> {
    let source = root.join("source");
    fs::create_dir_all(source.join("pwf-runtime"))?;
    fs::write(source.join("pwf-runtime/init.lua"), "")?;
    for name in [
        "mimux",
        "mimux-server",
        "gtl",
        "git-tools",
        "pwf",
        "pwf-nvim",
        "pwf-mcp",
    ] {
        let program = source.join(name);
        fs::write(&program, PROGRAM)?;
        fs::set_permissions(program, fs::Permissions::from_mode(0o755))?;
    }
    let desktop = root.join("desktop");
    fs::create_dir(&desktop)?;
    for name in ["mimux-gui", "mimux-pet"] {
        fs::write(desktop.join(name), DESKTOP)?;
    }
    let suffix = format!(
        "{RELEASE}-{}-unknown-linux-gnu.tar.gz",
        std::env::consts::ARCH
    );
    let archives = [format!("mimux-{suffix}"), format!("mimux-desktop-{suffix}")];
    for (archive, directory) in archives.iter().zip([source, desktop]) {
        assert!(
            Command::new("tar")
                .arg("-czf")
                .arg(root.join(archive))
                .current_dir(directory)
                .arg(".")
                .status()?
                .success()
        );
    }
    let sums = Command::new("sha256sum")
        .current_dir(root)
        .args(&archives)
        .output()?;
    assert!(sums.status.success());
    fs::write(root.join("SHA256SUMS"), sums.stdout)?;
    Ok(archives)
}

async fn serve(listener: TcpListener, directory: &Path, archives: &[String]) -> TestResult {
    for _ in 0..=archives.len() {
        let (mut client, _) = listener.accept().await?;
        let mut lines = BufReader::new(&mut client).lines();
        let request = lines.next_line().await?.ok_or("missing request")?;
        let asset = request
            .strip_prefix("GET /")
            .and_then(|s| s.split_once(' '))
            .ok_or("bad method")?
            .0;
        assert!(asset == "SHA256SUMS" || archives.iter().any(|name| asset == name));
        while let Some(header) = lines.next_line().await? {
            if header.is_empty() {
                break;
            }
            assert!(!header.to_ascii_lowercase().starts_with("authorization:"));
        }
        let body = fs::read(directory.join(asset))?;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        client.write_all(response.as_bytes()).await?;
        client.write_all(&body).await?;
    }
    Ok(())
}

#[tokio::test]
async fn update_rejects_corruption_before_stopping_then_installs_from_http() -> TestResult {
    let fixture = CliFixture::new()?;
    let home = fixture.home();
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin)?;
    let cli = bin.join("mimux");
    fs::copy(env!("CARGO_BIN_EXE_mimux-cli"), &cli)?;
    let release_directory = home.join("local release");
    let archives = release(&release_directory)?;
    let sums = release_directory.join("SHA256SUMS");
    let original = fs::read(&sums)?;
    fs::write(&sums, format!("{}  {}\n", "0".repeat(64), archives[0]))?;
    let update = || -> TestResult<tokio::process::Command> {
        let mut command = fixture.command_of(&cli)?;
        let mut paths = std::env::split_paths(
            command
                .get_envs()
                .find(|(name, _)| *name == "PATH")
                .and_then(|(_, path)| path)
                .ok_or("missing path")?,
        )
        .collect::<Vec<_>>();
        paths.push("/usr/bin".into());
        command
            .env("PATH", std::env::join_paths(paths)?)
            .env("GITHUB_TOKEN", "invented")
            .env("WAYLAND_DISPLAY", "fake-display")
            .args(["update", RELEASE, "--from"]);
        Ok(command.into())
    };
    let rejected = update()?.arg(&release_directory).output().await?;
    assert!(!rejected.status.success());
    assert_eq!(fixture.systemctl_log(), "");
    assert_eq!(fixture.command_log(), "");

    fs::write(bin.join("mimux-gui"), "")?;
    fs::write(&sums, original)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    let mut command = update()?;
    let install = async {
        let output = command.arg(url).kill_on_drop(true).output().await?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        TestResult::Ok(())
    };
    tokio::time::timeout(Duration::from_secs(30), async {
        tokio::try_join!(serve(listener, &release_directory, &archives), install)
    })
    .await??;
    assert_eq!(fs::read_to_string(cli)?, PROGRAM);
    assert_ne!(fixture.systemctl_log(), "");
    let log = fixture.command_log();
    assert!(log.contains("setup\nup\n"));
    assert!(log.contains("quake restarted"));
    assert!(log.contains("pet restarted"));
    Ok(())
}
