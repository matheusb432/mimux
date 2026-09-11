use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
    str::FromStr,
};

use nutype::nutype;
use thiserror::Error;

use crate::{ProfileId, ProfileName, rgb_color::RgbColor, terminal::terminal_control_byte};

pub const CMD_PALETTE_ACTIONS_MAX: usize = 256;
pub const CMD_PALETTE_MENUS_PER_PROFILE_MAX: usize = 64;
pub const CMD_PALETTE_MENU_ENTRIES_MAX: usize = 6;
pub const PROFILE_KEYBAR_ACTIONS_MAX: usize = 32;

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

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CmdPaletteTextAction {
    text: CmdPaletteActionText,
    submit: bool,
}

impl CmdPaletteTextAction {
    #[must_use]
    pub const fn new(text: CmdPaletteActionText, submit: bool) -> Self {
        Self { text, submit }
    }

    #[must_use]
    pub const fn text(&self) -> &CmdPaletteActionText {
        &self.text
    }

    #[must_use]
    pub const fn submit(&self) -> bool {
        self.submit
    }
}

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
    Text(CmdPaletteTextAction),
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
    color_override: Option<RgbColor>,
    label: Option<CmdPaletteItemLabel>,
    icon: CmdPaletteIcon,
    definition: CmdPaletteActionDefinition,
}

impl CmdPaletteActionConfiguration {
    #[must_use]
    pub const fn new(
        label: Option<CmdPaletteItemLabel>,
        icon: CmdPaletteIcon,
        definition: CmdPaletteActionDefinition,
    ) -> Self {
        Self {
            color_override: None,
            label,
            icon,
            definition,
        }
    }

    #[must_use]
    pub const fn with_color_override(mut self, color: Option<RgbColor>) -> Self {
        self.color_override = color;
        self
    }

    #[must_use]
    pub const fn color_override(&self) -> Option<RgbColor> {
        self.color_override
    }

