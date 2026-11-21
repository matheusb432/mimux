use std::{collections::HashSet, fmt::Display, str::FromStr};

use nutype::nutype;
use thiserror::Error;

use crate::{
    CmdPaletteMenuId, CmdPaletteMenuPlacementOption,
    rgb_color::RgbColor,
    terminal::terminal_control_byte,
    terminal_activity::TerminalTool,
    terminal_keybar::{TerminalKeybar, TerminalKeybarId},
};

pub const TERMINAL_ACTIONS_MAX: usize = 256;

#[nutype(
    validate(greater = 0),
    derive(
        FromStr, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,
    )
)]
pub struct TerminalActionId(i64);

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TerminalActionLabel(String);
impl TerminalActionLabel {
    pub fn try_new(mut value: String) -> Result<Self, TerminalActionLabelError> {
        crate::text::trim(&mut value);
        if value.is_empty() {
            return Err(TerminalActionLabelError::Empty);
        }
        if value.len() > 64 {
            return Err(TerminalActionLabelError::TooLong);
        }
        if value.chars().any(char::is_control) {
            return Err(TerminalActionLabelError::ControlCharacter);
        }
        Ok(Self(value))
    }
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}
impl AsRef<str> for TerminalActionLabel {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Display for TerminalActionLabel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalActionLabelError {
    #[error("text is empty")]
    Empty,
    #[error("text exceeds 64 bytes")]
    TooLong,
    #[error("text contains control characters")]
    ControlCharacter,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerminalActionIcon(String);

impl TerminalActionIcon {
    pub fn try_new(value: String) -> Result<Self, TerminalActionIconError> {
        if !is_terminal_action_icon(&value) {
            return Err(TerminalActionIconError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for TerminalActionIcon {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TerminalActionIcon {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalActionIconError {
    #[error("invalid TerminalActionIcon")]
    PredicateViolated,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TerminalActionText(String);
impl TerminalActionText {
    pub fn try_new(value: String) -> Result<Self, TerminalActionTextError> {
        if value.is_empty() {
            return Err(TerminalActionTextError::Empty);
        }
        if value.len() > 512 {
            return Err(TerminalActionTextError::TooLong);
        }
        if value.chars().any(char::is_control) {
            return Err(TerminalActionTextError::ControlCharacter);
        }
        Ok(Self(value))
    }
    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}
impl AsRef<str> for TerminalActionText {
    fn as_ref(&self) -> &str {
        &self.0
    }
}
impl std::fmt::Display for TerminalActionText {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalActionTextError {
    #[error("text is empty")]
    Empty,
    #[error("text exceeds 512 bytes")]
    TooLong,
    #[error("text contains control characters")]
    ControlCharacter,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct TerminalTextAction {
    text: TerminalActionText,
    submit: bool,
}

impl TerminalTextAction {
    #[must_use]
    pub const fn new(text: TerminalActionText, submit: bool) -> Self {
        Self { text, submit }
    }

    #[must_use]
    pub const fn text(&self) -> &TerminalActionText {
        &self.text
    }

    #[must_use]
    pub const fn submit(&self) -> bool {
        self.submit
    }
}

/// A non-printable key a key combination can send.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TerminalNamedKey {
    Enter,
    Escape,
    Tab,
    Backspace,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl TerminalNamedKey {
    pub const ALL: [Self; 26] = [
        Self::Enter,
        Self::Escape,
        Self::Tab,
        Self::Backspace,
        Self::ArrowUp,
        Self::ArrowDown,
        Self::ArrowLeft,
        Self::ArrowRight,
        Self::Home,
        Self::End,
        Self::PageUp,
        Self::PageDown,
        Self::Insert,
        Self::Delete,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enter => "enter",
            Self::Escape => "escape",
            Self::Tab => "tab",
            Self::Backspace => "backspace",
            Self::ArrowUp => "arrow_up",
            Self::ArrowDown => "arrow_down",
            Self::ArrowLeft => "arrow_left",
            Self::ArrowRight => "arrow_right",
            Self::Home => "home",
            Self::End => "end",
            Self::PageUp => "page_up",
            Self::PageDown => "page_down",
            Self::Insert => "insert",
            Self::Delete => "delete",
            Self::F1 => "f1",
            Self::F2 => "f2",
            Self::F3 => "f3",
            Self::F4 => "f4",
            Self::F5 => "f5",
            Self::F6 => "f6",
            Self::F7 => "f7",
            Self::F8 => "f8",
            Self::F9 => "f9",
            Self::F10 => "f10",
            Self::F11 => "f11",
            Self::F12 => "f12",
        }
    }

    /// Reports whether terminals have an encoding for this key with `modifier`.
    #[must_use]
    pub const fn supports_modifier(self, modifier: TerminalKeyCombinationModifier) -> bool {
        !matches!(
            (self, modifier),
            (
                Self::Enter | Self::Escape | Self::Tab,
                TerminalKeyCombinationModifier::Control
            )
        )
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.as_str() == value)
    }
}

impl Display for TerminalNamedKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One printable ASCII character a key combination can send.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TerminalPrintableKey(char);

impl TerminalPrintableKey {
    pub fn try_new(character: char) -> Result<Self, TerminalKeyCombinationKeyError> {
        if character.is_ascii_graphic() || character == ' ' {
            Ok(Self(character))
        } else {
            Err(TerminalKeyCombinationKeyError::PredicateViolated)
        }
    }

    #[must_use]
    pub const fn character(self) -> char {
        self.0
    }

    const fn supports_modifier(self, modifier: TerminalKeyCombinationModifier) -> bool {
        match modifier {
            TerminalKeyCombinationModifier::Control => terminal_control_byte(self.0).is_some(),
            TerminalKeyCombinationModifier::Alt => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TerminalKeyCombinationKey {
    Printable(TerminalPrintableKey),
    Named(TerminalNamedKey),
}

impl TerminalKeyCombinationKey {
    #[must_use]
    pub const fn supports_modifier(self, modifier: TerminalKeyCombinationModifier) -> bool {
        match self {
            Self::Printable(key) => key.supports_modifier(modifier),
            Self::Named(key) => key.supports_modifier(modifier),
        }
    }
}

impl FromStr for TerminalKeyCombinationKey {
    type Err = TerminalKeyCombinationKeyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let mut characters = value.chars();
        match (characters.next(), characters.next()) {
            (Some(character), None) => {
                TerminalPrintableKey::try_new(character).map(Self::Printable)
            }
            _ => TerminalNamedKey::parse(value)
                .map(Self::Named)
                .ok_or(TerminalKeyCombinationKeyError::PredicateViolated),
        }
    }
}

impl std::fmt::Display for TerminalKeyCombinationKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Printable(key) => std::fmt::Display::fmt(&key.character(), formatter),
            Self::Named(key) => formatter.write_str(key.as_str()),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalKeyCombinationKeyError {
    #[error("invalid TerminalKeyCombinationKey")]
    PredicateViolated,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalKeyCombinationModifier {
    Control,
    Alt,
}

impl TerminalKeyCombinationModifier {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Alt => "alt",
        }
    }
}

impl Display for TerminalKeyCombinationModifier {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for TerminalKeyCombinationModifier {
    type Err = TerminalKeyCombinationModifierError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "control" => Ok(Self::Control),
            "alt" => Ok(Self::Alt),
            _ => Err(TerminalKeyCombinationModifierError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalKeyCombination {
    key: TerminalKeyCombinationKey,
    modifier: Option<TerminalKeyCombinationModifier>,
}

impl TerminalKeyCombination {
    pub fn try_new(
        key: TerminalKeyCombinationKey,
        modifier: Option<TerminalKeyCombinationModifier>,
    ) -> Result<Self, TerminalKeyCombinationError> {
        if let Some(modifier) = modifier
            && !key.supports_modifier(modifier)
        {
            return Err(TerminalKeyCombinationError::UnsupportedModifier { key, modifier });
        }

        Ok(Self { key, modifier })
    }

    #[must_use]
    pub const fn key(&self) -> TerminalKeyCombinationKey {
        self.key
    }

    #[must_use]
    pub const fn modifier(&self) -> Option<TerminalKeyCombinationModifier> {
        self.modifier
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalActionKind {
    KeyCombination,
    Text,
    BuiltIn,
}

impl TerminalActionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KeyCombination => "key_combination",
            Self::Text => "text",
            Self::BuiltIn => "built_in",
        }
    }
}

impl Display for TerminalActionKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for TerminalActionKind {
    type Err = TerminalActionKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "key_combination" => Ok(Self::KeyCombination),
            "text" => Ok(Self::Text),
            "built_in" => Ok(Self::BuiltIn),
            _ => Err(TerminalActionKindError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActionDefinition {
    KeyCombination(TerminalKeyCombination),
    BuiltIn(TerminalBuiltInAction),
    Text(TerminalTextAction),
}

impl TerminalActionDefinition {
    #[must_use]
    pub const fn kind(&self) -> TerminalActionKind {
        match self {
            Self::KeyCombination(_) => TerminalActionKind::KeyCombination,
            Self::BuiltIn(_) => TerminalActionKind::BuiltIn,
            Self::Text(_) => TerminalActionKind::Text,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalActionAppearance {
    label: Option<TerminalActionLabel>,
    icon: TerminalActionIcon,
    color: Option<RgbColor>,
}

impl TerminalActionAppearance {
    #[must_use]
    pub const fn new(
        label: Option<TerminalActionLabel>,
        icon: TerminalActionIcon,
        color: Option<RgbColor>,
    ) -> Self {
        Self { label, icon, color }
    }

    #[must_use]
    pub const fn label(&self) -> Option<&TerminalActionLabel> {
        self.label.as_ref()
    }
    #[must_use]
    pub const fn icon(&self) -> &TerminalActionIcon {
        &self.icon
    }
    #[must_use]
    pub const fn color(&self) -> Option<RgbColor> {
        self.color
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalActionConfiguration {
    appearance: Option<TerminalActionAppearance>,
    definition: TerminalActionDefinition,
}

impl TerminalActionConfiguration {
    #[must_use]
    pub const fn new(
        label: Option<TerminalActionLabel>,
        icon: TerminalActionIcon,
        definition: TerminalActionDefinition,
    ) -> Self {
        Self {
            appearance: Some(TerminalActionAppearance::new(label, icon, None)),
            definition,
        }
    }
    #[must_use]
    pub const fn with_default_appearance(definition: TerminalActionDefinition) -> Self {
        Self {
            appearance: None,
            definition,
        }
    }
    #[must_use]
    pub fn with_appearance(mut self, appearance: Option<TerminalActionAppearance>) -> Self {
        self.appearance = appearance;
        self
    }
    #[must_use]
    pub const fn appearance(&self) -> Option<&TerminalActionAppearance> {
        self.appearance.as_ref()
    }
    #[must_use]
    pub fn color_override(&self) -> Option<RgbColor> {
        self.appearance
            .as_ref()
            .and_then(TerminalActionAppearance::color)
    }
    #[must_use]
    pub fn label(&self) -> Option<&TerminalActionLabel> {
        self.appearance
            .as_ref()
            .and_then(TerminalActionAppearance::label)
    }
    #[must_use]
    pub fn icon(&self) -> Option<&TerminalActionIcon> {
        self.appearance.as_ref().map(TerminalActionAppearance::icon)
    }
    #[must_use]
    pub const fn definition(&self) -> &TerminalActionDefinition {
        &self.definition
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalAction {
    id: TerminalActionId,
    configuration: TerminalActionConfiguration,
}

impl TerminalAction {
    #[must_use]
    pub const fn new(id: TerminalActionId, configuration: TerminalActionConfiguration) -> Self {
        Self { id, configuration }
    }

    #[must_use]
    pub const fn id(&self) -> TerminalActionId {
        self.id
    }

    #[must_use]
    pub fn label(&self) -> Option<&TerminalActionLabel> {
        self.configuration.label()
    }

    #[must_use]
    pub fn icon(&self) -> Option<&TerminalActionIcon> {
        self.configuration.icon()
    }

    #[must_use]
    pub fn color_override(&self) -> Option<RgbColor> {
        self.configuration.color_override()
    }

    #[must_use]
    pub const fn definition(&self) -> &TerminalActionDefinition {
        self.configuration.definition()
    }

    #[must_use]
    pub const fn configuration(&self) -> &TerminalActionConfiguration {
        &self.configuration
    }
}

/// An action a server listed whose kind this build does not know, such as a built-in action added
/// after it. It keeps the action's identity, and its appearance when that decodes, so a client can
/// show where it is placed without running it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnsupportedTerminalAction {
    id: TerminalActionId,
    appearance: Option<TerminalActionAppearance>,
}

impl UnsupportedTerminalAction {
    #[must_use]
    pub const fn new(id: TerminalActionId, appearance: Option<TerminalActionAppearance>) -> Self {
        Self { id, appearance }
    }

    #[must_use]
    pub const fn id(&self) -> TerminalActionId {
        self.id
    }

    #[must_use]
    pub const fn appearance(&self) -> Option<&TerminalActionAppearance> {
        self.appearance.as_ref()
    }
}

/// The terminal actions a client read from a server, split into those this build can run and
/// those whose kind it does not know.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalActionCatalog {
    supported: Vec<TerminalAction>,
    unsupported: Vec<UnsupportedTerminalAction>,
}

impl TerminalActionCatalog {
    #[must_use]
    pub const fn new(
        supported: Vec<TerminalAction>,
        unsupported: Vec<UnsupportedTerminalAction>,
    ) -> Self {
        Self {
            supported,
            unsupported,
        }
    }

    #[must_use]
    pub fn supported(&self) -> &[TerminalAction] {
        &self.supported
    }

    #[must_use]
    pub fn unsupported(&self) -> &[UnsupportedTerminalAction] {
        &self.unsupported
    }

    #[must_use]
    pub fn into_supported(self) -> Vec<TerminalAction> {
        self.supported
    }

    #[must_use]
    pub fn find_supported(&self, id: TerminalActionId) -> Option<&TerminalAction> {
        self.supported.iter().find(|action| action.id() == id)
    }

    #[must_use]
    pub fn find_unsupported(&self, id: TerminalActionId) -> Option<&UnsupportedTerminalAction> {
        self.unsupported.iter().find(|action| action.id() == id)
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
    PasteClipboard,
    BeginSelection,
    OpenSettings,
    CycleTheme,
    QuickUpload,
    PreviousSession,
    NextSession,
    /// Shows or hides the workspace project's pwf tasks over its terminal.
    ToggleTasks,
    /// Opens the shown tab's project's pwf tab, or returns from it to the tab it opened from.
    TogglePwf,
    /// Opens the shown tab's project's gtl tab, or returns from it to the tab it opened from.
    ToggleGtl,
}

impl TerminalBuiltInAction {
    pub const ALL: [Self; 23] = [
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
        Self::PasteClipboard,
        Self::BeginSelection,
        Self::OpenSettings,
        Self::CycleTheme,
        Self::QuickUpload,
        Self::PreviousSession,
        Self::NextSession,
        Self::ToggleTasks,
        Self::TogglePwf,
        Self::ToggleGtl,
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

    /// The tool whose tab the action opens and returns from.
    #[must_use]
    pub const fn toggled_tool(self) -> Option<TerminalTool> {
        match self {
            Self::TogglePwf => Some(TerminalTool::Pwf),
            Self::ToggleGtl => Some(TerminalTool::Gtl),
            _ => None,
        }
    }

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
            Self::PasteClipboard => "paste_clipboard",
            Self::BeginSelection => "begin_selection",
            Self::OpenSettings => "open_settings",
            Self::CycleTheme => "cycle_theme",
            Self::PreviousSession => "previous_session",
            Self::NextSession => "next_session",
            Self::QuickUpload => "quick_upload",
            Self::ToggleTasks => "toggle_tasks",
            Self::TogglePwf => "toggle_pwf",
            Self::ToggleGtl => "toggle_gtl",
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
            "paste_clipboard" => Ok(Self::PasteClipboard),
            "begin_selection" => Ok(Self::BeginSelection),
            "open_settings" => Ok(Self::OpenSettings),
            "cycle_theme" => Ok(Self::CycleTheme),
            "previous_session" => Ok(Self::PreviousSession),
            "next_session" => Ok(Self::NextSession),
            "quick_upload" => Ok(Self::QuickUpload),
            "toggle_tasks" => Ok(Self::ToggleTasks),
            "toggle_pwf" => Ok(Self::TogglePwf),
            "toggle_gtl" => Ok(Self::ToggleGtl),
            _ => Err(TerminalBuiltInActionError {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalActionPlacement {
    command_palette_menu_ids: Vec<CmdPaletteMenuId>,
    keybar_ids: Vec<TerminalKeybarId>,
}
impl TerminalActionPlacement {
    pub fn try_new(
        mut command_palette_menu_ids: Vec<CmdPaletteMenuId>,
        mut keybar_ids: Vec<TerminalKeybarId>,
    ) -> Result<Self, TerminalActionPlacementError> {
        let menus: HashSet<_> = command_palette_menu_ids.iter().collect();
        let keybars: HashSet<_> = keybar_ids.iter().collect();
        if menus.len() != command_palette_menu_ids.len()
            || keybars.len() != keybar_ids.len()
            || menus.len() > 16384
            || keybars.len() > 256
        {
            return Err(TerminalActionPlacementError);
        }
        command_palette_menu_ids.sort_unstable();
        keybar_ids.sort_unstable();
        Ok(Self {
            command_palette_menu_ids,
            keybar_ids,
        })
    }
    #[must_use]
    pub fn command_palette_menu_ids(&self) -> &[CmdPaletteMenuId] {
        &self.command_palette_menu_ids
    }
    #[must_use]
    pub fn keybar_ids(&self) -> &[TerminalKeybarId] {
        &self.keybar_ids
    }
}
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("terminal action placements must be unique and within the setup limits")]
pub struct TerminalActionPlacementError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalActionPlacements {
    menu_options: Vec<CmdPaletteMenuPlacementOption>,
    keybar_options: Vec<TerminalKeybar>,
    placement: TerminalActionPlacement,
}
impl TerminalActionPlacements {
    pub fn try_new(
        menu_options: Vec<CmdPaletteMenuPlacementOption>,
        keybar_options: Vec<TerminalKeybar>,
        placement: TerminalActionPlacement,
    ) -> Result<Self, TerminalActionPlacementError> {
        let menus: HashSet<_> = menu_options
            .iter()
            .map(CmdPaletteMenuPlacementOption::menu_id)
            .collect();
        let keybars: HashSet<_> = keybar_options.iter().map(TerminalKeybar::id).collect();
        if menus.len() != menu_options.len()
            || keybars.len() != keybar_options.len()
            || placement
                .command_palette_menu_ids()
                .iter()
                .any(|id| !menus.contains(id))
            || placement
                .keybar_ids()
                .iter()
                .any(|id| !keybars.contains(id))
        {
            return Err(TerminalActionPlacementError);
        }
        Ok(Self {
            menu_options,
            keybar_options,
            placement,
        })
    }
    #[must_use]
    pub fn menu_options(&self) -> &[CmdPaletteMenuPlacementOption] {
        &self.menu_options
    }
    #[must_use]
    pub fn keybar_options(&self) -> &[TerminalKeybar] {
        &self.keybar_options
    }
    #[must_use]
    pub const fn placement(&self) -> &TerminalActionPlacement {
        &self.placement
    }
}

#[derive(Debug, Error)]
pub enum TerminalKeyCombinationError {
    #[error("{modifier} does not support {key}")]
    UnsupportedModifier {
        key: TerminalKeyCombinationKey,
        modifier: TerminalKeyCombinationModifier,
    },
}

#[derive(Debug, Error)]
#[error("unknown terminal key combination modifier: {value}")]
pub struct TerminalKeyCombinationModifierError {
    value: String,
}

#[derive(Debug, Error)]
#[error("unknown terminal action kind: {value}")]
pub struct TerminalActionKindError {
    value: String,
}

#[derive(Debug, Error)]
#[error("unknown built-in terminal action: {value}")]
pub struct TerminalBuiltInActionError {
    value: String,
}

fn is_terminal_action_icon(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        CMD_PALETTE_MENU_ENTRIES_MAX, CmdPaletteMenu, CmdPaletteMenuGraph,
        CmdPaletteMenuGraphError, CmdPaletteMenuTarget,
    };

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    fn label(value: &str) -> TerminalActionLabel {
        TerminalActionLabel::try_new(value.to_owned()).unwrap()
    }

    fn icon() -> TerminalActionIcon {
        TerminalActionIcon::try_new("terminal".to_owned()).unwrap()
    }

    fn menu(id: i64, label_value: &str, entries: Vec<CmdPaletteMenuTarget>) -> CmdPaletteMenu {
        CmdPaletteMenu::try_new(menu_id(id), label(label_value), icon(), entries).unwrap()
    }

    #[test]
    fn command_palette_identities_require_positive_integers() {
        assert!(TerminalActionId::try_new(-1).is_err());
        assert!(TerminalActionId::try_new(0).is_err());
        assert!(TerminalActionId::try_new(1).is_ok());
        assert!(CmdPaletteMenuId::try_new(-1).is_err());
        assert!(CmdPaletteMenuId::try_new(0).is_err());
        assert!(CmdPaletteMenuId::try_new(1).is_ok());
    }

    #[test]
    fn text_accepts_literal_unicode_and_rejects_controls() {
        assert!(TerminalActionText::try_new("git status --short".to_owned()).is_ok());
        assert!(TerminalActionText::try_new("ola mundo".to_owned()).is_ok());
        assert!(TerminalActionText::try_new("git status\n".to_owned()).is_err());
        assert!(TerminalActionText::try_new("\u{1b}w".to_owned()).is_err());
    }

    #[test]
    fn text_action_retains_whether_activation_submits_the_text() {
        let text = TerminalActionText::try_new("git status --short".to_owned()).unwrap();
        let action = TerminalTextAction::new(text.clone(), true);

        assert_eq!(action.text(), &text);
        assert!(action.submit());
    }

    #[test]
    fn action_configuration_accepts_an_icon_without_a_label() {
        let definition = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                "x".parse::<TerminalKeyCombinationKey>().unwrap(),
                None,
            )
            .unwrap(),
        );
        let configuration = TerminalActionConfiguration::new(None, icon(), definition);

        assert_eq!(configuration.label(), None);
        assert_eq!(configuration.icon().map(AsRef::as_ref), Some("terminal"));
    }

    #[test]
    fn keypress_rejects_modifiers_without_a_terminal_encoding() {
        for (key, modifier, supported) in [
            ("w", TerminalKeyCombinationModifier::Alt, true),
            ("|", TerminalKeyCombinationModifier::Control, false),
            ("end", TerminalKeyCombinationModifier::Control, true),
            ("page_down", TerminalKeyCombinationModifier::Alt, true),
            ("f5", TerminalKeyCombinationModifier::Control, true),
            ("enter", TerminalKeyCombinationModifier::Alt, true),
            ("enter", TerminalKeyCombinationModifier::Control, false),
            ("tab", TerminalKeyCombinationModifier::Control, false),
            ("escape", TerminalKeyCombinationModifier::Control, false),
        ] {
            let keypress = TerminalKeyCombination::try_new(
                key.parse::<TerminalKeyCombinationKey>().unwrap(),
                Some(modifier),
            );

            assert_eq!(keypress.is_ok(), supported, "{modifier} + {key}");
        }
    }

    #[test]
    fn key_combination_keys_round_trip_their_stored_names() {
        for key in TerminalNamedKey::ALL {
            assert_eq!(
                key.as_str().parse::<TerminalKeyCombinationKey>(),
                Ok(TerminalKeyCombinationKey::Named(key))
            );
        }
        assert_eq!(
            "x".parse::<TerminalKeyCombinationKey>()
                .map(|key| key.to_string()),
            Ok("x".to_owned())
        );
        for invalid in ["", "\t", "é", "f13", "End"] {
            assert!(invalid.parse::<TerminalKeyCombinationKey>().is_err());
        }
    }

    #[test]
    fn built_in_actions_round_trip_their_stored_names() {
        let mut names = HashSet::new();
        for action in TerminalBuiltInAction::ALL {
            assert!(names.insert(action.as_str()), "{action} is named once");
            assert_eq!(
                action.as_str().parse::<TerminalBuiltInAction>().ok(),
                Some(action)
            );
        }
        assert!("toggle_git-tools".parse::<TerminalBuiltInAction>().is_err());
    }

    #[test]
    fn keypress_accepts_every_supported_terminal_control_character() {
        for character in
            " @2ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz[3\\4]5^6_/7?8".chars()
        {
            let keypress = TerminalKeyCombination::try_new(
                character
                    .to_string()
                    .parse::<TerminalKeyCombinationKey>()
                    .unwrap(),
                Some(TerminalKeyCombinationModifier::Control),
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
                    vec![CmdPaletteMenuTarget::Action(
                        TerminalActionId::try_new(100).unwrap(),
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
                    vec![CmdPaletteMenuTarget::Action(
                        TerminalActionId::try_new(100).unwrap(),
                    )],
                ),
                menu(
                    2,
                    "Tools",
                    vec![CmdPaletteMenuTarget::Action(
                        TerminalActionId::try_new(100).unwrap(),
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
    fn placements_are_canonical_and_reject_duplicate_or_missing_destinations() {
        let keybar_id = TerminalKeybarId::try_new(7).unwrap();
        let placement =
            TerminalActionPlacement::try_new(vec![menu_id(3), menu_id(2)], vec![keybar_id])
                .unwrap();
        assert_eq!(
            placement.command_palette_menu_ids(),
            [menu_id(2), menu_id(3)]
        );
        assert_eq!(placement.keybar_ids(), [keybar_id]);
        assert!(
            TerminalActionPlacement::try_new(vec![menu_id(2), menu_id(2)], Vec::new()).is_err()
        );
        assert!(TerminalActionPlacement::try_new(Vec::new(), vec![keybar_id, keybar_id]).is_err());
        assert!(TerminalActionPlacements::try_new(Vec::new(), Vec::new(), placement).is_err());
    }

    #[test]
    fn menu_rejects_more_entries_than_the_orbit_can_render() {
        let entries = TerminalBuiltInAction::COMMAND_PALETTE_DEFAULTS
            .into_iter()
            .map(|action| {
                CmdPaletteMenuTarget::Action(
                    TerminalActionId::try_new(action as i64 + 100).unwrap(),
                )
            })
            .chain(
                [TerminalBuiltInAction::Escape, TerminalBuiltInAction::Tab].map(|action| {
                    CmdPaletteMenuTarget::Action(
                        TerminalActionId::try_new(action as i64 + 100).unwrap(),
                    )
                }),
            )
            .collect();

        assert!(matches!(
            CmdPaletteMenu::try_new(menu_id(1), label("Main"), icon(), entries),
            Err(CmdPaletteMenuGraphError::TooManyEntries {
                count: 7,
                max: CMD_PALETTE_MENU_ENTRIES_MAX,
                ..
            })
        ));
    }
}
