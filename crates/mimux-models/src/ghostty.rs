use std::{
    fmt::{self, Display, Formatter},
    path::{Path, PathBuf},
};

use nutype::nutype;
use thiserror::Error;

use crate::rgb_color::RgbColor;

pub mod config;
pub mod shader_catalog;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FontFamily(String);

impl FontFamily {
    pub fn try_new(value: String) -> Result<Self, AppearanceError> {
        require_setting_value(&value)?;
        if value.trim().is_empty() {
            return Err(AppearanceError::FontEmpty);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for FontFamily {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for FontFamily {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_ref())
    }
}

/// A face style a font advertises, such as `SemiBold` or `Heavy Italic`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FontStyleName(String);

impl FontStyleName {
    pub fn try_new(value: String) -> Result<Self, AppearanceError> {
        require_setting_value(&value)?;
        if value.trim().is_empty() {
            return Err(AppearanceError::FontStyleEmpty);
        }
        Ok(Self(value))
    }
}

impl AsRef<str> for FontStyleName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Theme(String);

impl Theme {
    pub fn try_new(value: String) -> Result<Self, AppearanceError> {
        require_setting_value(&value)?;
        if value.trim().is_empty() {
            return Err(AppearanceError::ThemeEmpty);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for Theme {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for Theme {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_ref())
    }
}

/// The colors a theme's swatch shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ThemeSwatch {
    pub background: RgbColor,
    pub foreground: RgbColor,
    /// Palette entries 1 through 6, red through cyan, where the theme sets them; the others keep
    /// the terminal's default palette.
    pub accents: [Option<RgbColor>; ThemeSwatch::ACCENTS_LEN],
}

impl ThemeSwatch {
    pub const ACCENTS_LEN: usize = 6;
}

#[nutype(
    validate(predicate = |points| (FontSize::MIN..=FontSize::MAX).contains(points)),
    derive(Clone, Debug, Eq, PartialEq, AsRef, Display)
)]
pub struct FontSize(u16);

impl FontSize {
    pub const MIN: u16 = 6;
    pub const MAX: u16 = 48;
}

/// Window padding in points, as Ghostty's `window-padding-x` and `window-padding-y` take it.
#[nutype(
    validate(predicate = |points| *points <= Padding::MAX),
    derive(Clone, Debug, Eq, PartialEq, AsRef, Display)
)]
pub struct Padding(u16);

impl Padding {
    pub const MIN: u16 = 0;
    pub const MAX: u16 = 64;
}

#[nutype(
    validate(predicate = |percent| (Opacity::MIN..=Opacity::MAX).contains(percent)),
    derive(Clone, Debug, Eq, PartialEq, AsRef, Display)
)]
pub struct Opacity(u16);

impl Opacity {
    pub const MIN: u16 = 20;
    pub const MAX: u16 = 100;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShaderPath(PathBuf);

impl ShaderPath {
    pub fn try_new(value: PathBuf) -> Result<Self, AppearanceError> {
        let text = value.to_str().ok_or(AppearanceError::ShaderEncoding)?;
        require_setting_value(text)?;
        if !value.is_absolute() {
            return Err(AppearanceError::ShaderAbsolute);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> PathBuf {
        self.0
    }
}

impl AsRef<Path> for ShaderPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// The process id of the window or settings picker that previews; native controllers end the
/// preview once that process is gone.
#[nutype(
    validate(greater = 0),
    derive(Clone, Copy, Debug, Eq, PartialEq, AsRef)
)]
pub struct PreviewOwner(u32);

/// A launcher's XDG activation token or X11 startup id, which lets the desktop raise its window.
#[nutype(
    validate(predicate = |token| {
        (1..=ActivationToken::LENGTH_MAX).contains(&token.len()) && !token.contains(char::is_control)
    }),
    derive(Clone, Debug, Eq, PartialEq, AsRef)
)]
pub struct ActivationToken(String);

impl ActivationToken {
    pub const LENGTH_MAX: usize = 4096;
}

/// Shaders Ghostty runs in order, each receiving the previous one's output. An empty stack
/// clears every shader the imported configuration stacks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ShaderStack(Vec<ShaderPath>);

impl ShaderStack {
    pub const LENGTH_MAX: usize = 16;

    pub fn try_new(paths: Vec<ShaderPath>) -> Result<Self, AppearanceError> {
        if paths.len() > Self::LENGTH_MAX {
            return Err(AppearanceError::ShaderStackLength);
        }
        for (index, path) in paths.iter().enumerate() {
            if paths[..index].contains(path) {
                return Err(AppearanceError::ShaderRepeated);
            }
        }
        Ok(Self(paths))
    }

    #[must_use]
    pub fn paths(&self) -> &[ShaderPath] {
        &self.0
    }
}

/// A desktop window whose terminals run appearance choices of their own.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DesktopWindow {
    /// The session window.
    Main,
    /// The drop-down window.
    Quake,
    /// The window holding Claude Code conversations.
    Ask,
}