    #[must_use]
    pub const fn label(&self) -> Option<&CmdPaletteItemLabel> {
        self.label.as_ref()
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
    pub fn label(&self) -> Option<&CmdPaletteItemLabel> {
        self.configuration.label()
    }

    #[must_use]
    pub fn icon(&self) -> &CmdPaletteIcon {
        self.configuration.icon()
    }

    #[must_use]
    pub const fn color_override(&self) -> Option<RgbColor> {
        self.configuration.color_override()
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
pub enum TerminalBuiltInAction {
    Escape,
    Tab,
    Control,
    Alt,
    Interrupt,
    Backspace,
    Left,
    Up,
    Down,
    Right,
    Home,
    End,
    OpenTerminalPicker,
    CreateProjectSession,
    PasteClipboard,
    BeginSelection,
    OpenSettings,
    CycleTheme,
    QuickUpload,
}

impl TerminalBuiltInAction {
    pub const ALL: [Self; 19] = [
        Self::Escape,
        Self::Tab,
        Self::Control,
        Self::Alt,
        Self::Interrupt,
        Self::Backspace,
        Self::Left,
        Self::Up,
        Self::Down,
        Self::Right,
        Self::Home,
        Self::End,
        Self::OpenTerminalPicker,
        Self::CreateProjectSession,
        Self::PasteClipboard,
        Self::BeginSelection,
        Self::OpenSettings,
        Self::CycleTheme,
        Self::QuickUpload,
    ];

    pub const COMMAND_PALETTE_DEFAULTS: [Self; 5] = [
        Self::OpenTerminalPicker,
        Self::PasteClipboard,
        Self::BeginSelection,
        Self::OpenSettings,
        Self::CycleTheme,
    ];

    pub const KEYBAR_DEFAULTS: [Self; 12] = [
        Self::Escape,
        Self::Tab,
        Self::Control,
        Self::Alt,
        Self::Interrupt,
        Self::Backspace,
        Self::Left,
        Self::Up,
        Self::Down,
        Self::Right,
        Self::Home,
        Self::End,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Escape => "escape",
            Self::Tab => "tab",
            Self::Control => "control",
            Self::Alt => "alt",
            Self::Interrupt => "interrupt",
            Self::Backspace => "backspace",
            Self::Left => "left",
            Self::Up => "up",
            Self::Down => "down",
            Self::Right => "right",
            Self::Home => "home",
            Self::End => "end",
            Self::OpenTerminalPicker => "open_terminal_picker",
            Self::CreateProjectSession => "create_project_session",
            Self::PasteClipboard => "paste_clipboard",
            Self::BeginSelection => "begin_selection",
            Self::OpenSettings => "open_settings",
            Self::CycleTheme => "cycle_theme",
            Self::QuickUpload => "quick_upload",
        }
    }
}

impl Display for TerminalBuiltInAction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for TerminalBuiltInAction {
    type Err = TerminalBuiltInActionError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "escape" => Ok(Self::Escape),
            "tab" => Ok(Self::Tab),
            "control" => Ok(Self::Control),
            "alt" => Ok(Self::Alt),
            "interrupt" => Ok(Self::Interrupt),
            "backspace" => Ok(Self::Backspace),
            "left" => Ok(Self::Left),
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "right" => Ok(Self::Right),
            "home" => Ok(Self::Home),
            "end" => Ok(Self::End),
            "open_terminal_picker" => Ok(Self::OpenTerminalPicker),
            "create_project_session" => Ok(Self::CreateProjectSession),
            "paste_clipboard" => Ok(Self::PasteClipboard),
            "begin_selection" => Ok(Self::BeginSelection),
            "open_settings" => Ok(Self::OpenSettings),
            "cycle_theme" => Ok(Self::CycleTheme),
            "quick_upload" => Ok(Self::QuickUpload),
            _ => Err(TerminalBuiltInActionError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalActionTarget {
    Custom(CmdPaletteActionId),
    BuiltIn(TerminalBuiltInAction),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CmdPaletteMenuTarget {
    Action(TerminalActionTarget),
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
            validate_menu(menu, index, &mut menu_indices, &mut menu_labels)?;
        }

        if !menu_indices.contains_key(&root_menu_id) {
            return Err(CmdPaletteMenuGraphError::RootNotFound {
                menu_id: root_menu_id,
            });
        }
        for menu in &menus {
            validate_menu_references(menu, &menu_indices)?;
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

fn validate_menu(
    menu: &CmdPaletteMenu,
    index: usize,
    menu_indices: &mut HashMap<CmdPaletteMenuId, usize>,
    menu_labels: &mut HashSet<CmdPaletteItemLabel>,
) -> Result<(), CmdPaletteMenuGraphError> {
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
    if let Some(target) = menu.entries.iter().find(|target| !targets.insert(**target)) {
        return Err(CmdPaletteMenuGraphError::DuplicateTarget {
            menu_id: menu.id,
            target: *target,
        });
    }
    Ok(())
}

fn validate_menu_references(
    menu: &CmdPaletteMenu,
    menu_indices: &HashMap<CmdPaletteMenuId, usize>,
) -> Result<(), CmdPaletteMenuGraphError> {
    let missing_menu_id = menu.entries.iter().find_map(|target| match target {
        CmdPaletteMenuTarget::Menu(menu_id) if !menu_indices.contains_key(menu_id) => {
            Some(*menu_id)
        }
        CmdPaletteMenuTarget::Action(_) | CmdPaletteMenuTarget::Menu(_) => None,
    });
    if let Some(target_menu_id) = missing_menu_id {
        return Err(CmdPaletteMenuGraphError::TargetMenuNotFound {
            source_menu_id: menu.id,
            target_menu_id,
        });
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileKeybarConfiguration {
    placements: Vec<TerminalActionTarget>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuPlacementOption {
    menu_id: CmdPaletteMenuId,
    label: CmdPaletteItemLabel,
    root: bool,
}

impl CmdPaletteMenuPlacementOption {
    #[must_use]
    pub const fn new(menu_id: CmdPaletteMenuId, label: CmdPaletteItemLabel, root: bool) -> Self {
        Self {
            menu_id,
            label,
            root,
        }
    }

    #[must_use]
    pub const fn menu_id(&self) -> CmdPaletteMenuId {
        self.menu_id
    }

    #[must_use]
    pub fn label(&self) -> &CmdPaletteItemLabel {
        &self.label
    }

    #[must_use]
    pub const fn root(&self) -> bool {
        self.root
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteActionPlacement {
    profile_id: ProfileId,
    command_palette_menu_ids: Vec<CmdPaletteMenuId>,
    keybar: bool,
}

impl CmdPaletteActionPlacement {
    pub fn try_new(
        profile_id: ProfileId,
        command_palette_menu_ids: Vec<CmdPaletteMenuId>,
        keybar: bool,
    ) -> Result<Self, CmdPaletteActionPlacementError> {
        let mut unique_menu_ids = HashSet::with_capacity(command_palette_menu_ids.len());
        if let Some(menu_id) = command_palette_menu_ids
            .iter()
            .find(|menu_id| !unique_menu_ids.insert(**menu_id))
        {
            return Err(CmdPaletteActionPlacementError::DuplicateMenu { menu_id: *menu_id });
        }

        Ok(Self {
            profile_id,
            command_palette_menu_ids,
            keybar,
        })
    }

    #[must_use]
    pub const fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    #[must_use]
    pub fn command_palette_menu_ids(&self) -> &[CmdPaletteMenuId] {
        &self.command_palette_menu_ids
    }

    #[must_use]
    pub const fn keybar(&self) -> bool {
        self.keybar
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteActionProfilePlacement {
    profile_name: ProfileName,
    menu_options: Vec<CmdPaletteMenuPlacementOption>,
    placement: CmdPaletteActionPlacement,
}

impl CmdPaletteActionProfilePlacement {
    pub fn try_new(
        profile_name: ProfileName,
        menu_options: Vec<CmdPaletteMenuPlacementOption>,
        placement: CmdPaletteActionPlacement,
    ) -> Result<Self, CmdPaletteActionProfilePlacementError> {
        let available_menu_ids = available_placement_menu_ids(&menu_options)?;
        let root_count = menu_options.iter().filter(|option| option.root()).count();
        if root_count != 1 {
            return Err(CmdPaletteActionProfilePlacementError::InvalidRootCount {
                count: root_count,
            });
        }
        if let Some(menu_id) = placement
            .command_palette_menu_ids()
            .iter()
            .find(|menu_id| !available_menu_ids.contains(menu_id))
        {
            return Err(CmdPaletteActionProfilePlacementError::UnavailableMenu {
                menu_id: *menu_id,
            });
        }

        Ok(Self {
            profile_name,
            menu_options,
            placement,
        })
    }

    #[must_use]
    pub const fn profile_id(&self) -> ProfileId {
        self.placement.profile_id()
    }

    #[must_use]
    pub fn profile_name(&self) -> &ProfileName {
        &self.profile_name
    }

    #[must_use]
    pub fn menu_options(&self) -> &[CmdPaletteMenuPlacementOption] {
        &self.menu_options
    }

    #[must_use]
    pub const fn placement(&self) -> &CmdPaletteActionPlacement {
        &self.placement
    }
}

fn available_placement_menu_ids(
    menu_options: &[CmdPaletteMenuPlacementOption],
) -> Result<HashSet<CmdPaletteMenuId>, CmdPaletteActionProfilePlacementError> {
    let mut available_menu_ids = HashSet::with_capacity(menu_options.len());
    if let Some(menu_id) = menu_options
        .iter()
        .map(CmdPaletteMenuPlacementOption::menu_id)
        .find(|menu_id| !available_menu_ids.insert(*menu_id))
    {
        return Err(CmdPaletteActionProfilePlacementError::DuplicateMenuOption { menu_id });
    }
    Ok(available_menu_ids)
}

impl ProfileKeybarConfiguration {
    pub fn try_new(
        placements: Vec<TerminalActionTarget>,
    ) -> Result<Self, ProfileKeybarConfigurationError> {
        if placements.len() > PROFILE_KEYBAR_ACTIONS_MAX {
            return Err(ProfileKeybarConfigurationError::TooManyPlacements {
                count: placements.len(),
                max: PROFILE_KEYBAR_ACTIONS_MAX,
            });
        }

        let mut unique_targets = HashSet::with_capacity(placements.len());
        if let Some(target) = placements
            .iter()
            .find(|target| !unique_targets.insert(**target))
        {
            return Err(ProfileKeybarConfigurationError::DuplicateTarget { target: *target });
        }

        Ok(Self { placements })
    }

    #[must_use]
    pub fn placements(&self) -> &[TerminalActionTarget] {
        &self.placements
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum ProfileKeybarConfigurationError {
    #[error("profile keybar has {count} placements; maximum is {max}")]
    TooManyPlacements { count: usize, max: usize },
    #[error("profile keybar contains duplicate target {target:?}")]
    DuplicateTarget { target: TerminalActionTarget },
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum CmdPaletteActionPlacementError {
    #[error("command palette action placement contains duplicate menu {menu_id}")]
    DuplicateMenu { menu_id: CmdPaletteMenuId },
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum CmdPaletteActionProfilePlacementError {
    #[error("command palette action placement contains duplicate menu option {menu_id}")]
    DuplicateMenuOption { menu_id: CmdPaletteMenuId },
    #[error("command palette action placement has {count} root menus; expected exactly one")]
    InvalidRootCount { count: usize },
    #[error("command palette action placement references unavailable menu {menu_id}")]
    UnavailableMenu { menu_id: CmdPaletteMenuId },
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
        CmdPaletteMenuTarget::Action(_) => None,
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
#[error("unknown built-in terminal action: {value}")]
pub struct TerminalBuiltInActionError {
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

    fn action_id(value: i64) -> CmdPaletteActionId {
        CmdPaletteActionId::try_new(value).unwrap()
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
    fn text_action_retains_whether_activation_submits_the_text() {
        let text = CmdPaletteActionText::try_new("git status --short").unwrap();
        let action = CmdPaletteTextAction::new(text.clone(), true);

        assert_eq!(action.text(), &text);
        assert!(action.submit());
    }

    #[test]
    fn action_configuration_accepts_an_icon_without_a_label() {
        let definition = CmdPaletteActionDefinition::Keypress(
            CmdPaletteKeypress::try_new(CmdPaletteKeypressKey::try_new("x").unwrap(), None)
                .unwrap(),
        );
        let configuration = CmdPaletteActionConfiguration::new(None, icon(), definition);

        assert_eq!(configuration.label(), None);
        assert_eq!(configuration.icon().as_ref(), "terminal");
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
                    vec![CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(
                        TerminalBuiltInAction::OpenSettings,
                    ))],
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
                    vec![CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(
                        TerminalBuiltInAction::OpenSettings,
                    ))],
                ),
                menu(
                    2,
                    "Tools",
                    vec![CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(
                        TerminalBuiltInAction::CycleTheme,
                    ))],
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
    fn profile_keybar_requires_unique_bounded_targets() {
        let custom = TerminalActionTarget::Custom(action_id(1));
        assert_eq!(
            ProfileKeybarConfiguration::try_new(vec![custom, custom]),
            Err(ProfileKeybarConfigurationError::DuplicateTarget { target: custom })
        );

        let placements = (1_i64..)
            .take(PROFILE_KEYBAR_ACTIONS_MAX + 1)
            .map(|id| TerminalActionTarget::Custom(action_id(id)))
            .collect::<Vec<_>>();
        assert!(matches!(
            ProfileKeybarConfiguration::try_new(placements),
            Err(ProfileKeybarConfigurationError::TooManyPlacements {
                count: 33,
                max: PROFILE_KEYBAR_ACTIONS_MAX,
            })
        ));
    }

    #[test]
    fn action_placement_preserves_multiple_menu_usages_and_rejects_duplicates() {
        let profile_id = ProfileId::try_new(7).unwrap();
        let placement =
            CmdPaletteActionPlacement::try_new(profile_id, vec![menu_id(2), menu_id(3)], true)
                .unwrap();

        assert_eq!(
            placement.command_palette_menu_ids(),
            [menu_id(2), menu_id(3)]
        );
        assert!(placement.keybar());
        assert_eq!(
            CmdPaletteActionPlacement::try_new(profile_id, vec![menu_id(2), menu_id(2)], false,),
            Err(CmdPaletteActionPlacementError::DuplicateMenu {
                menu_id: menu_id(2),
            })
        );
    }

    #[test]
    fn action_profile_placement_requires_one_root_and_available_destinations() {
        let profile_id = ProfileId::try_new(7).unwrap();
        let options = vec![
            CmdPaletteMenuPlacementOption::new(menu_id(1), label("Main"), true),
            CmdPaletteMenuPlacementOption::new(menu_id(2), label("Tools"), false),
        ];
        let placement =
            CmdPaletteActionPlacement::try_new(profile_id, vec![menu_id(2)], false).unwrap();
        let profile_placement = CmdPaletteActionProfilePlacement::try_new(
            ProfileName::try_new("work").unwrap(),
            options,
            placement,
        )
        .unwrap();

        assert_eq!(profile_placement.profile_id(), profile_id);
        assert_eq!(profile_placement.profile_name().as_str(), "work");
        assert_eq!(profile_placement.menu_options().len(), 2);

        let unavailable =
            CmdPaletteActionPlacement::try_new(profile_id, vec![menu_id(3)], false).unwrap();
        assert_eq!(
            CmdPaletteActionProfilePlacement::try_new(
                ProfileName::try_new("work").unwrap(),
                vec![CmdPaletteMenuPlacementOption::new(
                    menu_id(1),
                    label("Main"),
                    true,
                )],
                unavailable,
            ),
            Err(CmdPaletteActionProfilePlacementError::UnavailableMenu {
                menu_id: menu_id(3),
            })
        );
    }

    #[test]
    fn terminal_built_ins_have_surface_specific_defaults_without_reconnect() {
        assert_eq!(TerminalBuiltInAction::ALL.len(), 19);
        assert_eq!(TerminalBuiltInAction::KEYBAR_DEFAULTS.len(), 12);
        assert_eq!(
            TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS,
            [
                TerminalBuiltInAction::OpenTerminalPicker,
                TerminalBuiltInAction::PasteClipboard,
                TerminalBuiltInAction::BeginSelection,
                TerminalBuiltInAction::OpenSettings,
                TerminalBuiltInAction::CycleTheme,
            ]
        );
        assert!(TerminalBuiltInAction::from_str("reconnect").is_err());
    }

    #[test]
    fn menu_graph_rejects_more_entries_than_the_orbit_can_render() {
        let entries = TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS
            .into_iter()
            .map(|action| CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(action)))
            .chain(
                [
                    TerminalBuiltInAction::CreateProjectSession,
                    TerminalBuiltInAction::Escape,
                ]
                .map(|action| CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(action))),
            )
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
