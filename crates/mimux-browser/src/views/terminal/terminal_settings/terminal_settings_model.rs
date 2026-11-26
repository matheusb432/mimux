//! Validated terminal preference values and storage repair decisions.

use thiserror::Error;

/// Validated terminal font size in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalFontSize(u8);

impl TerminalFontSize {
    pub const MIN: Self = Self(10);
    pub const MAX: Self = Self(20);
    pub const DEFAULT: Self = Self(11);

    /// Validates a font size against the supported range.
    pub fn new(px: u8) -> Result<Self, TerminalSettingsIssue> {
        if !(Self::MIN.0..=Self::MAX.0).contains(&px) {
            return Err(TerminalSettingsIssue::FontSizeOutOfRange {
                raw: px.to_string(),
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(px))
    }

    /// Parses stored input, treating empty input as unset and repairing invalid values to the
    /// default or nearest bound.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        let raw = raw.trim();
        if raw.is_empty() {
            return (Self::DEFAULT, None);
        }
        let Ok(px) = raw.parse::<i64>() else {
            return (
                Self::DEFAULT,
                Some(TerminalSettingsIssue::InvalidFontSize { raw: raw.into() }),
            );
        };
        match u8::try_from(px).ok().and_then(|px| Self::new(px).ok()) {
            Some(font_size) => (font_size, None),
            None => (
                if px < i64::from(Self::MIN.0) {
                    Self::MIN
                } else {
                    Self::MAX
                },
                Some(TerminalSettingsIssue::FontSizeOutOfRange {
                    raw: raw.into(),
                    min: Self::MIN.0,
                    max: Self::MAX.0,
                }),
            ),
        }
    }

    /// Applies a signed step and clamps the result to the supported range.
    pub fn step(self, delta: i8) -> Self {
        Self(
            self.0
                .saturating_add_signed(delta)
                .clamp(Self::MIN.0, Self::MAX.0),
        )
    }

    pub fn as_px(self) -> u8 {
        self.0
    }

    pub fn as_xterm_f32(self) -> f32 {
        f32::from(self.0)
    }

    pub fn to_storage(self) -> String {
        self.0.to_string()
    }
}

/// A selectable terminal color scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalTheme {
    AyuMirage,
    OneDarkPro,
    CatppuccinMocha,
    GruvboxDark,
    TokyoNight,
}

impl TerminalTheme {
    pub const DEFAULT: Self = Self::AyuMirage;
    /// Switcher order with [`TerminalTheme::AyuMirage`] as the fallback.
    pub const ALL: [Self; 5] = [
        Self::AyuMirage,
        Self::OneDarkPro,
        Self::CatppuccinMocha,
        Self::GruvboxDark,
        Self::TokyoNight,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::AyuMirage => "ayu-mirage",
            Self::OneDarkPro => "one-dark-pro",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::GruvboxDark => "gruvbox-dark",
            Self::TokyoNight => "tokyo-night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AyuMirage => "Ayu Mirage",
            Self::OneDarkPro => "One Dark Pro",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::TokyoNight => "Tokyo Night",
        }
    }

    /// Returns the next theme in switcher order, wrapping to the default.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::AyuMirage => Self::OneDarkPro,
            Self::OneDarkPro => Self::CatppuccinMocha,
            Self::CatppuccinMocha => Self::GruvboxDark,
            Self::GruvboxDark => Self::TokyoNight,
            Self::TokyoNight => Self::AyuMirage,
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    /// Parses storage, treating empty input as unset and repairing unknown values.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        match raw.trim() {
            "" => (Self::DEFAULT, None),
            other => match Self::from_id(other) {
                Some(theme) => (theme, None),
                None => (
                    Self::DEFAULT,
                    Some(TerminalSettingsIssue::UnknownTerminalTheme { raw: other.into() }),
                ),
            },
        }
    }

    pub fn to_storage(self) -> String {
        self.id().to_string()
    }
}

/// Validated terminal preferences used by the renderer and settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSettings {
    font_size: TerminalFontSize,
    terminal_theme: TerminalTheme,
}

impl TerminalSettings {
    pub fn font_size(&self) -> TerminalFontSize {
        self.font_size
    }

    pub fn terminal_theme(&self) -> TerminalTheme {
        self.terminal_theme
    }
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_size: TerminalFontSize::DEFAULT,
            terminal_theme: TerminalTheme::DEFAULT,
        }
    }
}

/// Result of loading terminal preferences, including any repairs made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalSettingsLoad {
    Valid(TerminalSettings),
    Repaired {
        settings: TerminalSettings,
        issues: Vec<TerminalSettingsIssue>,
    },
}

impl TerminalSettingsLoad {
    pub fn settings(&self) -> &TerminalSettings {
        match self {
            Self::Valid(settings) | Self::Repaired { settings, .. } => settings,
        }
    }
}

/// Loads all terminal preferences and reports repaired storage values.
pub fn load_terminal_settings(raw_font: &str, raw_theme: &str) -> TerminalSettingsLoad {
    let (font_size, font_issue) = TerminalFontSize::repair(raw_font);
    let (terminal_theme, theme_issue) = TerminalTheme::repair(raw_theme);
    let issues = [font_issue, theme_issue]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();

    let settings = TerminalSettings {
        font_size,
        terminal_theme,
    };
    if issues.is_empty() {
        TerminalSettingsLoad::Valid(settings)
    } else {
        TerminalSettingsLoad::Repaired { settings, issues }
    }
}
/// A validation or persistence-repair issue in terminal settings.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TerminalSettingsIssue {
    #[error("invalid terminal font size: {raw}")]
    InvalidFontSize { raw: String },
    #[error("terminal font size {raw} is outside {min}..={max}")]
    FontSizeOutOfRange { raw: String, min: u8, max: u8 },
    #[error("unknown terminal theme: {raw}")]
    UnknownTerminalTheme { raw: String },
}

#[cfg(test)]
mod tests;
