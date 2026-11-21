use std::collections::BTreeMap;

use nutype::nutype;

use crate::{
    CmdPaletteMenuId, SetField, rgb_color::RgbColor, terminal_activity::TerminalTool,
    terminal_controls::TerminalControlsId, terminal_keybar::TerminalKeybarId,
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

    fn layout(id: i64) -> TerminalLayout {
        TerminalLayout::new(
            TerminalLayoutId::try_new(id).unwrap(),
            TerminalLayoutConfiguration::new(
                TerminalLayoutTitle::try_new(format!("layout {id}")).unwrap(),
                TerminalLayoutIcon::try_new("terminal".to_owned()).unwrap(),
                RgbColor::try_new("#f47700").unwrap(),
                CmdPaletteMenuId::try_new(1).unwrap(),
                TerminalKeybarId::try_new(1).unwrap(),
                TerminalControlsId::try_new(1).unwrap(),
            ),
        )
    }

    #[test]
    fn a_session_shows_its_tool_s_layout_then_the_project_s_then_the_profile_s() {
        let [fallback, profile, project, pwf, unlisted] =
            [1, 2, 3, 4, 9].map(|id| TerminalLayoutId::try_new(id).unwrap());
        let catalog = TerminalLayoutCatalog::try_new(
            [1, 2, 3, 4].map(layout).to_vec(),
            fallback,
            BTreeMap::from([(TerminalTool::Pwf, pwf)]),
        )
        .unwrap();
        let chosen = ProjectTerminalLayout::selected(project);
        let inherited = ProjectTerminalLayout::default();

        assert_eq!(
            catalog.session_layout_id(Some(TerminalTool::Pwf), chosen, Some(profile)),
            pwf
        );
        assert_eq!(
            catalog.session_layout_id(Some(TerminalTool::Gtl), chosen, Some(profile)),
            project,
            "a tool without a layout of its own shows the session's usual one"
        );
        assert_eq!(
            catalog.session_layout_id(None, chosen, Some(profile)),
            project
        );
        assert_eq!(
            catalog.session_layout_id(None, inherited, Some(profile)),
            profile
        );
        assert_eq!(catalog.session_layout_id(None, inherited, None), fallback);
        assert_eq!(
            catalog.session_layout_id(
                None,
                ProjectTerminalLayout::selected(unlisted),
                Some(profile)
            ),
            profile,
            "a choice the catalog does not list gives way"
        );
        assert_eq!(
            catalog.session_layout_id(None, inherited, Some(unlisted)),
            fallback
        );
    }

    #[test]
    fn a_catalog_refuses_a_tool_layout_it_does_not_list() {
        let personal = TerminalLayoutId::try_new(1).unwrap();
        let listed = TerminalLayoutId::try_new(2).unwrap();
        let catalog = TerminalLayoutCatalog::try_new(
            vec![layout(1), layout(2)],
            personal,
            BTreeMap::from([(TerminalTool::Pwf, listed)]),
        )
        .unwrap();
        assert_eq!(catalog.tool_layout_id(TerminalTool::Pwf), Some(listed));
        assert_eq!(catalog.tool_layout_id(TerminalTool::Gtl), None);
        assert!(
            TerminalLayoutCatalog::try_new(
                vec![layout(1)],
                personal,
                BTreeMap::from([(TerminalTool::Gtl, listed)]),
            )
            .is_err()
        );
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayoutCatalog {
    layouts: Vec<TerminalLayout>,
    default_layout_id: TerminalLayoutId,
    tool_layout_ids: BTreeMap<TerminalTool, TerminalLayoutId>,
}
impl TerminalLayoutCatalog {
    /// A catalog whose default and tool layouts are among its layouts; a tool missing from
    /// `tool_layout_ids` has no layout of its own.
    pub fn try_new(
        layouts: Vec<TerminalLayout>,
        default_layout_id: TerminalLayoutId,
        tool_layout_ids: BTreeMap<TerminalTool, TerminalLayoutId>,
    ) -> Result<Self, TerminalLayoutCatalogError> {
        let mut ids = std::collections::HashSet::new();
        if layouts.len() > 256
            || layouts.iter().any(|layout| !ids.insert(layout.id()))
            || !ids.contains(&default_layout_id)
            || tool_layout_ids.values().any(|id| !ids.contains(id))
        {
            return Err(TerminalLayoutCatalogError);
        }
        Ok(Self {
            layouts,
            default_layout_id,
            tool_layout_ids,
        })
    }
    /// The layout a session shows: while `tool` is in front of it, that tool's layout if it has
    /// one, else the project's selection, then the profile's default, then the catalog's default.
    /// A choice the catalog does not list gives way to the next.
    #[must_use]
    pub fn session_layout_id(
        &self,
        tool: Option<TerminalTool>,
        project: ProjectTerminalLayout,
        profile: Option<TerminalLayoutId>,
    ) -> TerminalLayoutId {
        let tool = tool.and_then(|tool| self.tool_layout_id(tool));
        [tool, project.selection(), profile]
            .into_iter()
            .flatten()
            .find(|id| self.layouts.iter().any(|layout| layout.id() == *id))
            .unwrap_or(self.default_layout_id)
    }
    /// The layout `tool` shows while it is in front, if it has one.
    #[must_use]
    pub fn tool_layout_id(&self, tool: TerminalTool) -> Option<TerminalLayoutId> {
        self.tool_layout_ids.get(&tool).copied()
    }
    #[must_use]
    pub const fn tool_layout_ids(&self) -> &BTreeMap<TerminalTool, TerminalLayoutId> {
        &self.tool_layout_ids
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
#[error("terminal layout catalog must contain unique layouts, its default, and its tools' layouts")]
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
