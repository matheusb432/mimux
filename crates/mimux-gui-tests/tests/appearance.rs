#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the desktop's in-process appearance editor beside a headless window shell against a
//! real server, as the window's appearance panel does.

use std::{fs, path::PathBuf};

use mimux_gui::{
    desktop::appearance::{AppearanceEditor, AppearancePreview, AppearanceState},
    port_directory,
};
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{Appearance, FontSize},
};
use mimux_wire::ghostty::SavedSettings;
use support::desktop::Fixture;

mod support;

fn font_size(points: u16) -> Appearance {
    Appearance {
        font_size: Some(FontSize::try_new(points).unwrap()),
        ..Appearance::default()
    }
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
    let config = port_directory(&fixture).join("appearance.ghostty");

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
    use mimux_gui::desktop::{DesktopOptions, DesktopTask};
    use support::desktop::unconfigured_ghostty;

    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut main = fixture.appearance.take().unwrap();
    fixture
        .window
        .during(main.save(font_size(18)))
        .await
        .unwrap();

    let mut peer = DesktopTask::start_appearance(DesktopOptions {
        access: fixture.access.clone(),
        port: ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
        profile: None,
        configuration: fixture.configuration.path().join("config.toml"),
        inherited: unconfigured_ghostty,
    })
    .await
    .unwrap();
    let quake = peer.appearance_editor();
    assert_eq!(quake.state().appearance, font_size(18));
    let (commands, _receiver) = tokio::sync::mpsc::channel(16);
    let stop = tokio_util::sync::CancellationToken::new();
    let task = tokio::spawn(peer.run_appearance(commands, stop.clone()));

    quake.preview(font_size(22)).await.unwrap();
    fixture.window.shell.select_profile("Phone".to_owned());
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

    quake.save(font_size(24)).await.unwrap();
    published(&mut fixture, &mut main, |state| {
        state.preview == AppearancePreview::Saved && state.appearance == font_size(24)
    })
    .await;
    assert_eq!(saved().profile, Some(fixture.phone));
    quake.preview(font_size(28)).await.unwrap();
    stop.cancel();
    fixture.window.during(task).await.unwrap().unwrap();
    published(&mut fixture, &mut main, |state| {
        state.preview == AppearancePreview::Saved && state.appearance == font_size(24)
    })
    .await;
    assert!(
        fs::read_to_string(port_directory(&fixture).join("appearance.ghostty"))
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

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_on_file_is_followed_at_once_and_ends_within_a_second_of_its_owner() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let mut editor = fixture.appearance.take().unwrap();
    fixture
        .window
        .during(editor.save(font_size(18)))
        .await
        .unwrap();
    let directory = port_directory(&fixture);
    let config = directory.join("appearance.ghostty");

    let mut owner = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let preview = serde_json::json!({
        "appearance": SavedSettings { profile: None, appearance: font_size(30) },
        "owner": owner.id(),
        "owner_start": process_start(owner.id()),
        "process": std::process::id(),
        "process_start": process_start(std::process::id()),
    });
    let temporary = directory.join("generated-preview.tmp");
    fs::write(&temporary, serde_json::to_vec(&preview).unwrap()).unwrap();
    fs::rename(temporary, directory.join("appearance-preview.json")).unwrap();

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
    let killed = std::time::Instant::now();
    fixture
        .window
        .until("restored the saved choices", |_| {
            fs::read_to_string(&config).is_ok_and(|text| text.contains("font-size = 18"))
        })
        .await;
    assert!(killed.elapsed() < std::time::Duration::from_secs(1));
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
    let config = identity("appearance.ghostty");
    fixture.window.during(tokio::time::sleep(quiet_for)).await;
    assert_eq!(identity("appearance-preview.json"), preview);
    assert_eq!(identity("appearance.ghostty"), config);

    fixture.window.during(editor.revert()).await.unwrap();
    published(&mut fixture, &mut editor, |state| {
        state.preview == AppearancePreview::Saved
    })
    .await;
    let config = identity("appearance.ghostty");
    fixture.window.during(tokio::time::sleep(quiet_for)).await;
    assert_eq!(identity("appearance.ghostty"), config);
    assert!(!directory.join("appearance-preview.json").exists());
}
