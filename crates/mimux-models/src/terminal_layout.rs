use nutype::nutype;

use crate::{
    CmdPaletteMenuId, SetField, rgb_color::RgbColor, terminal_controls::TerminalControlsId,
    terminal_keybar::TerminalKeybarId,
};

#[nutype(
    validate(greater = 0),
    derive(
        FromStr, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display
    )
)]
pub struct TerminalLayoutId(i64);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TerminalLayoutTitle(String);

impl TerminalLayoutTitle {
    pub fn try_new(mut value: String) -> Result<Self, TerminalLayoutTitleError> {
        crate::text::trim(&mut value);
        if !(1..=64).contains(&value.len()) || value.chars().any(char::is_control) {
            return Err(TerminalLayoutTitleError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for TerminalLayoutTitle {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TerminalLayoutTitle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalLayoutTitleError {
    #[error("invalid TerminalLayoutTitle")]
    PredicateViolated,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TerminalLayoutIcon(String);

impl TerminalLayoutIcon {
    pub fn try_new(value: String) -> Result<Self, TerminalLayoutIconError> {
        if !((1..=64).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && !value.starts_with('-')
            && !value.ends_with('-')
            && !value.contains("--"))
        {
            return Err(TerminalLayoutIconError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for TerminalLayoutIcon {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TerminalLayoutIcon {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalLayoutIconError {
    #[error("invalid TerminalLayoutIcon")]
    PredicateViolated,
}

impl Default for TerminalLayoutIcon {
    fn default() -> Self {
        Self("terminal".to_owned())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayoutConfiguration {
    title: TerminalLayoutTitle,
    icon: TerminalLayoutIcon,
    color: RgbColor,
    menu_id: CmdPaletteMenuId,
    keybar_id: TerminalKeybarId,
    controls_id: TerminalControlsId,
}
impl TerminalLayoutConfiguration {
    #[must_use]
    pub const fn new(
        title: TerminalLayoutTitle,
        icon: TerminalLayoutIcon,
        color: RgbColor,
        menu_id: CmdPaletteMenuId,
        keybar_id: TerminalKeybarId,
        controls_id: TerminalControlsId,
    ) -> Self {
        Self {
            title,
            icon,
            color,
            menu_id,
            keybar_id,
            controls_id,
        }
    }
    #[must_use]
    pub const fn title(&self) -> &TerminalLayoutTitle {
        &self.title
    }
    #[must_use]
    pub const fn icon(&self) -> &TerminalLayoutIcon {
        &self.icon
    }
    #[must_use]
    pub const fn color(&self) -> RgbColor {
        self.color
    }
    #[must_use]
    pub const fn menu_id(&self) -> CmdPaletteMenuId {
        self.menu_id
    }
    #[must_use]
    pub const fn keybar_id(&self) -> TerminalKeybarId {
        self.keybar_id
    }
    #[must_use]
    pub const fn controls_id(&self) -> TerminalControlsId {
        self.controls_id
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayout {
    id: TerminalLayoutId,
    configuration: TerminalLayoutConfiguration,
}
impl TerminalLayout {
    #[must_use]
    pub const fn new(id: TerminalLayoutId, configuration: TerminalLayoutConfiguration) -> Self {
        Self { id, configuration }
    }
    #[must_use]
    pub const fn id(&self) -> TerminalLayoutId {
        self.id
    }
    #[must_use]
    pub const fn configuration(&self) -> &TerminalLayoutConfiguration {
        &self.configuration
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProjectTerminalLayout(Option<TerminalLayoutId>);
impl ProjectTerminalLayout {
    #[must_use]
    pub const fn selected(id: TerminalLayoutId) -> Self {
        Self(Some(id))
    }
    #[must_use]
    pub const fn selection(self) -> Option<TerminalLayoutId> {
        self.0
    }
    #[must_use]
    pub const fn resolve(self, default: TerminalLayoutId) -> TerminalLayoutId {
        match self.0 {
            Some(id) => id,
            None => default,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inheritance_tracks_the_default_but_explicit_selection_stays_fixed() {
        let personal = TerminalLayoutId::try_new(1).unwrap();
        let work = TerminalLayoutId::try_new(2).unwrap();
        let inherited = ProjectTerminalLayout::default();
        let selected = ProjectTerminalLayout::selected(personal);
        assert_ne!(inherited, selected);
        assert_eq!(inherited.selection(), None);
        assert_eq!(selected.selection(), Some(personal));
        assert_eq!(inherited.resolve(personal), personal);
        assert_eq!(selected.resolve(personal), personal);
        assert_eq!(inherited.resolve(work), work);
        assert_eq!(selected.resolve(work), personal);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayoutCatalog {
    layouts: Vec<TerminalLayout>,
    default_layout_id: TerminalLayoutId,
}
impl TerminalLayoutCatalog {
    pub fn try_new(
        layouts: Vec<TerminalLayout>,
        default_layout_id: TerminalLayoutId,
    ) -> Result<Self, TerminalLayoutCatalogError> {
        let mut ids = std::collections::HashSet::new();
        if layouts.len() > 256
            || layouts.iter().any(|layout| !ids.insert(layout.id()))
            || !ids.contains(&default_layout_id)
        {
            return Err(TerminalLayoutCatalogError);
        }
        Ok(Self {
            layouts,
            default_layout_id,
        })
    }
    #[must_use]
    pub fn layouts(&self) -> &[TerminalLayout] {
        &self.layouts
    }
    #[must_use]
    pub const fn default_layout_id(&self) -> TerminalLayoutId {
        self.default_layout_id
    }
}
#[derive(Debug, thiserror::Error)]
#[error("terminal layout catalog must contain unique layouts and its default")]
pub struct TerminalLayoutCatalogError;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalLayoutChanges {
    pub title: SetField<TerminalLayoutTitle>,
    pub icon: SetField<TerminalLayoutIcon>,
    pub color: SetField<RgbColor>,
    pub menu_id: SetField<CmdPaletteMenuId>,
    pub keybar_id: SetField<TerminalKeybarId>,
    pub controls_id: SetField<TerminalControlsId>,
}
