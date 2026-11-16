#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::path::PathBuf;

use mimux_client::local_server::shader_catalog::ShaderCatalogLoad;
use mimux_models::{
    ghostty::{
        ShaderPath, ThemeSwatch,
        config::CustomShader,
        shader_catalog::{ShaderCatalogEntry, ShaderRole},
    },
    rgb_color::RgbColor,
};

use super::*;
use crate::appearance_choices::{ChoiceReadError, ThemeChoice};

mod drafts;
mod inherited_shaders;
mod late_answers;
mod lists;
mod shader_stack;
mod windows;

/// Ghostty sets 13 points, the `Invented Dusk` theme, and runs `comet.glsl`; the saved choices
/// pick the `Invented Moss` theme.
fn state() -> AppearanceState {
    AppearanceState {
        saved: Appearance::uniform(WindowAppearance {
            theme: Some(theme("Invented Moss")),
            ..WindowAppearance::default()
        }),
        appearance: Appearance::uniform(WindowAppearance {
            theme: Some(theme("Invented Moss")),
            ..WindowAppearance::default()
        }),
        inherited: InheritedAppearance {
            font: Some(font("Invented Mono")),
            font_size_points: 13,
            theme: Some(theme("Invented Dusk")),
            padding_points: 8,
            opacity_percent: 100,
            shaders: vec![required(path("comet"))],
            animate: CustomShaderAnimation::Focused,
            shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
        },
        preview: AppearancePreview::Saved,
        tab_title_mode: TerminalTabTitleMode::Name,
    }
}

fn font(name: &str) -> FontFamily {
    FontFamily::try_new(name.to_owned()).unwrap()
}

fn theme(name: &str) -> Theme {
    Theme::try_new(name.to_owned()).unwrap()
}

fn path(name: &str) -> ShaderPath {
    ShaderPath::try_new(PathBuf::from(format!("/shaders/{name}.glsl"))).unwrap()
}

/// `path` as the Ghostty configuration lists it without `?`.
fn required(path: ShaderPath) -> CustomShader {
    CustomShader {
        path,
        optional: false,
    }
}

/// A trail pair, two overlays, and a cursor shader.
fn choices() -> AppearanceChoices {
    choices_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("ink-smear", ShaderRole::Trail),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
        ("pulse", ShaderRole::Cursor),
    ])
}

/// The lists of [`choices`] with a catalog of `shaders`.
fn choices_cataloguing(shaders: &[(&str, ShaderRole)]) -> AppearanceChoices {
    let entries = shaders
        .iter()
        .map(|(name, role)| ShaderCatalogEntry {
            name: (*name).to_owned(),
            role: *role,
            description: format!("{name} described"),
            render_last: false,
        })
        .collect();
    let files: Vec<PathBuf> = shaders
        .iter()
        .map(|(name, _)| path(name).into_inner())
        .collect();
    let catalog = ShaderCatalog::from_entries(entries, &files).unwrap();
    let swatch = ThemeSwatch {
        background: RgbColor::from_rgb(0x10, 0x18, 0x20),
        foreground: RgbColor::from_rgb(0xe0, 0xe0, 0xe0),
        accents: [None; ThemeSwatch::ACCENTS_LEN],
    };
    AppearanceChoices {
        themes: Ok(["Invented Dusk", "Invented Moss", "Invented Tide"]
            .into_iter()
            .map(|name| ThemeChoice {
                theme: theme(name),
                swatch: swatch.clone(),
            })
            .collect()),
        fonts: Ok(["Fixture Code", "Invented Mono", "Invented Mono Light"]
            .into_iter()
            .map(font)
            .collect()),
        shaders: Ok(ShaderCatalogLoad {
            catalog,
            failure: None,
        }),
    }
}

fn panel() -> AppearancePanel {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Main);
    panel.set_choices(choices());
    panel
}

fn index(panel: &AppearancePanel, name: &str) -> CatalogShaderIndex {
    panel
        .catalog()
        .unwrap()
        .indexed()
        .find(|(_, shader)| shader.name == name)
        .unwrap()
        .0
}

/// The stack's rows as `role name`, an unsaved addition marked `+`.
fn stack(panel: &AppearancePanel) -> Vec<String> {
    panel
        .view()
        .shaders
        .value
        .iter()
        .map(|row| {
            format!(
                "{} {}{}",
                row.role.map_or("?", ShaderRole::name),
                row.name,
                if row.added { "+" } else { "" }
            )
        })
        .collect()
}

/// Sends every request the panel has, answering each with `answer`.
fn requests(panel: &mut AppearancePanel, answer: &Result<(), String>) -> Vec<EditorRequest> {
    std::iter::from_fn(|| {
        let request = panel.next_request()?;
        panel.finished(answer.clone());
        Some(request)
    })
    .collect()
}

fn size(points: u16) -> FontSize {
    FontSize::try_new(points).unwrap()
}

/// The appearance `request` previews; the test fails for another request.
fn previewed(request: Option<EditorRequest>) -> Appearance {
    match request {
        Some(EditorRequest::Preview(appearance)) => Some(appearance),
        _ => None,
    }
    .unwrap()
}

fn shader_catalog(panel: &AppearancePanel) -> ShaderCatalogView {
    match panel.view().expanded {
        Some(ExpandedView::Shaders(catalog)) => Some(catalog),
        _ => None,
    }
    .unwrap()
}

/// The name of the shader the expanded catalog highlights.
fn highlighted(panel: &AppearancePanel) -> Option<String> {
    shader_catalog(panel)
        .roles
        .into_iter()
        .flat_map(|role| role.shaders)
        .find(|shader| shader.highlighted)
        .map(|shader| shader.name)
}
