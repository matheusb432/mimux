use std::{
    collections::{HashMap, HashSet},
    fmt::{Debug, Display},
    hash::Hash,
    str::FromStr,
};

use nutype::nutype;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::profiles::ProfileName;

pub const CMD_PALETTE_ACTIONS_MAX: usize = 256;
pub const CMD_PALETTE_MENUS_PER_PROFILE_MAX: usize = 64;
pub const CMD_PALETTE_MENU_ENTRIES_MAX: usize = 16;

#[nutype(
    validate(greater = 0),
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        AsRef,
        Display,
        Serialize,
        Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema)
)]
pub struct CmdPaletteActionId(i64);

#[nutype(
    validate(greater = 0),
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        AsRef,
        Display,
        Serialize,
        Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema)
)]
pub struct CmdPaletteMenuId(i64);

#[nutype(
    validate(greater = 0),
    derive(
        Debug,
        Clone,
        Copy,
        PartialEq,
        Eq,
        PartialOrd,
        Ord,
        Hash,
        AsRef,
        Display,
        Serialize,
        Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema)
)]
pub struct CmdPaletteMenuDraftId(u32);

#[nutype(
    sanitize(trim),
    validate(predicate = is_cmd_palette_item_label),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, Serialize, Deserialize),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct CmdPaletteItemLabel(String);

#[nutype(
    validate(predicate = is_cmd_palette_icon),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, Serialize, Deserialize),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct CmdPaletteIcon(String);

#[nutype(
    validate(predicate = is_cmd_palette_action_text),
    derive(Debug, Clone, PartialEq, Eq, Hash, AsRef, Display, Serialize, Deserialize),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct CmdPaletteActionText(String);

#[nutype(
    validate(predicate = is_cmd_palette_keypress_key),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, Serialize, Deserialize),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct CmdPaletteKeypressKey(String);

impl CmdPaletteKeypressKey {
    #[must_use]
    pub fn is_printable_character(&self) -> bool {
        self.as_ref().len() == 1
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CmdPaletteKeypressModifier {
    Control,
    Alt,
}

impl CmdPaletteKeypressModifier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
        }
    }
}