impl DesktopWindow {
    pub const ALL: [Self; 3] = [Self::Main, Self::Quake, Self::Ask];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Main => "Main",
            Self::Quake => "Quake",
            Self::Ask => "Ask",
        }
    }
}

/// One window's desktop choices layered over the renderer's Ghostty configuration; `None` keeps
/// its value.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WindowAppearance {
    pub font: Option<FontFamily>,
    pub font_size: Option<FontSize>,
    pub theme: Option<Theme>,
    pub padding: Option<Padding>,
    pub opacity: Option<Opacity>,
    pub shaders: Option<ShaderStack>,
    pub animate: Option<config::CustomShaderAnimation>,
    pub shader_fps: Option<config::ShaderFrameRate>,
}

/// Every [`DesktopWindow`]'s desktop choices, each independent of the others'.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Appearance {
    pub main: WindowAppearance,
    pub quake: WindowAppearance,
    pub ask: WindowAppearance,
}

impl Appearance {
    /// The same choices for every window.
    #[must_use]
    pub fn uniform(window_appearance: WindowAppearance) -> Self {
        Self {
            main: window_appearance.clone(),
            quake: window_appearance.clone(),
            ask: window_appearance,
        }
    }

    #[must_use]
    pub const fn get(&self, window: DesktopWindow) -> &WindowAppearance {
        match window {
            DesktopWindow::Main => &self.main,
            DesktopWindow::Quake => &self.quake,
            DesktopWindow::Ask => &self.ask,
        }
    }

    pub const fn get_mut(&mut self, window: DesktopWindow) -> &mut WindowAppearance {
        match window {
            DesktopWindow::Main => &mut self.main,
            DesktopWindow::Quake => &mut self.quake,
            DesktopWindow::Ask => &mut self.ask,
        }
    }
}

/// Values the renderer resolves from its Ghostty configuration before desktop choices apply.
/// Numbers are Ghostty's own and may lie outside the desktop's editable ranges.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InheritedAppearance {
    /// `None` selects Ghostty's built-in font.
    pub font: Option<FontFamily>,
    pub font_size_points: u16,
    pub theme: Option<Theme>,
    /// The padding at the window's left edge.
    pub padding_points: u16,
    pub opacity_percent: u16,
    /// The custom shaders the configuration runs, in order.
    pub shaders: Vec<config::CustomShader>,
    pub animate: config::CustomShaderAnimation,
    pub shader_fps: config::ShaderFrameRate,
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum AppearanceError {
    #[error("setting contains control characters or is too long")]
    SettingValue,
    #[error("font cannot be empty")]
    FontEmpty,
    #[error("font style cannot be empty")]
    FontStyleEmpty,
    #[error("theme cannot be empty")]
    ThemeEmpty,
    #[error("font size must be 6–48")]
    FontSize,
    #[error("padding must be 0–64")]
    Padding,
    #[error("opacity must be 20–100")]
    Opacity,
    #[error("shader path is not UTF-8")]
    ShaderEncoding,
    #[error("shader must be an absolute path to a file")]
    ShaderAbsolute,
    #[error("a shader stack holds at most 16 shaders")]
    ShaderStackLength,
    #[error("a shader stack lists each shader once")]
    ShaderRepeated,
    #[error("the shader frame rate must be `off` or a whole number above zero")]
    ShaderFrameRate,
}

