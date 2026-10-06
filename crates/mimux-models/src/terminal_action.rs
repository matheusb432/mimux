use std::{collections::HashSet, fmt::Display, str::FromStr};

use nutype::nutype;
use thiserror::Error;

use crate::{
    CmdPaletteMenuId, CmdPaletteMenuPlacementOption,
    rgb_color::RgbColor,
    terminal::terminal_control_byte,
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

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TerminalKeyCombinationKey(String);

impl TerminalKeyCombinationKey {
    pub fn try_new(value: String) -> Result<Self, TerminalKeyCombinationKeyError> {
        if !is_terminal_key_combination_key(&value) {
            return Err(TerminalKeyCombinationKeyError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for TerminalKeyCombinationKey {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TerminalKeyCombinationKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TerminalKeyCombinationKeyError {
    #[error("invalid TerminalKeyCombinationKey")]
    PredicateViolated,
}

impl TerminalKeyCombinationKey {
    #[must_use]
    pub fn is_printable_character(&self) -> bool {
        self.as_ref().len() == 1
    }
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

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalKeyCombination {
    key: TerminalKeyCombinationKey,
    modifier: Option<TerminalKeyCombinationModifier>,
}

impl TerminalKeyCombination {
    pub fn try_new(
        key: TerminalKeyCombinationKey,
        modifier: Option<TerminalKeyCombinationModifier>,
    ) -> Result<Self, TerminalKeyCombinationError> {
        if modifier.is_some() && !key.is_printable_character() {
            return Err(TerminalKeyCombinationError::ModifiedSpecialKey { key });
        }
        if modifier == Some(TerminalKeyCombinationModifier::Control)
            && key
                .as_ref()
                .chars()
                .next()
                .and_then(terminal_control_byte)
                .is_none()
        {
            return Err(TerminalKeyCombinationError::UnsupportedControlCharacter { key });
        }

        Ok(Self { key, modifier })
    }

    #[must_use]
    pub fn key(&self) -> &TerminalKeyCombinationKey {
        &self.key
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
}

impl TerminalBuiltInAction {
    pub const ALL: [Self; 18] = [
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
    #[error("special key {key} cannot have a modifier")]
    ModifiedSpecialKey { key: TerminalKeyCombinationKey },
    #[error("Control does not support {key}")]
    UnsupportedControlCharacter { key: TerminalKeyCombinationKey },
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

fn is_terminal_key_combination_key(value: &str) -> bool {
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
                TerminalKeyCombinationKey::try_new("x".to_owned()).unwrap(),
                None,
            )
            .unwrap(),
        );
        let configuration = TerminalActionConfiguration::new(None, icon(), definition);

        assert_eq!(configuration.label(), None);
        assert_eq!(configuration.icon().map(AsRef::as_ref), Some("terminal"));
    }

    #[test]
    fn keypress_rejects_modified_special_keys_and_unsupported_control_characters() {
        let alt_w = TerminalKeyCombination::try_new(
            TerminalKeyCombinationKey::try_new("w".to_owned()).unwrap(),
            Some(TerminalKeyCombinationModifier::Alt),
        );
        let control_pipe = TerminalKeyCombination::try_new(
            TerminalKeyCombinationKey::try_new("|".to_owned()).unwrap(),
            Some(TerminalKeyCombinationModifier::Control),
        );
        let alt_enter = TerminalKeyCombination::try_new(
            TerminalKeyCombinationKey::try_new("enter".to_owned()).unwrap(),
            Some(TerminalKeyCombinationModifier::Alt),
        );

        assert!(alt_w.is_ok());
        assert!(matches!(
            control_pipe,
            Err(TerminalKeyCombinationError::UnsupportedControlCharacter { .. })
        ));
        assert!(matches!(
            alt_enter,
            Err(TerminalKeyCombinationError::ModifiedSpecialKey { .. })
        ));
    }

    #[test]
    fn keypress_accepts_every_supported_terminal_control_character() {
        for character in
            " @2ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz[3\\4]5^6_/7?8".chars()
        {
            let keypress = TerminalKeyCombination::try_new(
                TerminalKeyCombinationKey::try_new(character.to_string()).unwrap(),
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
