use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use mimux_models::ghostty::{
    Appearance, AppearanceError, DesktopWindow, FontFamily, FontSize, Opacity, Padding, ShaderPath,
    ShaderStack, Theme, WindowAppearance,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use super::animation::{self, AnimationJson};

/// Each window's choices, beside the keys of settings saved before each window had its own, which
/// apply to every window the settings leave out.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct AppearanceRaw {
    main: Option<WindowAppearanceRaw>,
    quake: Option<WindowAppearanceRaw>,
    ask: Option<WindowAppearanceRaw>,
    font: Option<String>,
    font_size: Option<u16>,
    theme: Option<String>,
    padding: Option<u16>,
    opacity: Option<u16>,
    /// Settings saved while only shaders belonged to one window each.
    shader_settings: Option<LegacyWindowShadersRaw>,
    shaders: Option<Vec<PathBuf>>,
    /// Settings saved before stacks name at most one shader.
    shader: Option<LegacyShaderRaw>,
    animate: Option<AnimationJson>,
    shader_fps: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WindowAppearanceRaw {
    font: Option<String>,
    font_size: Option<u16>,
    theme: Option<String>,
    padding: Option<u16>,
    opacity: Option<u16>,
    shaders: Option<Vec<PathBuf>>,
    animate: Option<AnimationJson>,
    shader_fps: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LegacyWindowShadersRaw {
    main: LegacyShadersRaw,
    quake: LegacyShadersRaw,
    ask: LegacyShadersRaw,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LegacyShadersRaw {
    shaders: Option<Vec<PathBuf>>,
    animate: Option<AnimationJson>,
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
    main: Option<WindowAppearanceRef<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quake: Option<WindowAppearanceRef<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ask: Option<WindowAppearanceRef<'a>>,
}

#[derive(Serialize)]
struct WindowAppearanceRef<'a> {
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
    animate: Option<AnimationJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shader_fps: Option<String>,
}

/// The Ghostty configuration lines that apply `appearance`'s choices for `window` after a user's
/// own configuration. Repeatable keys start with an empty value, so a choice replaces the list.
#[must_use]
pub fn appearance_config_text(appearance: &Appearance, window: DesktopWindow) -> String {
    let mut text = String::new();
    // Writing to a `String` cannot fail.
    let _ = write_appearance(&mut text, appearance.get(window));
    text
}

fn write_appearance(text: &mut String, appearance: &WindowAppearance) -> std::fmt::Result {
    if let Some(font) = &appearance.font {
        writeln!(text, "font-family =\nfont-family = {font}")?;
    }
    if let Some(size) = &appearance.font_size {
        writeln!(text, "font-size = {size}")?;
    }
    if let Some(theme) = &appearance.theme {
        write_theme(text, theme.as_ref())?;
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
        writeln!(
            text,
            "custom-shader-animation = {}",
            animation::ghostty_value(animate)
        )?;
    }
    if let Some(rate) = appearance.shader_fps {
        writeln!(text, "custom-shader-fps = {rate}")?;
    }
    Ok(())
}

/// Writes `name` as it reads back: bare, or as a quoted `light:`/`dark:` pair when a `,`, `=`,
/// `:`, or `"` would make the bare name read as a pair or lose its quotes, or blanks at either end
/// would be trimmed.
fn write_theme(text: &mut String, name: &str) -> std::fmt::Result {
    let bare = !name.contains([',', '=', ':', '"']) && name.trim_matches([' ', '\t']) == name;
    if bare {
        return writeln!(text, "theme = {name}");
    }
    let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
    writeln!(text, "theme = light:\"{quoted}\",dark:\"{quoted}\"")
}

pub(super) fn serialize<S>(appearance: &Appearance, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    AppearanceRef {
        main: window_appearance_ref(&appearance.main),
        quake: window_appearance_ref(&appearance.quake),
        ask: window_appearance_ref(&appearance.ask),
    }
    .serialize(serializer)
}

fn window_appearance_ref(appearance: &WindowAppearance) -> Option<WindowAppearanceRef<'_>> {
    (*appearance != WindowAppearance::default()).then(|| WindowAppearanceRef {
        font: appearance.font.as_ref().map(AsRef::as_ref),
        font_size: appearance.font_size.as_ref().map(|size| *size.as_ref()),
        theme: appearance.theme.as_ref().map(AsRef::as_ref),
        padding: appearance.padding.as_ref().map(|padding| *padding.as_ref()),
        opacity: appearance.opacity.as_ref().map(|opacity| *opacity.as_ref()),
        shaders: appearance
            .shaders
            .as_ref()
            .map(|stack| stack.paths().iter().map(AsRef::as_ref).collect()),
        animate: appearance.animate.map(AnimationJson::from),
        shader_fps: appearance.shader_fps.map(|rate| rate.to_string()),
    })
}

/// [`serialize`] and [`deserialize`] for a boxed [`Appearance`].
pub(super) mod boxed {
    use std::ops::Deref;

    use mimux_models::ghostty::Appearance;
    use serde::{Deserializer, Serializer};

    pub(in super::super) fn serialize<S>(
        appearance: &impl Deref<Target = Appearance>,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        super::serialize(appearance, serializer)
    }

    pub(in super::super) fn deserialize<'de, D>(
        deserializer: D,
    ) -> Result<Box<Appearance>, D::Error>
    where
        D: Deserializer<'de>,
    {
        super::deserialize(deserializer).map(Box::new)
    }
}

