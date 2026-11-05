use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use mimux_models::ghostty::{
    Appearance, AppearanceError, FontFamily, FontSize, Opacity, Padding, ShaderPath, ShaderStack,
    Theme,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AppearanceRaw {
    font: Option<String>,
    font_size: Option<u16>,
    theme: Option<String>,
    padding: Option<u16>,
    opacity: Option<u16>,
    shaders: Option<Vec<PathBuf>>,
    /// Settings saved before stacks name at most one shader.
    shader: Option<LegacyShaderRaw>,
    animate: Option<bool>,
    shader_fps: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum LegacyShaderRaw {
    Off,
    File(PathBuf),
}

#[derive(Serialize)]
struct AppearanceRef<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    font: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    font_size: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    theme: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    padding: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    opacity: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shaders: Option<Vec<&'a Path>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    animate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shader_fps: Option<String>,
}

/// The Ghostty configuration lines that apply `appearance`'s choices after a user's own
/// configuration. Repeatable keys start with an empty value, so a choice replaces the list.
#[must_use]
pub fn appearance_config_text(appearance: &Appearance) -> String {
    let mut text = String::new();
    // Writing to a `String` cannot fail.
    let _ = write_appearance(&mut text, appearance);
    text
}

fn write_appearance(text: &mut String, appearance: &Appearance) -> std::fmt::Result {
    if let Some(font) = &appearance.font {
        writeln!(text, "font-family =\nfont-family = {font}")?;
    }
    if let Some(size) = &appearance.font_size {
        writeln!(text, "font-size = {size}")?;
    }
    if let Some(theme) = &appearance.theme {
        writeln!(text, "theme = {theme}")?;
    }
    if let Some(padding) = &appearance.padding {
        writeln!(
            text,
            "window-padding-x = {padding}\nwindow-padding-y = {padding}"
        )?;
    }
    if let Some(opacity) = &appearance.opacity {
        writeln!(
            text,
            "background-opacity = {:.2}",
            f64::from(*opacity.as_ref()) / 100.0
        )?;
    }
    if let Some(stack) = &appearance.shaders {
        writeln!(text, "custom-shader =")?;
        for path in stack.paths() {
            writeln!(text, "custom-shader = {}", path.as_ref().display())?;
        }
    }
    if let Some(animate) = appearance.animate {
        writeln!(text, "custom-shader-animation = {animate}")?;
    }
    if let Some(rate) = appearance.shader_fps {
        writeln!(text, "custom-shader-fps = {rate}")?;
    }
    Ok(())
}

pub(super) fn serialize<S>(appearance: &Appearance, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    AppearanceRef {
        font: appearance.font.as_ref().map(AsRef::as_ref),
        font_size: appearance.font_size.as_ref().map(|size| *size.as_ref()),
        theme: appearance.theme.as_ref().map(AsRef::as_ref),
        padding: appearance.padding.as_ref().map(|padding| *padding.as_ref()),
        opacity: appearance.opacity.as_ref().map(|opacity| *opacity.as_ref()),
        shaders: appearance
            .shaders
            .as_ref()
            .map(|stack| stack.paths().iter().map(AsRef::as_ref).collect()),
        animate: appearance.animate,
        shader_fps: appearance.shader_fps.map(|rate| rate.to_string()),
    }
    .serialize(serializer)
}

pub(super) fn deserialize<'de, D>(deserializer: D) -> Result<Appearance, D::Error>
where
    D: Deserializer<'de>,
{
    decode(AppearanceRaw::deserialize(deserializer)?).map_err(D::Error::custom)
}

fn decode(raw: AppearanceRaw) -> Result<Appearance, AppearanceError> {
    Ok(Appearance {
        font: raw.font.map(FontFamily::try_new).transpose()?,
        font_size: raw
            .font_size
            .map(|size| FontSize::try_new(size).map_err(|_| AppearanceError::FontSize))
            .transpose()?,
        theme: raw
            .theme
            .filter(|theme| !theme.is_empty())
            .map(Theme::try_new)
            .transpose()?,
        padding: raw
            .padding
            .map(|padding| Padding::try_new(padding).map_err(|_| AppearanceError::Padding))
            .transpose()?,
        opacity: raw
            .opacity
            .map(|opacity| Opacity::try_new(opacity).map_err(|_| AppearanceError::Opacity))
            .transpose()?,
        shaders: raw
            .shaders
            .or_else(|| {
                raw.shader.map(|shader| match shader {
                    LegacyShaderRaw::Off => Vec::new(),
                    LegacyShaderRaw::File(path) => vec![path],
                })
            })
            .map(|paths| {
                paths
                    .into_iter()
                    .map(ShaderPath::try_new)
                    .collect::<Result<Vec<_>, _>>()
                    .and_then(ShaderStack::try_new)
            })
            .transpose()?,
        animate: raw.animate,
        shader_fps: raw
            .shader_fps
            .map(|rate| rate.parse().map_err(|_| AppearanceError::ShaderFrameRate))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_text_writes_only_chosen_values_and_replaces_shader_lists() {
        let shader = std::path::absolute("glow.glsl").unwrap();
        let trail = std::path::absolute("trail.glsl").unwrap();
        let chosen = Appearance {
            font: Some(FontFamily::try_new("Iosevka".to_owned()).unwrap()),
            font_size: Some(FontSize::try_new(14).unwrap()),
            theme: Some(Theme::try_new("Dracula".to_owned()).unwrap()),
            padding: Some(Padding::try_new(4).unwrap()),
            opacity: Some(Opacity::try_new(85).unwrap()),
            shaders: Some(
                ShaderStack::try_new(vec![
                    ShaderPath::try_new(shader.clone()).unwrap(),
                    ShaderPath::try_new(trail.clone()).unwrap(),
                ])
                .unwrap(),
            ),
            animate: Some(false),
            shader_fps: Some(mimux_models::ghostty::config::ShaderFrameRate::Uncapped),
        };
        assert_eq!(
            appearance_config_text(&chosen).lines().collect::<Vec<_>>(),
            [
                "font-family =".to_owned(),
                "font-family = Iosevka".to_owned(),
                "font-size = 14".to_owned(),
                "theme = Dracula".to_owned(),
                "window-padding-x = 4".to_owned(),
                "window-padding-y = 4".to_owned(),
                "background-opacity = 0.85".to_owned(),
                "custom-shader =".to_owned(),
                format!("custom-shader = {}", shader.display()),
                format!("custom-shader = {}", trail.display()),
                "custom-shader-animation = false".to_owned(),
                "custom-shader-fps = off".to_owned(),
            ]
        );
        assert_eq!(appearance_config_text(&Appearance::default()), "");
        assert_eq!(
            appearance_config_text(&Appearance {
                shaders: Some(ShaderStack::default()),
                ..Appearance::default()
            }),
            "custom-shader =\n"
        );
    }
}
