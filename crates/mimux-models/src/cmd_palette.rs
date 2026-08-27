use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    str::FromStr,
};

use nutype::nutype;
use thiserror::Error;

use crate::{profiles::ProfileName, terminal::terminal_control_byte};

pub const CMD_PALETTE_ACTIONS_MAX: usize = 256;
pub const CMD_PALETTE_MENUS_PER_PROFILE_MAX: usize = 64;
pub const CMD_PALETTE_MENU_ENTRIES_MAX: usize = 6;

#[nutype(
    validate(greater = 0),
    derive(
        Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,
    )
)]
pub struct CmdPaletteActionId(i64);

#[nutype(
    validate(greater = 0),
    derive(
        Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,
    )
)]
pub struct CmdPaletteMenuId(i64);

#[nutype(
    sanitize(trim),
    validate(predicate = is_cmd_palette_item_label),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct CmdPaletteItemLabel(String);

#[nutype(
    validate(predicate = is_cmd_palette_icon),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct CmdPaletteIcon(String);

#[nutype(
    validate(predicate = is_cmd_palette_action_text),
    derive(Debug, Clone, PartialEq, Eq, Hash, AsRef, Display),
)]
pub struct CmdPaletteActionText(String);

#[nutype(
    validate(predicate = is_cmd_palette_keypress_key),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct CmdPaletteKeypressKey(String);

