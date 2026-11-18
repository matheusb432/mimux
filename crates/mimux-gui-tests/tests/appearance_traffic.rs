#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Holds a desktop and a quake appearance controller on one generated port's settings through a
//! quiet interval, a held preview, and a preview's owner dying, for counting their file traffic.
//!
//! The ignored test names each interval by creating `marker-<name>` in the directory
//! `MIMUX_APPEARANCE_TRAFFIC_MARKS` names, so `strace -f -y` output splits at those opens, and
//! writes what it timed into `recovery.json` there. Another ignored test times the parts of a
//! panel's preview step a window's reload repeats into `preview-steps.json` there.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

use mimux_gui::{
    desktop::{
        DesktopOptions, DesktopTask,
        appearance::{AppearanceEditor, AppearancePreview},
        client::RpcDesktopClient,
    },
    port_directory,
};
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{Appearance, FontSize, WindowAppearance},
};
use support::desktop::{Fixture, tab_title_modes, unconfigured_ghostty};

use crate::{appearance::write_preview, support};

const INTERVAL: Duration = Duration::from_secs(10);
const RECOVERY_RUNS: usize = 5;
const RECOVERY_WAIT_MAX: Duration = Duration::from_secs(10);

fn font_size(points: u16) -> Appearance {
    Appearance::uniform(WindowAppearance {
        font_size: Some(FontSize::try_new(points).unwrap()),
        ..WindowAppearance::default()
    })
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

    let mut peer = DesktopTask::start_appearance(
        DesktopOptions {
            access: fixture.access.clone(),
            port,
            profile: None,
            configuration,
            inherited: unconfigured_ghostty,
        },
        RpcDesktopClient::connect(fixture.access.clone())
            .await
            .unwrap(),
    )
    .await
    .unwrap();
    let quake = peer.appearance_editor();
    let stop = tokio_util::sync::CancellationToken::new();
    let peer = tokio::spawn(peer.run_appearance(stop.clone(), tab_title_modes()));
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;

    mark(&marks, "quiet-start");
    fixture.window.during(tokio::time::sleep(INTERVAL)).await;
    mark(&marks, "quiet-end");

    fixture
        .window
        .during(quake.preview(font_size(22)))
        .await
        .unwrap();
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;
    mark(&marks, "preview-start");
    fixture.window.during(tokio::time::sleep(INTERVAL)).await;
    mark(&marks, "preview-end");
    fixture.window.during(quake.revert()).await.unwrap();
    fixture
        .window
        .during(tokio::time::sleep(Duration::from_secs(1)))
        .await;

    let config = directory.join("appearance-main.ghostty");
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

/// Preview steps the report times, each a font size the last did not preview.
const PREVIEW_STEPS: u16 = 8;
/// An invented trail shader that draws the cursor's last move, about the size of a user's.
const TRAIL_SHADER: &str = "\
float segment(vec2 point, vec2 from, vec2 to) {
    vec2 along = to - from;
    float reach = clamp(dot(point - from, along) / max(dot(along, along), 1.0), 0.0, 1.0);
    return length(point - from - along * reach);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    fragColor = texture(iChannel0, fragCoord / iResolution.xy);
    vec2 current = iCurrentCursor.xy + vec2(iCurrentCursor.z, -iCurrentCursor.w) * 0.5;
    vec2 previous = iPreviousCursor.xy + vec2(iPreviousCursor.z, -iPreviousCursor.w) * 0.5;
    float age = clamp((iTime - iTimeCursorChange) / 0.3, 0.0, 1.0);
    float width = iCurrentCursor.w * 0.5 * (1.0 - age);
    float away = segment(fragCoord, mix(previous, current, age), current);
    float glow = smoothstep(width + 2.0, width, away) * (1.0 - age);
    fragColor.rgb = mix(fragColor.rgb, iCurrentCursorColor.rgb, glow * 0.6);
}
";
/// An invented overlay shader that dims the terminal in moving scan lines.
const OVERLAY_SHADER: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 terminal = texture(iChannel0, uv);
    float scan = 0.92 + 0.08 * sin(fragCoord.y * 3.14159 + iTime * 4.0);
    float vignette = 1.0 - 0.3 * length(uv - 0.5);
    fragColor = vec4(terminal.rgb * scan * vignette, terminal.a);
}
";

fn elapsed_ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

/// Times the parts of an Appearance panel's preview step outside the GTK window: the editor's
/// transaction, which writes the window's configuration, and then the window's reload of it, a
/// decode of the Ghostty files and a load of their two shaders, once translating them and once
/// taking the translations of the load before.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "times real work for an external report"]
async fn report_preview_steps() {
    use mimux_gui::{
        custom_shaders::{TranslatedShaders, load_custom_shaders, read_shader_file},
        ghostty_sources::COLOR_SCHEME,
    };
    use mimux_wire::ghostty::config::{GhosttyConfigSources, load};

    let marks = PathBuf::from(std::env::var_os("MIMUX_APPEARANCE_TRAFFIC_MARKS").unwrap());
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let main = fixture.appearance.take().unwrap();
    let port = ConfiguredServerPort::try_new(fixture.server.port()).unwrap();
    let directory = port_directory::path(&fixture.configuration.path().join("config.toml"), port);
    let ghostty = tempfile::tempdir().unwrap();
    let mut config = String::new();
    for (name, source) in [("trail", TRAIL_SHADER), ("overlay", OVERLAY_SHADER)] {
        let shader = ghostty.path().join(format!("{name}.glsl"));
        fs::write(&shader, source).unwrap();
        writeln!(config, "custom-shader = {}", shader.display()).unwrap();
    }
    fs::write(ghostty.path().join("config"), config).unwrap();
    let sources = GhosttyConfigSources {
        default_files: vec![ghostty.path().join("config")],
        config_files: vec![directory.join("appearance-main.ghostty")],
        color_scheme: COLOR_SCHEME,
        ..GhosttyConfigSources::default()
    };

    let mut steps = Vec::new();
    for step in 0..PREVIEW_STEPS {
        let points = 12 + step;
        let started = Instant::now();
        fixture
            .window
            .during(main.preview(font_size(points)))
            .await
            .unwrap();
        let transaction_ms = elapsed_ms(started);

        let started = Instant::now();
        let loaded = load(&sources, |path| fs::read_to_string(path));
        let config_decode_ms = elapsed_ms(started);
        assert_eq!(loaded.config.font_size.points(), f32::from(points));
        let shaders = &loaded.config.custom_shaders;

        let translations = TranslatedShaders::default();
        let started = Instant::now();
        let translated = load_custom_shaders(shaders, read_shader_file, &translations);
        let shaders_translated_ms = elapsed_ms(started);
        assert!(translated.problems.is_empty(), "{:?}", translated.problems);
        assert_eq!(translated.shaders.len(), 2);

        let started = Instant::now();
        let reused = load_custom_shaders(shaders, read_shader_file, &translations);
        let shaders_reused_ms = elapsed_ms(started);
        assert_eq!(reused.shaders, translated.shaders);

        steps.push(serde_json::json!({
            "font_size": points,
            "transaction_ms": transaction_ms,
            "config_decode_ms": config_decode_ms,
            "shaders_translated_ms": shaders_translated_ms,
            "shaders_reused_ms": shaders_reused_ms,
        }));
    }
    fixture.window.during(main.revert()).await.unwrap();
    fs::write(
        marks.join("preview-steps.json"),
        serde_json::to_vec_pretty(&serde_json::json!({ "steps": steps })).unwrap(),
    )
    .unwrap();
}
