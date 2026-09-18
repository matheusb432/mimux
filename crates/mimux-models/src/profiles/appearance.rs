use std::collections::HashSet;

use thiserror::Error;

use crate::rgb_color::{RgbColor, preset_color::PresetColor};

macro_rules! profile_icon_options {
    ($(($id:literal, $label:literal, $icon:ident),)*) => {
        const ICON_OPTIONS: &[(&str, &str)] = &[$(($id, stringify!($icon)),)*];
    };
}

crate::appearance_icon_catalog!(profile_icon_options);

/// Uses one canonical identity for aliases of the same Lucide glyph.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProfileIcon(usize);

impl ProfileIcon {
    pub fn try_new(value: &str) -> Result<Self, ProfileAppearanceError> {
        let (_, glyph) = ICON_OPTIONS
            .iter()
            .find(|(id, _)| *id == value)
            .ok_or(ProfileAppearanceError::Icon)?;
        let index = ICON_OPTIONS
            .iter()
            .position(|(_, candidate)| candidate == glyph)
            .ok_or(ProfileAppearanceError::Icon)?;
        Ok(Self(index))
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        ICON_OPTIONS[self.0].0
    }

    /// Locates the icon in this build's shared catalog; persist `as_str()` instead.
    #[must_use]
    pub const fn catalog_index(self) -> usize {
        self.0
    }

    pub fn all() -> impl Iterator<Item = Self> {
        let mut glyphs = HashSet::new();
        ICON_OPTIONS
            .iter()
            .enumerate()
            .filter_map(move |(index, (_, glyph))| glyphs.insert(glyph).then_some(Self(index)))
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProfileAppearance {
    icon: ProfileIcon,
    color: PresetColor,
}

impl ProfileAppearance {
    #[must_use]
    pub const fn new(icon: ProfileIcon, color: PresetColor) -> Self {
        Self { icon, color }
    }

    pub fn try_new(icon: &str, color: &str) -> Result<Self, ProfileAppearanceError> {
        let color = RgbColor::try_new(color).map_err(|_| ProfileAppearanceError::Color)?;
        Ok(Self::new(
            ProfileIcon::try_new(icon)?,
            color
                .try_into()
                .map_err(|_| ProfileAppearanceError::Color)?,
        ))
    }

    #[must_use]
    pub const fn icon(self) -> ProfileIcon {
        self.icon
    }

    #[must_use]
    pub const fn color(self) -> PresetColor {
        self.color
    }

    /// Visits every supported pair once, varying both icon and color in early assignments.
    pub fn candidates() -> impl Iterator<Item = Self> {
        (0..PresetColor::ALL.len()).flat_map(|offset| {
            ProfileIcon::all().enumerate().map(move |(index, icon)| {
                Self::new(
                    icon,
                    PresetColor::ALL[(index + offset) % PresetColor::ALL.len()],
                )
            })
        })
    }
}

#[derive(Debug, Error)]
pub enum ProfileAppearanceError {
    #[error("profile icon must belong to the Lucide catalog")]
    Icon,
    #[error("profile color must be a preset")]
    Color,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_normalizes_aliases_and_color_case_and_rejects_unsupported_choices() {
        assert_eq!(
            ProfileAppearance::try_new("code", "#EF72A8").unwrap(),
            ProfileAppearance::try_new("code-2", "#ef72a8").unwrap(),
        );
        assert!(ProfileAppearance::try_new("unknown-icon", "#ef72a8").is_err());
        assert!(ProfileAppearance::try_new("code", "#ef72a9").is_err());
    }

    #[test]
    fn allocation_visits_every_pair_without_alias_collisions() {
        let mut candidates = ProfileAppearance::candidates();
        let first = candidates.next().unwrap();
        let second = candidates.next().unwrap();
        assert_ne!(first.icon(), second.icon());
        assert_ne!(first.color(), second.color());
        let mut pairs = HashSet::from([first, second]);
        for candidate in candidates {
            assert!(pairs.insert(candidate));
        }
        for icon in ProfileIcon::all() {
            for color in PresetColor::ALL {
                assert!(pairs.contains(&ProfileAppearance::new(icon, color)));
            }
        }
    }
}
