#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Holds a desktop and a quake appearance controller on one generated port's settings through a
//! quiet interval, a held preview, and a preview's owner dying, for counting their file traffic.
//!
//! The ignored test names each interval by creating `marker-<name>` in the directory
//! `MIMUX_APPEARANCE_TRAFFIC_MARKS` names, so `strace -f -y` output splits at those opens, and
//! writes what it timed into `recovery.json` there.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use mimux_gui::{
    desktop::{
        DesktopOptions, DesktopTask,
        appearance::{AppearanceEditor, AppearancePreview},
    },
    port_directory,
};
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{Appearance, FontSize},
};
use mimux_wire::ghostty::SavedSettings;
use support::desktop::{Fixture, unconfigured_ghostty};

mod support;

const INTERVAL: Duration = Duration::from_secs(10);
const RECOVERY_RUNS: usize = 5;
const RECOVERY_WAIT_MAX: Duration = Duration::from_secs(10);

fn font_size(points: u16) -> Appearance {
    Appearance {
        font_size: Some(FontSize::try_new(points).unwrap()),
        ..Appearance::default()
    }
}

fn process_start(process: u32) -> String {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).unwrap();
    stat.rsplit_once(')')
        .unwrap()
        .1
        .split_whitespace()
        .nth(19)
        .unwrap()
        .to_owned()
}

/// Writes the preview a settings picker running as `owner` would leave, applied by this process.
fn write_preview(directory: &Path, owner: u32, appearance: Appearance) {
    let process = std::process::id();
    let preview = serde_json::json!({
        "appearance": SavedSettings { profile: None, appearance },
        "owner": owner,
        "owner_start": process_start(owner),
        "process": process,
        "process_start": process_start(process),
    });
    let temporary = directory.join("generated-preview.tmp");
    fs::write(&temporary, serde_json::to_vec(&preview).unwrap()).unwrap();
    fs::rename(temporary, directory.join("appearance-preview.json")).unwrap();
}

fn mark(marks: &Path, name: &str) {
    fs::write(marks.join(format!("marker-{name}")), b"").unwrap();
}

async fn other_editor_previews(editor: &mut AppearanceEditor) {
    let mut state = editor.state();
    while state.preview != AppearancePreview::OtherEditor {
        state = editor.changed().await.unwrap();
    }
}

/// How long after `killed` the configuration stopped showing the preview's font size.
async fn config_without_preview(config: &Path, killed: Instant) -> Duration {
    while fs::read_to_string(config)
        .unwrap()
        .contains("font-size = 30")
    {
        assert!(killed.elapsed() < RECOVERY_WAIT_MAX, "never recovered");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    killed.elapsed()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "holds real intervals for an external syscall count"]
async fn report_appearance_traffic() {
    let marks = PathBuf::from(std::env::var_os("MIMUX_APPEARANCE_TRAFFIC_MARKS").unwrap());
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut main = fixture.appearance.take().unwrap();
    let port = ConfiguredServerPort::try_new(fixture.server.port()).unwrap();
    let configuration = fixture.configuration.path().join("config.toml");
    let directory = port_directory::path(&configuration, port);
    fixture
        .window
        .during(main.save(font_size(18)))
        .await
        .unwrap();

    let mut peer = DesktopTask::start_appearance(DesktopOptions {
        access: fixture.access.clone(),
        port,
        profile: None,
        configuration,
        inherited: unconfigured_ghostty,
    })
    .await
    .unwrap();
    let quake = peer.appearance_editor();
    let (commands, _receiver) = tokio::sync::mpsc::channel(16);
    let stop = tokio_util::sync::CancellationToken::new();
    let peer = tokio::spawn(peer.run_appearance(commands, stop.clone()));
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;

    mark(&marks, "quiet-start");
    fixture.window.during(tokio::time::sleep(INTERVAL)).await;
    mark(&marks, "quiet-end");

    quake.preview(font_size(22)).await.unwrap();
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;
    mark(&marks, "preview-start");
    fixture.window.during(tokio::time::sleep(INTERVAL)).await;
    mark(&marks, "preview-end");
    quake.revert().await.unwrap();
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;

    let config = directory.join("appearance.ghostty");
    let mut recoveries_ms = Vec::new();
    for _ in 0..RECOVERY_RUNS {
        let mut owner = std::process::Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        write_preview(&directory, owner.id(), font_size(30));
        fixture
            .window
            .during(other_editor_previews(&mut main))
            .await;
        // Past any change settling, so the kill lands anywhere in the liveness interval.
        fixture
            .window
            .during(tokio::time::sleep(Duration::from_millis(437)))
            .await;
        owner.kill().unwrap();
        owner.wait().unwrap();
        let killed = Instant::now();
        let recovered = fixture
            .window
            .during(config_without_preview(&config, killed))
            .await;
        recoveries_ms.push(recovered.as_millis());
        fixture
            .window
            .during(tokio::time::sleep(Duration::from_millis(300)))
            .await;
    }
    fs::write(
        marks.join("recovery.json"),
        serde_json::to_vec(
            &serde_json::json!({ "owner_death_to_config_restored_ms": recoveries_ms }),
        )
        .unwrap(),
    )
    .unwrap();

    stop.cancel();
    fixture.window.during(peer).await.unwrap().unwrap();
}
