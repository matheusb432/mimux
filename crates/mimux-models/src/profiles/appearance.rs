use thiserror::Error;

use crate::{
    appearance_icons::AppearanceIcon,
    rgb_color::{RgbColor, preset_color::PresetColor},
};

/// Uses one canonical identity for aliases of the same glyph.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProfileIcon(AppearanceIcon);

impl ProfileIcon {
    pub fn try_new(value: &str) -> Result<Self, ProfileAppearanceError> {
        AppearanceIcon::find_by_id(value)
            .map(Self::from)
            .ok_or(ProfileAppearanceError::Icon)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.0.id()
    }

    /// Locates the icon in this build's shared catalog; persist `as_str()` instead.
    #[must_use]
    pub const fn catalog_index(self) -> usize {
        self.0.catalog_index()
    }

    pub fn all() -> impl Iterator<Item = Self> {
        AppearanceIcon::distinct().map(Self)
    }
}

impl From<AppearanceIcon> for ProfileIcon {
    fn from(icon: AppearanceIcon) -> Self {
        Self(icon.canonical())
    }
}

impl From<ProfileIcon> for AppearanceIcon {
    fn from(icon: ProfileIcon) -> Self {
        icon.0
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
    #[error("profile icon must belong to the appearance catalog")]
    Icon,
    #[error("profile color must be a preset")]
    Color,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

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
