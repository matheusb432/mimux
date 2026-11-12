use std::path::PathBuf;

use mimux_models::ghostty::{
    AppearanceError, FontFamily, InheritedAppearance, ShaderPath, Theme, config::CustomShader,
};
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error as _, IgnoredAny},
};

use super::animation::AnimationJson;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InheritedAppearanceRaw {
    font: Option<String>,
    font_size_points: u16,
    theme: Option<String>,
    /// Desktops of earlier versions name the same points pixels.
    #[serde(alias = "padding_pixels")]
    padding_points: u16,
    opacity_percent: u16,
    /// Absent from desktops of earlier versions, which name the shaders by file alone instead.
    #[serde(default)]
    shaders: Vec<String>,
    #[serde(default, rename = "shader_names")]
    _shader_names: IgnoredAny,
    animate: AnimationJson,
    shader_fps: String,
}

#[derive(Serialize)]
struct InheritedAppearanceRef<'a> {
    font: Option<&'a str>,
    font_size_points: u16,
    theme: Option<&'a str>,
    padding_points: u16,
    opacity_percent: u16,
    shaders: Vec<String>,
    animate: AnimationJson,
    shader_fps: String,
}

pub(super) fn serialize<S>(
    inherited: &InheritedAppearance,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    InheritedAppearanceRef {
        font: inherited.font.as_ref().map(AsRef::as_ref),
        font_size_points: inherited.font_size_points,
        theme: inherited.theme.as_ref().map(AsRef::as_ref),
        padding_points: inherited.padding_points,
        opacity_percent: inherited.opacity_percent,
        shaders: inherited.shaders.iter().map(shader_text).collect(),
        animate: inherited.animate.into(),
        shader_fps: inherited.shader_fps.to_string(),
    }
    .serialize(serializer)
}

pub(super) fn deserialize<'de, D>(deserializer: D) -> Result<InheritedAppearance, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = InheritedAppearanceRaw::deserialize(deserializer)?;
    Ok(InheritedAppearance {
        font: raw
            .font
            .map(FontFamily::try_new)
            .transpose()
            .map_err(D::Error::custom)?,
        font_size_points: raw.font_size_points,
        theme: raw
            .theme
            .map(Theme::try_new)
            .transpose()
            .map_err(D::Error::custom)?,
        padding_points: raw.padding_points,
        opacity_percent: raw.opacity_percent,
        shaders: raw
            .shaders
            .into_iter()
            .map(shader_from_text)
            .collect::<Result<_, _>>()
            .map_err(D::Error::custom)?,
        animate: raw.animate.into(),
        shader_fps: raw.shader_fps.parse().map_err(D::Error::custom)?,
    })
}

/// A shader as a Ghostty configuration writes it, with `?` before an optional one's path.
fn shader_text(shader: &CustomShader) -> String {
    let marker = if shader.optional { "?" } else { "" };
    format!("{marker}{}", shader.path.as_ref().display())
}

fn shader_from_text(text: String) -> Result<CustomShader, AppearanceError> {
    let (optional, path) = match text.strip_prefix('?') {
        Some(path) => (true, path.to_owned()),
        None => (false, text),
    };
    Ok(CustomShader {
        path: ShaderPath::try_new(PathBuf::from(path))?,
        optional,
    })
}
