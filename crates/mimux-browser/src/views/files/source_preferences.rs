//! Device-local reading preferences for every source preview.

use std::{convert::Infallible, fmt, str::FromStr};

use crate::shared::browser_storage::BrowserStorageKey;

pub(super) const SOURCE_PREFERENCES: BrowserStorageKey<SourcePreferences> =
    BrowserStorageKey::new("mimux.files.sourceReading");

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum SourceFontSize {
    Px10,
    Px12,
    #[default]
    Px14,
    Px16,
    Px18,
    Px20,
    Px24,
    Px28,
}

impl SourceFontSize {
    pub(super) const ALL: [Self; 8] = [
        Self::Px10,
        Self::Px12,
        Self::Px14,
        Self::Px16,
        Self::Px18,
        Self::Px20,
        Self::Px24,
        Self::Px28,
    ];

    pub(super) const fn px(self) -> u8 {
        match self {
            Self::Px10 => 10,
            Self::Px12 => 12,
            Self::Px14 => 14,
            Self::Px16 => 16,
            Self::Px18 => 18,
            Self::Px20 => 20,
            Self::Px24 => 24,
            Self::Px28 => 28,
        }
    }

    /// Returns the available size closest to a continuous pinch or wheel size.
    pub(super) fn nearest_to_px(px: f64) -> Self {
        Self::ALL
            .into_iter()
            .min_by(|first, second| {
                (f64::from(first.px()) - px)
                    .abs()
                    .total_cmp(&(f64::from(second.px()) - px).abs())
            })
            .unwrap_or_default()
    }

    /// Decodes a pixel count written by [`Self::px`], rejecting sizes outside [`Self::ALL`].
    pub(super) fn from_px_value(value: &str) -> Option<Self> {
        let px = value.parse::<u8>().ok()?;
        Self::ALL.into_iter().find(|size| size.px() == px)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum SourceWrapMode {
    #[default]
    Wrap,
    /// Keeps each logical line intact and scrolls horizontally.
    Scroll,
}

impl SourceWrapMode {
    pub(super) const fn toggled(self) -> Self {
        match self {
            Self::Wrap => Self::Scroll,
            Self::Scroll => Self::Wrap,
        }
    }

    const fn storage_value(self) -> &'static str {
        match self {
            Self::Wrap => "wrap",
            Self::Scroll => "scroll",
        }
    }

    fn from_storage_value(value: &str) -> Option<Self> {
        match value {
            "wrap" => Some(Self::Wrap),
            "scroll" => Some(Self::Scroll),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct SourcePreferences {
    pub(super) font_size: SourceFontSize,
    pub(super) wrap_mode: SourceWrapMode,
}

impl fmt::Display for SourcePreferences {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}:{}",
            self.font_size.px(),
            self.wrap_mode.storage_value()
        )
    }
}

impl FromStr for SourcePreferences {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let preferences = value.split_once(':').and_then(|(font_size, wrap_mode)| {
            Some(Self {
                font_size: SourceFontSize::from_px_value(font_size)?,
                wrap_mode: SourceWrapMode::from_storage_value(wrap_mode)?,
            })
        });
        Ok(preferences.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_sizes_snap_to_the_nearest_available_size() {
        for (px, size) in [
            (0.0, SourceFontSize::Px10),
            (14.9, SourceFontSize::Px14),
            (22.5, SourceFontSize::Px24),
            (1_000.0, SourceFontSize::Px28),
        ] {
            assert_eq!(SourceFontSize::nearest_to_px(px), size, "{px}");
        }
    }

    #[test]
    fn invalid_storage_cannot_create_unreadable_font_sizes() {
        for value in ["0:wrap", "255:scroll", "14:unknown", "", "garbage"] {
            assert_eq!(
                value.parse::<SourcePreferences>().unwrap(),
                SourcePreferences::default()
            );
        }
        assert_eq!(
            "18:scroll".parse::<SourcePreferences>().unwrap(),
            SourcePreferences {
                font_size: SourceFontSize::Px18,
                wrap_mode: SourceWrapMode::Scroll,
            }
        );
    }

    #[test]
    fn stored_preferences_keep_the_pixel_and_wrap_format() {
        let preferences = SourcePreferences {
            font_size: SourceFontSize::Px12,
            wrap_mode: SourceWrapMode::Wrap,
        };
        assert_eq!(preferences.to_string(), "12:wrap");
        assert_eq!(SourcePreferences::default().to_string(), "14:wrap");
    }
}
