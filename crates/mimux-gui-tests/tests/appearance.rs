#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the desktop's in-process appearance editor beside a headless window shell against a
//! real server, as the window's appearance panel does.

use std::{
    fs,
    path::{Path, PathBuf},
};

use mimux_gui::{
    desktop::appearance::{
        AppearanceEditError, AppearanceEditor, AppearancePreview, AppearanceState,
    },
    port_directory,
    window_shell::RequestedProfile,
};
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{Appearance, FontSize, WindowAppearance},
};
use mimux_wire::ghostty::{AppearancePreviewFile, SavedSettings};
use support::desktop::Fixture;

use crate::support;

fn font_size(points: u16) -> Appearance {
    Appearance::uniform(WindowAppearance {
        font_size: Some(FontSize::try_new(points).unwrap()),
        ..WindowAppearance::default()
    })
}

/// The window's port directory, where the desktop keeps `desktop.json` and the appearance file.
fn port_directory(fixture: &Fixture) -> PathBuf {
    port_directory::path(
        &fixture.configuration.path().join("config.toml"),
        ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
    )
}

/// Answers the desktop until it publishes a state for which `reached` holds.
async fn published(
    fixture: &mut Fixture,
    editor: &mut AppearanceEditor,
    reached: impl Fn(&AppearanceState) -> bool,
) -> AppearanceState {
    fixture
        .window
        .during(async {
            let mut state = editor.state();
            while !reached(&state) {
                state = editor.changed().await.unwrap();
            }
            state
        })
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_editor_previews_saves_and_reverts_and_dropping_it_reverts_its_preview() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut editor = fixture.appearance.take().unwrap();
    assert_eq!(editor.state().preview, AppearancePreview::Saved);
    let config = port_directory(&fixture).join("appearance-main.ghostty");

    fixture
        .window
        .during(editor.preview(font_size(18)))
        .await
        .unwrap();
    let state = published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Editor
    })
    .await;
    assert_eq!(state.appearance, font_size(18));
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains("font-size = 18")
    );

    fixture
        .window
        .during(editor.save(font_size(20)))
        .await
        .unwrap();
    let state = published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Saved
    })
    .await;
    assert_eq!(state.appearance, font_size(20));
    let saved: SavedSettings = serde_json::from_str(
        &fs::read_to_string(port_directory(&fixture).join("desktop.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(saved.appearance, font_size(20));

    fixture
        .window
        .during(editor.preview(font_size(24)))
        .await
        .unwrap();
    fixture.window.during(editor.revert()).await.unwrap();
    let state = published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Saved && state.appearance == font_size(20)
    })
    .await;
    assert_eq!(state.appearance, font_size(20));

    fixture
        .window
        .during(editor.preview(font_size(30)))
        .await
        .unwrap();
    drop(editor);
    fixture
        .window
        .until("reverted the dropped editor's preview", |_| {
            fs::read_to_string(&config).is_ok_and(|text| text.contains("font-size = 20"))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn independent_editors_share_saved_choices_and_profile_saves_preserve_them() {
    use mimux_gui::desktop::{DesktopOptions, DesktopTask, client::RpcDesktopClient};
    use support::desktop::{tab_title_modes, unconfigured_ghostty};

    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut main = fixture.appearance.take().unwrap();
    fixture
        .window
        .during(main.save(font_size(18)))
        .await
        .unwrap();

    let mut peer = DesktopTask::start_appearance(
        DesktopOptions {
            access: fixture.access.clone(),
            port: ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
            profile: None,
            configuration: fixture.configuration.path().join("config.toml"),
            inherited: unconfigured_ghostty,
        },
        RpcDesktopClient::connect(fixture.access.clone())
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    let quake = peer.appearance_editor();
    assert_eq!(quake.state().appearance, font_size(18));
    let stop = tokio_util::sync::CancellationToken::new();
    let task = tokio::spawn(peer.run_appearance(stop.clone(), tab_title_modes()));

    fixture
        .window
        .during(quake.preview(font_size(22)))
        .await
        .unwrap();
    fixture
        .window
        .shell
        .select_profile(RequestedProfile::NameOrId("Phone".to_owned()));
    fixture
        .window
        .until("switched profiles during a peer preview", |shell| {
            shell.status().profile_name() == Some("Phone")
        })
        .await;
    let file = port_directory(&fixture).join("desktop.json");
    let saved = || -> SavedSettings { serde_json::from_slice(&fs::read(&file).unwrap()).unwrap() };
    assert_eq!(saved().appearance, font_size(18));
    assert_eq!(saved().profile, Some(fixture.phone));

    fixture
        .window
        .during(quake.save(font_size(24)))
        .await
        .unwrap();
    published(&mut fixture, &mut main, |state| {
        state.preview == AppearancePreview::Saved && state.appearance == font_size(24)
    })
    .await;
    assert_eq!(saved().profile, Some(fixture.phone));
    fixture
        .window
        .during(quake.preview(font_size(28)))
        .await
        .unwrap();
    stop.cancel();
    fixture.window.during(task).await.unwrap().unwrap();
    published(&mut fixture, &mut main, |state| {
        state.preview == AppearancePreview::Saved && state.appearance == font_size(24)
    })
    .await;
    assert!(
        fs::read_to_string(port_directory(&fixture).join("appearance-main.ghostty"))
            .unwrap()
            .contains("font-size = 24")
    );
}

/// When `process` started, as the desktop records a preview's processes.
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

/// Writes into the port's `directory` the preview of `appearance` that a settings picker running
/// as `owner` leaves, applied by this process.
pub(crate) fn write_preview(directory: &Path, owner: u32, appearance: Appearance) {
    let process = std::process::id();
    let preview = AppearancePreviewFile {
        appearance: SavedSettings {
            profile: None,
            appearance,
        },
        owner,
        owner_start: Some(process_start(owner)),
        process,
        process_start: process_start(process),
    };
    let temporary = directory.join("generated-preview.tmp");
    fs::write(&temporary, serde_json::to_vec(&preview).unwrap()).unwrap();
    fs::rename(temporary, directory.join("appearance-preview.json")).unwrap();
}

/// How soon the preview ends is for `appearance_traffic`'s rig to measure.
#[tokio::test(flavor = "multi_thread")]
async fn a_preview_on_file_is_followed_at_once_and_ends_once_its_owner_stops() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut editor = fixture.appearance.take().unwrap();
    fixture
        .window
        .during(editor.save(font_size(18)))
        .await
        .unwrap();
    let directory = port_directory(&fixture);
    let config = directory.join("appearance-main.ghostty");

    let mut owner = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    write_preview(&directory, owner.id(), font_size(30));

    let state = published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::OtherEditor
    })
    .await;
    assert_eq!(state.appearance, font_size(30));
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains("font-size = 30")
    );

    owner.kill().unwrap();
    owner.wait().unwrap();
    fixture
        .window
        .until("restored the saved choices", |_| {
            fs::read_to_string(&config).is_ok_and(|text| text.contains("font-size = 18"))
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_file_holding_no_preview_counts_as_none_until_a_change_removes_it() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut editor = fixture.appearance.take().unwrap();
    let preview = port_directory(&fixture).join("appearance-preview.json");
    let temporary = preview.with_file_name("unreadable-preview.tmp");
    fs::write(&temporary, "not a preview").unwrap();
    fs::rename(&temporary, &preview).unwrap();
    fixture
        .window
        .until("removed the preview file that held no preview", |_| {
            !preview.exists()
        })
        .await;

    fixture
        .window
        .during(editor.preview(font_size(22)))
        .await
        .unwrap();
    let state = published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Editor
    })
    .await;
    assert_eq!(state.appearance, font_size(22));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_preview_keeps_its_file_and_a_quiet_desktop_writes_nothing() {
    use std::os::unix::fs::MetadataExt as _;

    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut editor = fixture.appearance.take().unwrap();
    let directory = port_directory(&fixture);
    let identity = |name: &str| {
        let metadata = fs::metadata(directory.join(name)).unwrap();
        (metadata.ino(), metadata.mtime_nsec())
    };
    let quiet_for = std::time::Duration::from_millis(600);

    fixture
        .window
        .during(editor.preview(font_size(18)))
        .await
        .unwrap();
    published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Editor
    })
    .await;
    let preview = identity("appearance-preview.json");
    let config = identity("appearance-main.ghostty");
    fixture.window.during(tokio::time::sleep(quiet_for)).await;
    assert_eq!(identity("appearance-preview.json"), preview);
    assert_eq!(identity("appearance-main.ghostty"), config);

    fixture.window.during(editor.revert()).await.unwrap();
    published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Saved
    })
    .await;
    let config = identity("appearance-main.ghostty");
    fixture.window.during(tokio::time::sleep(quiet_for)).await;
    assert_eq!(identity("appearance-main.ghostty"), config);
    assert!(!directory.join("appearance-preview.json").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quakes_editor_keeps_answering_after_it_fails_to_read_the_shared_appearance() {
    use mimux_gui::desktop::{DesktopOptions, DesktopTask, client::RpcDesktopClient};
    use support::desktop::{tab_title_modes, unconfigured_ghostty};

    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut peer = DesktopTask::start_appearance(
        DesktopOptions {
            access: fixture.access.clone(),
            port: ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
            profile: None,
            configuration: fixture.configuration.path().join("config.toml"),
            inherited: unconfigured_ghostty,
        },
        RpcDesktopClient::connect(fixture.access.clone())
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    let mut quake = peer.appearance_editor();
    // A directory in the preview file's place fails every read of the shared appearance, from
    // the editor's first.
    let preview = port_directory(&fixture).join("appearance-preview.json");
    fs::create_dir(&preview).unwrap();
    let stop = tokio_util::sync::CancellationToken::new();
    let task = tokio::spawn(peer.run_appearance(stop.clone(), tab_title_modes()));
    let refreshed = fixture.window.during(quake.refresh()).await;
    assert!(
        matches!(refreshed, Err(AppearanceEditError::Failed(_))),
        "the editor did not answer after its failed read: {refreshed:?}"
    );
    assert!(!task.is_finished(), "the failed read ended the editor");

    fs::remove_dir(&preview).unwrap();
    fixture
        .window
        .during(quake.preview(font_size(22)))
        .await
        .unwrap();
    let state = published(&mut fixture, &mut quake, |state| {
        state.preview == AppearancePreview::Editor
    })
    .await;
    assert_eq!(state.appearance, font_size(22));

    stop.cancel();
    fixture.window.during(task).await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_quakes_editor_follows_tab_title_changes_through_the_quake() {
    use mimux_models::TerminalTabTitleMode;
    use mimux_wire::pb;

    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut quake = fixture.appearance.take().unwrap();

    // The first change the quake follows also brings the activity and remote hosts it follows
    // beside it; the second follows those.
    for (mode, wire) in [
        (
            TerminalTabTitleMode::Terminal,
            pb::TerminalTabTitleMode::Terminal,
        ),
        (
            TerminalTabTitleMode::NameAndTerminal,
            pb::TerminalTabTitleMode::NameAndTerminal,
        ),
    ] {
        let mut settings = fixture.client.system_settings();
        fixture
            .window
            .during(
                settings.set_terminal_tab_title_mode(pb::SetTerminalTabTitleModeRequest {
                    terminal_tab_title_mode: wire.into(),
                }),
            )
            .await
            .unwrap();
        published(&mut fixture, &mut quake, |state| {
            state.tab_title_mode == mode
        })
        .await;
    }
}
