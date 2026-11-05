use mimux_models::ghostty::{FontFamily, InheritedAppearance, Theme};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InheritedAppearanceRaw {
    font: Option<String>,
    font_size_points: u16,
    theme: Option<String>,
    padding_pixels: u16,
    opacity_percent: u16,
    shader_names: Vec<String>,
    animate: bool,
    shader_fps: String,
}

#[derive(Serialize)]
struct InheritedAppearanceRef<'a> {
    font: Option<&'a str>,
    font_size_points: u16,
    theme: Option<&'a str>,
    padding_pixels: u16,
    opacity_percent: u16,
    shader_names: &'a [String],
    animate: bool,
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
        padding_pixels: inherited.padding_pixels,
        opacity_percent: inherited.opacity_percent,
        shader_names: &inherited.shader_names,
        animate: inherited.animate,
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
        padding_pixels: raw.padding_pixels,
        opacity_percent: raw.opacity_percent,
        shader_names: raw.shader_names,
        animate: raw.animate,
        shader_fps: raw.shader_fps.parse().map_err(D::Error::custom)?,
    })
}