impl CmdPaletteKeypressKey {
    #[must_use]
    pub fn is_printable_character(&self) -> bool {
        self.as_ref().len() == 1
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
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
            && key
                .as_ref()
                .chars()
                .next()
                .and_then(terminal_control_byte)
                .is_none()
        {
            return Err(CmdPaletteKeypressError::UnsupportedControlCharacter { key });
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

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CmdPaletteBuiltInAction {
    OpenTerminalPicker,
    CreateProjectSession,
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
            Self::CreateProjectSession => "create_project_session",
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
            "create_project_session" => Ok(Self::CreateProjectSession),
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
pub enum CmdPaletteMenuTarget {
    CmdPaletteAction(CmdPaletteActionId),
    BuiltIn(CmdPaletteBuiltInAction),
    Menu(CmdPaletteMenuId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenu {
    id: CmdPaletteMenuId,
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    entries: Vec<CmdPaletteMenuTarget>,
}

impl CmdPaletteMenu {
    #[must_use]
    pub fn new(
        id: CmdPaletteMenuId,
        label: CmdPaletteItemLabel,
        icon: CmdPaletteIcon,
        entries: Vec<CmdPaletteMenuTarget>,
    ) -> Self {
        Self {
            id,
            label,
            icon,
            entries,
        }
    }

    #[must_use]
    pub const fn id(&self) -> CmdPaletteMenuId {
        self.id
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
    pub fn entries(&self) -> &[CmdPaletteMenuTarget] {
        &self.entries
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuGraph {
    root_menu_id: CmdPaletteMenuId,
    menus: Vec<CmdPaletteMenu>,
}

impl CmdPaletteMenuGraph {
    pub fn try_new(
        root_menu_id: CmdPaletteMenuId,
        menus: Vec<CmdPaletteMenu>,
    ) -> Result<Self, CmdPaletteMenuGraphError> {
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
    pub const fn root_menu_id(&self) -> CmdPaletteMenuId {
        self.root_menu_id
    }

    #[must_use]
    pub fn menus(&self) -> &[CmdPaletteMenu] {
        &self.menus
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileCmdPalette {
    profile_name: ProfileName,
    graph: CmdPaletteMenuGraph,
    actions: Vec<CmdPaletteAction>,
}

impl ProfileCmdPalette {
    pub fn try_new(
        profile_name: ProfileName,
        graph: CmdPaletteMenuGraph,
        actions: Vec<CmdPaletteAction>,
    ) -> Result<Self, ProfileCmdPaletteError> {
        let referenced_action_ids = graph
            .menus()
            .iter()
            .flat_map(CmdPaletteMenu::entries)
            .filter_map(|target| match target {
                CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id) => {
                    Some(*cmd_palette_action_id)
                }
                CmdPaletteMenuTarget::BuiltIn(_) | CmdPaletteMenuTarget::Menu(_) => None,
            })
            .collect::<HashSet<_>>();
        let mut action_ids = HashSet::with_capacity(actions.len());
        if let Some(action) = actions
            .iter()
            .find(|action| !action_ids.insert(action.id()))
        {
            return Err(ProfileCmdPaletteError::DuplicateAction {
                cmd_palette_action_id: action.id(),
            });
        }
        if let Some(cmd_palette_action_id) = graph
            .menus()
            .iter()
            .flat_map(CmdPaletteMenu::entries)
            .find_map(|target| match target {
                CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id)
                    if !action_ids.contains(cmd_palette_action_id) =>
                {
                    Some(*cmd_palette_action_id)
                }
                CmdPaletteMenuTarget::CmdPaletteAction(_)
                | CmdPaletteMenuTarget::BuiltIn(_)
                | CmdPaletteMenuTarget::Menu(_) => None,
            })
        {
            return Err(ProfileCmdPaletteError::ActionNotFound {
                cmd_palette_action_id,
            });
        }
        if let Some(cmd_palette_action_id) = actions
            .iter()
            .map(CmdPaletteAction::id)
            .find(|cmd_palette_action_id| !referenced_action_ids.contains(cmd_palette_action_id))
        {
            return Err(ProfileCmdPaletteError::UnreferencedAction {
                cmd_palette_action_id,
            });
        }

        Ok(Self {
            profile_name,
            graph,
            actions,
        })
    }

    #[must_use]
    pub const fn profile_name(&self) -> &ProfileName {
        &self.profile_name
    }

    #[must_use]
    pub const fn graph(&self) -> &CmdPaletteMenuGraph {
        &self.graph
    }

    #[must_use]
    pub fn actions(&self) -> &[CmdPaletteAction] {
        &self.actions
    }

    #[must_use]
    pub fn action(&self, cmd_palette_action_id: CmdPaletteActionId) -> Option<&CmdPaletteAction> {
        self.actions
            .iter()
            .find(|action| action.id() == cmd_palette_action_id)
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ProfileCmdPaletteError {
    #[error("duplicate expanded command palette action {cmd_palette_action_id}")]
    DuplicateAction {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("referenced command palette action {cmd_palette_action_id} is not expanded")]
    ActionNotFound {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("expanded command palette action {cmd_palette_action_id} is not referenced")]
    UnreferencedAction {
        cmd_palette_action_id: CmdPaletteActionId,
    },
}

fn visit_menu(
    menu_id: CmdPaletteMenuId,
    menus: &[CmdPaletteMenu],
    menu_indices: &HashMap<CmdPaletteMenuId, usize>,
    visiting: &mut HashSet<CmdPaletteMenuId>,
    visited: &mut HashSet<CmdPaletteMenuId>,
) -> Result<(), CmdPaletteMenuGraphError> {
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
pub enum CmdPaletteMenuGraphError {
    #[error("command palette menu graph cannot be empty")]
    Empty,
    #[error("command palette menu graph has {count} menus; maximum is {max}")]
    TooManyMenus { count: usize, max: usize },
    #[error("command palette menu {menu_id} has no entries")]
    MenuEmpty { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {menu_id} has {count} entries; maximum is {max}")]
    TooManyEntries {
        menu_id: CmdPaletteMenuId,
        count: usize,
        max: usize,
    },
    #[error("duplicate command palette menu ID {menu_id}")]
    DuplicateMenu { menu_id: CmdPaletteMenuId },
    #[error("duplicate command palette menu label {label}")]
    DuplicateLabel { label: CmdPaletteItemLabel },
    #[error("command palette menu {menu_id} contains duplicate target {target:?}")]
    DuplicateTarget {
        menu_id: CmdPaletteMenuId,
        target: CmdPaletteMenuTarget,
    },
    #[error("root command palette menu {menu_id} does not exist")]
    RootNotFound { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {source_menu_id} references unknown menu {target_menu_id}")]
    TargetMenuNotFound {
        source_menu_id: CmdPaletteMenuId,
        target_menu_id: CmdPaletteMenuId,
    },
    #[error("command palette menu graph contains a cycle through menu {menu_id}")]
    Cycle { menu_id: CmdPaletteMenuId },
    #[error("command palette menu {menu_id} is unreachable from the root menu")]
    UnreachableMenu { menu_id: CmdPaletteMenuId },
}

#[derive(Debug, Error)]
pub enum CmdPaletteKeypressError {
    #[error("special key {key} cannot have a modifier")]
    ModifiedSpecialKey { key: CmdPaletteKeypressKey },
    #[error("Control does not support {key}")]
    UnsupportedControlCharacter { key: CmdPaletteKeypressKey },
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

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    fn label(value: &str) -> CmdPaletteItemLabel {
        CmdPaletteItemLabel::try_new(value).unwrap()
    }

    fn icon() -> CmdPaletteIcon {
        CmdPaletteIcon::try_new("terminal").unwrap()
    }

    fn menu(id: i64, label_value: &str, entries: Vec<CmdPaletteMenuTarget>) -> CmdPaletteMenu {
        CmdPaletteMenu::new(menu_id(id), label(label_value), icon(), entries)
    }

    fn action(id: i64) -> CmdPaletteAction {
        CmdPaletteAction::new(
            CmdPaletteActionId::try_new(id).unwrap(),
            CmdPaletteActionConfiguration::new(
                label(&format!("Action {id}")),
                icon(),
                CmdPaletteActionDefinition::Text(
                    CmdPaletteActionText::try_new(format!("action-{id}")).unwrap(),
                ),
            ),
        )
    }

    fn profile_name() -> ProfileName {
        ProfileName::try_new("work").unwrap()
    }

    #[test]
    fn command_palette_identities_require_positive_integers() {
        assert!(CmdPaletteActionId::try_new(-1).is_err());
        assert!(CmdPaletteActionId::try_new(0).is_err());
        assert!(CmdPaletteActionId::try_new(1).is_ok());
        assert!(CmdPaletteMenuId::try_new(-1).is_err());
        assert!(CmdPaletteMenuId::try_new(0).is_err());
        assert!(CmdPaletteMenuId::try_new(1).is_ok());
    }

    #[test]
    fn text_accepts_literal_unicode_and_rejects_controls() {
        assert!(CmdPaletteActionText::try_new("git status --short").is_ok());
        assert!(CmdPaletteActionText::try_new("ola mundo").is_ok());
        assert!(CmdPaletteActionText::try_new("git status\n").is_err());
        assert!(CmdPaletteActionText::try_new("\u{1b}w").is_err());
    }

    #[test]
    fn keypress_rejects_modified_special_keys_and_unsupported_control_characters() {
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
            Err(CmdPaletteKeypressError::UnsupportedControlCharacter { .. })
        ));
        assert!(matches!(
            alt_enter,
            Err(CmdPaletteKeypressError::ModifiedSpecialKey { .. })
        ));
    }

    #[test]
    fn keypress_accepts_every_supported_terminal_control_character() {
        for character in
            " @2ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz[3\\4]5^6_/7?8".chars()
        {
            let keypress = CmdPaletteKeypress::try_new(
                CmdPaletteKeypressKey::try_new(character.to_string()).unwrap(),
                Some(CmdPaletteKeypressModifier::Control),
            );

            assert!(keypress.is_ok(), "Control mapping for {character:?}");
        }
    }

    #[test]
    fn menu_graph_accepts_shared_submenus() {
        let graph = CmdPaletteMenuGraph::try_new(
            menu_id(1),
            vec![
                menu(
                    1,
                    "Main",
                    vec![
                        CmdPaletteMenuTarget::Menu(menu_id(2)),
                        CmdPaletteMenuTarget::Menu(menu_id(3)),
                    ],
                ),
                menu(2, "Files", vec![CmdPaletteMenuTarget::Menu(menu_id(4))]),
                menu(3, "Git", vec![CmdPaletteMenuTarget::Menu(menu_id(4))]),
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
            menu_id(1),
            vec![
                menu(1, "Main", vec![CmdPaletteMenuTarget::Menu(menu_id(2))]),
                menu(2, "Tools", vec![CmdPaletteMenuTarget::Menu(menu_id(1))]),
            ],
        );
        let unreachable = CmdPaletteMenuGraph::try_new(
            menu_id(1),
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

    #[test]
    fn profile_palette_requires_exactly_the_referenced_actions() {
        let graph = || {
            CmdPaletteMenuGraph::try_new(
                menu_id(1),
                vec![menu(
                    1,
                    "Main",
                    vec![CmdPaletteMenuTarget::CmdPaletteAction(
                        CmdPaletteActionId::try_new(1).unwrap(),
                    )],
                )],
            )
            .unwrap()
        };

        assert_eq!(
            ProfileCmdPalette::try_new(profile_name(), graph(), Vec::new()),
            Err(ProfileCmdPaletteError::ActionNotFound {
                cmd_palette_action_id: CmdPaletteActionId::try_new(1).unwrap(),
            })
        );
        assert_eq!(
            ProfileCmdPalette::try_new(profile_name(), graph(), vec![action(1), action(1)]),
            Err(ProfileCmdPaletteError::DuplicateAction {
                cmd_palette_action_id: CmdPaletteActionId::try_new(1).unwrap(),
            })
        );
        assert_eq!(
            ProfileCmdPalette::try_new(profile_name(), graph(), vec![action(1), action(2)]),
            Err(ProfileCmdPaletteError::UnreferencedAction {
                cmd_palette_action_id: CmdPaletteActionId::try_new(2).unwrap(),
            })
        );
        assert!(ProfileCmdPalette::try_new(profile_name(), graph(), vec![action(1)]).is_ok());
    }

    #[test]
    fn menu_graph_rejects_more_entries_than_the_orbit_can_render() {
        let entries = CmdPaletteBuiltInAction::PROFILE_DEFAULTS
            .into_iter()
            .map(CmdPaletteMenuTarget::BuiltIn)
            .chain(std::iter::once(CmdPaletteMenuTarget::CmdPaletteAction(
                CmdPaletteActionId::try_new(1).unwrap(),
            )))
            .collect();

        assert!(matches!(
            CmdPaletteMenuGraph::try_new(menu_id(1), vec![menu(1, "Main", entries)]),
            Err(CmdPaletteMenuGraphError::TooManyEntries {
                count: 7,
                max: CMD_PALETTE_MENU_ENTRIES_MAX,
                ..
            })
        ));
    }
}