fn require_setting_value(value: &str) -> Result<(), AppearanceError> {
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(AppearanceError::SettingValue);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shader_path() -> PathBuf {
        PathBuf::from(if cfg!(windows) {
            r"C:\missing\shader.glsl"
        } else {
            "/missing/shader.glsl"
        })
    }

    #[test]
    fn numeric_constructors_enforce_appearance_ranges_and_nonzero_owners() {
        for value in [6, 48] {
            assert_eq!(FontSize::try_new(value).unwrap().into_inner(), value);
        }
        for value in [0, 5, 49, u16::MAX] {
            assert!(FontSize::try_new(value).is_err());
        }
        for value in [0, 64] {
            assert_eq!(Padding::try_new(value).unwrap().into_inner(), value);
        }
        for value in [65, u16::MAX] {
            assert!(Padding::try_new(value).is_err());
        }
        for value in [20, 100] {
            assert_eq!(Opacity::try_new(value).unwrap().into_inner(), value);
        }
        for value in [0, 19, 101, u16::MAX] {
            assert!(Opacity::try_new(value).is_err());
        }
        assert!(ActivationToken::try_new(String::new()).is_err());
        assert!(ActivationToken::try_new("t".repeat(ActivationToken::LENGTH_MAX + 1)).is_err());
        assert!(ActivationToken::try_new("bad\0token".to_owned()).is_err());
        assert!(ActivationToken::try_new("gnome-shell/Desktop/42_TIME7".to_owned()).is_ok());
        assert!(PreviewOwner::try_new(0).is_err());
        for value in [1, u32::MAX] {
            assert_eq!(PreviewOwner::try_new(value).unwrap().into_inner(), value);
        }
    }

    #[test]
    fn shader_stacks_keep_order_and_reject_repeats_and_overflow() {
        let path = |name: &str| ShaderPath::try_new(shader_path().with_file_name(name)).unwrap();
        let stack = ShaderStack::try_new(vec![path("trail.glsl"), path("glow.glsl")]).unwrap();
        assert_eq!(stack.paths(), [path("trail.glsl"), path("glow.glsl")]);
        assert_eq!(
            ShaderStack::try_new(vec![path("glow.glsl"), path("glow.glsl")]),
            Err(AppearanceError::ShaderRepeated)
        );
        let overflow = (0..=ShaderStack::LENGTH_MAX)
            .map(|index| path(&format!("{index}.glsl")))
            .collect();
        assert_eq!(
            ShaderStack::try_new(overflow),
            Err(AppearanceError::ShaderStackLength)
        );
    }

    #[test]
    fn text_constructors_preserve_content_and_enforce_byte_and_control_limits() {
        for value in [String::new(), "   ".to_owned()] {
            assert_eq!(
                FontFamily::try_new(value.clone()),
                Err(AppearanceError::FontEmpty)
            );
            assert_eq!(Theme::try_new(value), Err(AppearanceError::ThemeEmpty));
        }
        assert_eq!(
            FontFamily::try_new(" Fira Code ".to_owned())
                .unwrap()
                .as_ref(),
            " Fira Code "
        );
        for value in ["a".repeat(4096), "é".repeat(2048)] {
            assert!(FontFamily::try_new(value.clone()).is_ok());
            assert!(Theme::try_new(value).is_ok());
        }
        for value in [
            "a".repeat(4097),
            "é".repeat(2049),
            "font\ncommand = unsafe".to_owned(),
            "font\u{7f}".to_owned(),
            "font\u{85}".to_owned(),
        ] {
            assert_eq!(
                FontFamily::try_new(value.clone()),
                Err(AppearanceError::SettingValue)
            );
            assert_eq!(Theme::try_new(value), Err(AppearanceError::SettingValue));
        }
    }

    #[test]
    fn shader_constructor_requires_an_absolute_safe_utf8_path_without_filesystem_access() {
        let path = shader_path();
        assert_eq!(
            ShaderPath::try_new(path.clone()).unwrap().into_inner(),
            path
        );
        assert_eq!(
            ShaderPath::try_new("relative.glsl".into()),
            Err(AppearanceError::ShaderAbsolute)
        );
        for path in [
            PathBuf::from("/shader\ncommand = unsafe"),
            PathBuf::from(format!("/{}", "a".repeat(4096))),
        ] {
            assert_eq!(
                ShaderPath::try_new(path),
                Err(AppearanceError::SettingValue)
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn shader_constructor_rejects_non_utf8_paths() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt as _};

        let path = PathBuf::from(OsString::from_vec(b"/shader\xff.glsl".to_vec()));
        assert_eq!(
            ShaderPath::try_new(path),
            Err(AppearanceError::ShaderEncoding)
        );
    }

    #[test]
    fn owned_construction_and_extraction_preserve_buffers_and_scalar_sizes() {
        let mut font = String::with_capacity(128);
        font.push_str("Fira Code");
        let font_pointer = font.as_ptr();
        let font_capacity = font.capacity();
        let mut theme = String::with_capacity(128);
        theme.push_str("Dracula");
        let theme_pointer = theme.as_ptr();
        let theme_capacity = theme.capacity();
        let shader = shader_path();
        let shader_pointer = shader.as_os_str().as_encoded_bytes().as_ptr();

        let font = FontFamily::try_new(font).unwrap().into_inner();
        assert_eq!(font.as_ptr(), font_pointer);
        assert_eq!(font.capacity(), font_capacity);
        let theme = Theme::try_new(theme).unwrap().into_inner();
        assert_eq!(theme.as_ptr(), theme_pointer);
        assert_eq!(theme.capacity(), theme_capacity);
        let shader = ShaderPath::try_new(shader).unwrap().into_inner();
        assert_eq!(
            shader.as_os_str().as_encoded_bytes().as_ptr(),
            shader_pointer
        );

        assert_eq!(size_of::<FontFamily>(), size_of::<String>());
        assert_eq!(size_of::<Theme>(), size_of::<String>());
        assert_eq!(size_of::<ShaderPath>(), size_of::<PathBuf>());
        assert_eq!(size_of::<FontSize>(), size_of::<u16>());
        assert_eq!(size_of::<Padding>(), size_of::<u16>());
        assert_eq!(size_of::<Opacity>(), size_of::<u16>());
        assert_eq!(size_of::<PreviewOwner>(), size_of::<u32>());
    }
}