impl Display for CmdPaletteKeypressModifier {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CmdPaletteKeypressModifier {
    type Err = CmdPaletteKeypressModifierError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "control" => Ok(Self::Control),
            "alt" => Ok(Self::Alt),
            _ => Err(CmdPaletteKeypressModifierError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteKeypress {
    key: CmdPaletteKeypressKey,
    modifier: Option<CmdPaletteKeypressModifier>,
}

impl CmdPaletteKeypress {
    pub fn try_new(
        key: CmdPaletteKeypressKey,
        modifier: Option<CmdPaletteKeypressModifier>,
    ) -> Result<Self, CmdPaletteKeypressError> {
        if modifier.is_some() && !key.is_printable_character() {
            return Err(CmdPaletteKeypressError::ModifiedSpecialKey { key });
        }
        if modifier == Some(CmdPaletteKeypressModifier::Control)
            && !key.as_ref().bytes().all(|byte| byte.is_ascii_alphabetic())
        {
            return Err(CmdPaletteKeypressError::ControlRequiresAsciiLetter { key });
        }

        Ok(Self { key, modifier })
    }

    #[must_use]
    pub fn key(&self) -> &CmdPaletteKeypressKey {
        &self.key
    }

    #[must_use]
    pub const fn modifier(&self) -> Option<CmdPaletteKeypressModifier> {
        self.modifier
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CmdPaletteActionKind {
    Keypress,
    Text,
}

impl CmdPaletteActionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Keypress => "keypress",
            Self::Text => "text",
        }
    }
}

impl Display for CmdPaletteActionKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CmdPaletteActionKind {
    type Err = CmdPaletteActionKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "keypress" => Ok(Self::Keypress),
            "text" => Ok(Self::Text),
            _ => Err(CmdPaletteActionKindError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CmdPaletteActionDefinition {
    Keypress(CmdPaletteKeypress),
    Text(CmdPaletteActionText),
}

impl CmdPaletteActionDefinition {
    #[must_use]
    pub const fn kind(&self) -> CmdPaletteActionKind {
        match self {
            Self::Keypress(_) => CmdPaletteActionKind::Keypress,
            Self::Text(_) => CmdPaletteActionKind::Text,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteActionConfiguration {
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    definition: CmdPaletteActionDefinition,
}

impl CmdPaletteActionConfiguration {
    #[must_use]
    pub const fn new(
        label: CmdPaletteItemLabel,
        icon: CmdPaletteIcon,
        definition: CmdPaletteActionDefinition,
    ) -> Self {
        Self {
            label,
            icon,
            definition,
        }
    }

    #[must_use]
    pub const fn label(&self) -> &CmdPaletteItemLabel {
        &self.label
    }

    #[must_use]
    pub const fn icon(&self) -> &CmdPaletteIcon {
        &self.icon
    }

    #[must_use]
    pub const fn definition(&self) -> &CmdPaletteActionDefinition {
        &self.definition
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteAction {
    id: CmdPaletteActionId,
    configuration: CmdPaletteActionConfiguration,
}

impl CmdPaletteAction {
    #[must_use]
    pub const fn new(id: CmdPaletteActionId, configuration: CmdPaletteActionConfiguration) -> Self {
        Self { id, configuration }
    }

    #[must_use]
    pub const fn id(&self) -> CmdPaletteActionId {
        self.id
    }

    #[must_use]
    pub fn label(&self) -> &CmdPaletteItemLabel {
        self.configuration.label()
    }

    #[must_use]
    pub fn icon(&self) -> &CmdPaletteIcon {
        self.configuration.icon()
    }

    #[must_use]
    pub const fn definition(&self) -> &CmdPaletteActionDefinition {
        self.configuration.definition()
    }

    #[must_use]
    pub const fn configuration(&self) -> &CmdPaletteActionConfiguration {
        &self.configuration
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CmdPaletteBuiltInAction {
    OpenTerminalPicker,
    PasteClipboard,
    BeginSelection,
    OpenSettings,
    CycleTheme,
    Reconnect,
}

impl CmdPaletteBuiltInAction {
    pub const PROFILE_DEFAULTS: [Self; 6] = [
        Self::OpenTerminalPicker,
        Self::PasteClipboard,
        Self::BeginSelection,
        Self::OpenSettings,
        Self::CycleTheme,
        Self::Reconnect,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenTerminalPicker => "open_terminal_picker",
            Self::PasteClipboard => "paste_clipboard",
            Self::BeginSelection => "begin_selection",
            Self::OpenSettings => "open_settings",
            Self::CycleTheme => "cycle_theme",
            Self::Reconnect => "reconnect",
        }
    }
}

impl Display for CmdPaletteBuiltInAction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for CmdPaletteBuiltInAction {
    type Err = CmdPaletteBuiltInActionError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "open_terminal_picker" => Ok(Self::OpenTerminalPicker),
            "paste_clipboard" => Ok(Self::PasteClipboard),
            "begin_selection" => Ok(Self::BeginSelection),
            "open_settings" => Ok(Self::OpenSettings),
            "cycle_theme" => Ok(Self::CycleTheme),
            "reconnect" => Ok(Self::Reconnect),
            _ => Err(CmdPaletteBuiltInActionError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum CmdPaletteMenuTarget<MenuId> {
    CmdPaletteAction(CmdPaletteActionId),
    BuiltIn(CmdPaletteBuiltInAction),
    Menu(MenuId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenu<MenuId> {
    id: MenuId,
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    entries: Vec<CmdPaletteMenuTarget<MenuId>>,
}

impl<MenuId> CmdPaletteMenu<MenuId> {
    #[must_use]
    pub fn new(
        id: MenuId,
        label: CmdPaletteItemLabel,
        icon: CmdPaletteIcon,
        entries: Vec<CmdPaletteMenuTarget<MenuId>>,
    ) -> Self {
        Self {
            id,
            label,
            icon,
            entries,
        }
    }

    #[must_use]
    pub const fn id(&self) -> &MenuId {
        &self.id
    }

    #[must_use]
    pub fn label(&self) -> &CmdPaletteItemLabel {
        &self.label
    }

    #[must_use]
    pub fn icon(&self) -> &CmdPaletteIcon {
        &self.icon
    }

    #[must_use]
    pub fn entries(&self) -> &[CmdPaletteMenuTarget<MenuId>] {
        &self.entries
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuGraph<MenuId> {
    root_menu_id: MenuId,
    menus: Vec<CmdPaletteMenu<MenuId>>,
}

impl<MenuId> CmdPaletteMenuGraph<MenuId>
where
    MenuId: Copy + Debug + Display + Eq + Hash,
{
    pub fn try_new(
        root_menu_id: MenuId,
        menus: Vec<CmdPaletteMenu<MenuId>>,
    ) -> Result<Self, CmdPaletteMenuGraphError<MenuId>> {
        if menus.is_empty() {
            return Err(CmdPaletteMenuGraphError::Empty);
        }
        if menus.len() > CMD_PALETTE_MENUS_PER_PROFILE_MAX {
            return Err(CmdPaletteMenuGraphError::TooManyMenus {
                count: menus.len(),
                max: CMD_PALETTE_MENUS_PER_PROFILE_MAX,
            });
        }

        let mut menu_indices = HashMap::with_capacity(menus.len());
        let mut menu_labels = HashSet::with_capacity(menus.len());
        for (index, menu) in menus.iter().enumerate() {
            if menu.entries.is_empty() {
                return Err(CmdPaletteMenuGraphError::MenuEmpty { menu_id: menu.id });
            }
            if menu.entries.len() > CMD_PALETTE_MENU_ENTRIES_MAX {
                return Err(CmdPaletteMenuGraphError::TooManyEntries {
                    menu_id: menu.id,
                    count: menu.entries.len(),
                    max: CMD_PALETTE_MENU_ENTRIES_MAX,
                });
            }
            if menu_indices.insert(menu.id, index).is_some() {
                return Err(CmdPaletteMenuGraphError::DuplicateMenu { menu_id: menu.id });
            }
            if !menu_labels.insert(menu.label.clone()) {
                return Err(CmdPaletteMenuGraphError::DuplicateLabel {
                    label: menu.label.clone(),
                });
            }
            let mut targets = HashSet::with_capacity(menu.entries.len());
            if let Some(target) = menu
                .entries
                .iter()
                .find(|target| !targets.insert((*target).clone()))
            {
                return Err(CmdPaletteMenuGraphError::DuplicateTarget {
                    menu_id: menu.id,
                    target: target.clone(),
                });
            }
        }

        if !menu_indices.contains_key(&root_menu_id) {
            return Err(CmdPaletteMenuGraphError::RootNotFound {
                menu_id: root_menu_id,
            });
        }
        for menu in &menus {
            if let Some(missing_menu_id) = menu.entries.iter().find_map(|target| match target {
                CmdPaletteMenuTarget::Menu(menu_id) if !menu_indices.contains_key(menu_id) => {
                    Some(*menu_id)
                }
                _ => None,
            }) {
                return Err(CmdPaletteMenuGraphError::TargetMenuNotFound {
                    source_menu_id: menu.id,
                    target_menu_id: missing_menu_id,
                });
            }
        }

        let mut visiting = HashSet::with_capacity(menus.len());
        let mut visited = HashSet::with_capacity(menus.len());
        visit_menu(
            root_menu_id,
            &menus,
            &menu_indices,
            &mut visiting,
            &mut visited,
        )?;
        if let Some(menu_id) = menus
            .iter()
            .find(|menu| !visited.contains(&menu.id))
            .map(|menu| menu.id)
        {
            return Err(CmdPaletteMenuGraphError::UnreachableMenu { menu_id });
        }

        Ok(Self {
            root_menu_id,
            menus,
        })
    }

    #[must_use]
    pub const fn root_menu_id(&self) -> &MenuId {
        &self.root_menu_id
    }

    #[must_use]
    pub fn menus(&self) -> &[CmdPaletteMenu<MenuId>] {
        &self.menus
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileCmdPalette {
    profile_name: ProfileName,
    graph: CmdPaletteMenuGraph<CmdPaletteMenuId>,
}

impl ProfileCmdPalette {
    #[must_use]
    pub const fn new(
        profile_name: ProfileName,
        graph: CmdPaletteMenuGraph<CmdPaletteMenuId>,
    ) -> Self {
        Self {
            profile_name,
            graph,
        }
    }

    #[must_use]
    pub const fn profile_name(&self) -> &ProfileName {
        &self.profile_name
    }

    #[must_use]
    pub const fn graph(&self) -> &CmdPaletteMenuGraph<CmdPaletteMenuId> {
        &self.graph
    }
}

fn visit_menu<MenuId>(
    menu_id: MenuId,
    menus: &[CmdPaletteMenu<MenuId>],
    menu_indices: &HashMap<MenuId, usize>,
    visiting: &mut HashSet<MenuId>,
    visited: &mut HashSet<MenuId>,
) -> Result<(), CmdPaletteMenuGraphError<MenuId>>
where
    MenuId: Copy + Debug + Display + Eq + Hash,
{
    if visited.contains(&menu_id) {
        return Ok(());
    }
    if !visiting.insert(menu_id) {
        return Err(CmdPaletteMenuGraphError::Cycle { menu_id });
    }

    let menu = &menus[menu_indices[&menu_id]];
    for target_menu_id in menu.entries.iter().filter_map(|target| match target {
        CmdPaletteMenuTarget::Menu(target_menu_id) => Some(*target_menu_id),
        CmdPaletteMenuTarget::CmdPaletteAction(_) | CmdPaletteMenuTarget::BuiltIn(_) => None,
    }) {
        visit_menu(target_menu_id, menus, menu_indices, visiting, visited)?;
    }

    visiting.remove(&menu_id);
    visited.insert(menu_id);
    Ok(())
}

#[derive(Debug, Error)]
pub enum CmdPaletteMenuGraphError<MenuId>
where
    MenuId: Debug + Display,
{
    #[error("command palette menu graph cannot be empty")]
    Empty,
    #[error("command palette menu graph has {count} menus; maximum is {max}")]
    TooManyMenus { count: usize, max: usize },
    #[error("command palette menu {menu_id} has no entries")]
    MenuEmpty { menu_id: MenuId },
    #[error("command palette menu {menu_id} has {count} entries; maximum is {max}")]
    TooManyEntries {
        menu_id: MenuId,
        count: usize,
        max: usize,
    },
    #[error("duplicate command palette menu ID {menu_id}")]
    DuplicateMenu { menu_id: MenuId },
    #[error("duplicate command palette menu label {label}")]
    DuplicateLabel { label: CmdPaletteItemLabel },
    #[error("command palette menu {menu_id} contains duplicate target {target:?}")]
    DuplicateTarget {
        menu_id: MenuId,
        target: CmdPaletteMenuTarget<MenuId>,
    },
    #[error("root command palette menu {menu_id} does not exist")]
    RootNotFound { menu_id: MenuId },
    #[error("command palette menu {source_menu_id} references unknown menu {target_menu_id}")]
    TargetMenuNotFound {
        source_menu_id: MenuId,
        target_menu_id: MenuId,
    },
    #[error("command palette menu graph contains a cycle through menu {menu_id}")]
    Cycle { menu_id: MenuId },
    #[error("command palette menu {menu_id} is unreachable from the root menu")]
    UnreachableMenu { menu_id: MenuId },
}

#[derive(Debug, Error)]
pub enum CmdPaletteKeypressError {
    #[error("special key {key} cannot have a modifier")]
    ModifiedSpecialKey { key: CmdPaletteKeypressKey },
    #[error("Control requires an ASCII letter, not {key}")]
    ControlRequiresAsciiLetter { key: CmdPaletteKeypressKey },
}

#[derive(Debug, Error)]
#[error("unknown command palette keypress modifier: {value}")]
pub struct CmdPaletteKeypressModifierError {
    value: String,
}

#[derive(Debug, Error)]
#[error("unknown command palette action kind: {value}")]
pub struct CmdPaletteActionKindError {
    value: String,
}

#[derive(Debug, Error)]
#[error("unknown built-in command palette action: {value}")]
pub struct CmdPaletteBuiltInActionError {
    value: String,
}

fn is_cmd_palette_item_label(value: &str) -> bool {
    (1..=64).contains(&value.len()) && !value.chars().any(char::is_control)
}

fn is_cmd_palette_icon(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

fn is_cmd_palette_action_text(value: &str) -> bool {
    (1..=512).contains(&value.len()) && !value.chars().any(char::is_control)
}

fn is_cmd_palette_keypress_key(value: &str) -> bool {
    (value.len() == 1
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' '))
        || matches!(
            value,
            "enter"
                | "escape"
                | "tab"
                | "backspace"
                | "arrow_up"
                | "arrow_down"
                | "arrow_left"
                | "arrow_right"
                | "home"
                | "end"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft_id(value: u32) -> CmdPaletteMenuDraftId {
        CmdPaletteMenuDraftId::try_new(value).unwrap()
    }

    fn label(value: &str) -> CmdPaletteItemLabel {
        CmdPaletteItemLabel::try_new(value).unwrap()
    }

    fn icon() -> CmdPaletteIcon {
        CmdPaletteIcon::try_new("terminal").unwrap()
    }

    fn menu(
        id: u32,
        label_value: &str,
        entries: Vec<CmdPaletteMenuTarget<CmdPaletteMenuDraftId>>,
    ) -> CmdPaletteMenu<CmdPaletteMenuDraftId> {
        CmdPaletteMenu::new(draft_id(id), label(label_value), icon(), entries)
    }

    #[test]
    fn text_accepts_literal_unicode_and_rejects_controls() {
        assert!(CmdPaletteActionText::try_new("git status --short").is_ok());
        assert!(CmdPaletteActionText::try_new("ola mundo").is_ok());
        assert!(CmdPaletteActionText::try_new("git status\n").is_err());
        assert!(CmdPaletteActionText::try_new("\u{1b}w").is_err());
    }

    #[test]
    fn keypress_rejects_modified_special_keys_and_non_letter_control_keys() {
        let alt_w = CmdPaletteKeypress::try_new(
            CmdPaletteKeypressKey::try_new("w").unwrap(),
            Some(CmdPaletteKeypressModifier::Alt),
        );
        let control_pipe = CmdPaletteKeypress::try_new(
            CmdPaletteKeypressKey::try_new("|").unwrap(),
            Some(CmdPaletteKeypressModifier::Control),
        );
        let alt_enter = CmdPaletteKeypress::try_new(
            CmdPaletteKeypressKey::try_new("enter").unwrap(),
            Some(CmdPaletteKeypressModifier::Alt),
        );

        assert!(alt_w.is_ok());
        assert!(matches!(
            control_pipe,
            Err(CmdPaletteKeypressError::ControlRequiresAsciiLetter { .. })
        ));
        assert!(matches!(
            alt_enter,
            Err(CmdPaletteKeypressError::ModifiedSpecialKey { .. })
        ));
    }

    #[test]
    fn menu_graph_accepts_shared_submenus() {
        let graph = CmdPaletteMenuGraph::try_new(
            draft_id(1),
            vec![
                menu(
                    1,
                    "Main",
                    vec![
                        CmdPaletteMenuTarget::Menu(draft_id(2)),
                        CmdPaletteMenuTarget::Menu(draft_id(3)),
                    ],
                ),
                menu(2, "Files", vec![CmdPaletteMenuTarget::Menu(draft_id(4))]),
                menu(3, "Git", vec![CmdPaletteMenuTarget::Menu(draft_id(4))]),
                menu(
                    4,
                    "Shared",
                    vec![CmdPaletteMenuTarget::BuiltIn(
                        CmdPaletteBuiltInAction::OpenSettings,
                    )],
                ),
            ],
        );

        assert!(graph.is_ok());
    }

    #[test]
    fn menu_graph_rejects_cycles_and_unreachable_menus() {
        let cycle = CmdPaletteMenuGraph::try_new(
            draft_id(1),
            vec![
                menu(1, "Main", vec![CmdPaletteMenuTarget::Menu(draft_id(2))]),
                menu(2, "Tools", vec![CmdPaletteMenuTarget::Menu(draft_id(1))]),
            ],
        );
        let unreachable = CmdPaletteMenuGraph::try_new(
            draft_id(1),
            vec![
                menu(
                    1,
                    "Main",
                    vec![CmdPaletteMenuTarget::BuiltIn(
                        CmdPaletteBuiltInAction::OpenSettings,
                    )],
                ),
                menu(
                    2,
                    "Tools",
                    vec![CmdPaletteMenuTarget::BuiltIn(
                        CmdPaletteBuiltInAction::Reconnect,
                    )],
                ),
            ],
        );

        assert!(matches!(cycle, Err(CmdPaletteMenuGraphError::Cycle { .. })));
        assert!(matches!(
            unreachable,
            Err(CmdPaletteMenuGraphError::UnreachableMenu { .. })
        ));
    }
}