pub(super) fn deserialize<'de, D>(deserializer: D) -> Result<Appearance, D::Error>
where
    D: Deserializer<'de>,
{
    decode(AppearanceRaw::deserialize(deserializer)?).map_err(D::Error::custom)
}

fn decode(raw: AppearanceRaw) -> Result<Appearance, AppearanceError> {
    let AppearanceRaw {
        main,
        quake,
        ask,
        font,
        font_size,
        theme,
        padding,
        opacity,
        shader_settings,
        shaders,
        shader,
        animate,
        shader_fps,
    } = raw;
    let legacy = WindowAppearanceRaw {
        font,
        font_size,
        theme,
        padding,
        opacity,
        shaders: shaders.or_else(|| {
            shader.map(|shader| match shader {
                LegacyShaderRaw::Off => Vec::new(),
                LegacyShaderRaw::File(path) => vec![path],
            })
        }),
        animate,
        shader_fps,
    };
    let legacy_window = |legacy_shaders: Option<LegacyShadersRaw>| match legacy_shaders {
        Some(legacy_shaders) => WindowAppearanceRaw {
            shaders: legacy_shaders.shaders,
            animate: legacy_shaders.animate,
            shader_fps: legacy_shaders.shader_fps,
            ..legacy.clone()
        },
        None => legacy.clone(),
    };
    let (legacy_main, legacy_quake, legacy_ask) = match shader_settings {
        Some(windows) => (Some(windows.main), Some(windows.quake), Some(windows.ask)),
        None => (None, None, None),
    };
    Ok(Appearance {
        main: decode_window(main.unwrap_or_else(|| legacy_window(legacy_main)))?,
        quake: decode_window(quake.unwrap_or_else(|| legacy_window(legacy_quake)))?,
        ask: decode_window(ask.unwrap_or_else(|| legacy_window(legacy_ask)))?,
    })
}

fn decode_window(raw: WindowAppearanceRaw) -> Result<WindowAppearance, AppearanceError> {
    Ok(WindowAppearance {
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
            .map(|paths| {
                paths
                    .into_iter()
                    .map(ShaderPath::try_new)
                    .collect::<Result<Vec<_>, _>>()
                    .and_then(ShaderStack::try_new)
            })
            .transpose()?,
        animate: raw.animate.map(Into::into),
        shader_fps: raw
            .shader_fps
            .map(|rate| rate.parse().map_err(|_| AppearanceError::ShaderFrameRate))
            .transpose()?,
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::ghostty::config::{CustomShaderAnimation, ShaderFrameRate};

    use super::*;

    #[test]
    fn config_text_writes_only_the_windows_chosen_values_replacing_lists() {
        let shader = std::path::absolute("glow.glsl").unwrap();
        let trail = std::path::absolute("trail.glsl").unwrap();
        let chosen = Appearance {
            main: WindowAppearance {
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
                animate: Some(CustomShaderAnimation::Disabled),
                shader_fps: Some(ShaderFrameRate::Uncapped),
            },
            quake: WindowAppearance {
                font_size: Some(FontSize::try_new(11).unwrap()),
                shaders: Some(ShaderStack::default()),
                ..WindowAppearance::default()
            },
            ask: WindowAppearance::default(),
        };
        let lines = |window| {
            appearance_config_text(&chosen, window)
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            lines(DesktopWindow::Main),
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
        assert_eq!(
            lines(DesktopWindow::Quake),
            ["font-size = 11", "custom-shader ="]
        );
        assert_eq!(lines(DesktopWindow::Ask), Vec::<String>::new());
        for window in DesktopWindow::ALL {
            assert_eq!(appearance_config_text(&Appearance::default(), window), "");
        }
    }
}
