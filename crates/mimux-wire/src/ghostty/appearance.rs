use std::path::{Path, PathBuf};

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
    })
}
