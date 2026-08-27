//! Validated terminal preference values and storage repair decisions.

use std::{collections::HashSet, fmt};

use thiserror::Error;

/// Validated terminal font size in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalFontSize(u8);

impl TerminalFontSize {
    pub const MIN: Self = Self(10);
    pub const MAX: Self = Self(20);
    pub const DEFAULT: Self = Self(11);

    /// Validates a font size against the supported range.
    pub fn new(px: u8) -> Result<Self, TerminalSettingsIssue> {
        if !(Self::MIN.0..=Self::MAX.0).contains(&px) {
            return Err(TerminalSettingsIssue::FontSizeOutOfRange {
                raw: px.to_string(),
                min: Self::MIN.0,
                max: Self::MAX.0,
            });
        }
        Ok(Self(px))
    }

    /// Parses stored input, repairing invalid values to the default or nearest bound.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        let Ok(px) = raw.trim().parse::<i64>() else {
            return (
                Self::DEFAULT,
                Some(TerminalSettingsIssue::InvalidFontSize { raw: raw.into() }),
            );
        };

        let min = i64::from(Self::MIN.0);
        let max = i64::from(Self::MAX.0);
        if px < min || px > max {
            return (
                if px < min { Self::MIN } else { Self::MAX },
                Some(TerminalSettingsIssue::FontSizeOutOfRange {
                    raw: raw.into(),
                    min: Self::MIN.0,
                    max: Self::MAX.0,
                }),
            );
        }

        let Ok(px) = u8::try_from(px) else {
            return (
                Self::DEFAULT,
                Some(TerminalSettingsIssue::InvalidFontSize { raw: raw.into() }),
            );
        };
        match Self::new(px) {
            Ok(font_size) => (font_size, None),
            Err(issue) => (Self::DEFAULT, Some(issue)),
        }
    }

    /// Applies a signed step and clamps the result to the supported range.
    pub fn step(self, delta: i8) -> Self {
        Self(
            self.0
                .saturating_add_signed(delta)
                .clamp(Self::MIN.0, Self::MAX.0),
        )
    }

    pub fn as_px(self) -> u8 {
        self.0
    }

    pub fn as_xterm_f32(self) -> f32 {
        f32::from(self.0)
    }

    pub fn to_storage(self) -> String {
        self.0.to_string()
    }
}

/// A configurable keybar shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutId {
    Esc,
    Tab,
    Ctrl,
    Alt,
    Interrupt,
    Backspace,
    Left,
    Up,
    Down,
    Right,
    Home,
    End,
}

impl ShortcutId {
    pub const ALL: [Self; 12] = [
        Self::Esc,
        Self::Tab,
        Self::Ctrl,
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

    pub fn label(self) -> &'static str {
        match self {
            Self::Esc => "Esc",
            Self::Tab => "Tab",
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Interrupt => "^C",
            Self::Backspace => "\u{232b}",
            Self::Left => "\u{2190}",
            Self::Up => "\u{2191}",
            Self::Down => "\u{2193}",
            Self::Right => "\u{2192}",
            Self::Home => "Home",
            Self::End => "End",
        }
    }

    fn storage_id(self) -> &'static str {
        match self {
            Self::Esc => "esc",
            Self::Tab => "tab",
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
            Self::Interrupt => "interrupt",
            Self::Backspace => "backspace",
            Self::Left => "left",
            Self::Up => "up",
            Self::Down => "down",
            Self::Right => "right",
            Self::Home => "home",
            Self::End => "end",
        }
    }
}

impl TryFrom<&str> for ShortcutId {
    type Error = TerminalSettingsIssue;

    fn try_from(raw: &str) -> Result<Self, Self::Error> {
        let id = match raw {
            "esc" => Self::Esc,
            "tab" => Self::Tab,
            "ctrl" => Self::Ctrl,
            "alt" => Self::Alt,
            "interrupt" => Self::Interrupt,
            "backspace" => Self::Backspace,
            "left" => Self::Left,
            "up" => Self::Up,
            "down" => Self::Down,
            "right" => Self::Right,
            "home" | "page_up" => Self::Home,
            "end" | "page_down" => Self::End,
            other => {
                return Err(TerminalSettingsIssue::UnknownShortcut { raw: other.into() });
            }
        };
        Ok(id)
    }
}

/// Whether a shortcut appears in the keybar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutState {
    Enabled,
    Disabled,
}

/// Direction for moving a shortcut within the keybar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutMove {
    Up,
    Down,
}

/// A shortcut and its visibility state at one position in the keybar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutSlot {
    id: ShortcutId,
    state: ShortcutState,
}

impl ShortcutSlot {
    pub fn id(self) -> ShortcutId {
        self.id
    }

    pub fn enabled(self) -> bool {
        self.state == ShortcutState::Enabled
    }

    fn storage_token(self) -> String {
        let id = self.id.storage_id();
        if self.enabled() {
            id.to_string()
        } else {
            format!("!{id}")
        }
    }
}

/// Complete, ordered keybar shortcut configuration.
///
/// Every [`ShortcutId`] appears exactly once; disabled shortcuts retain their position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutOrder(Vec<ShortcutSlot>);

impl Default for ShortcutOrder {
    fn default() -> Self {
        match Self::from_storage(Self::DEFAULT_STORAGE) {
            TerminalShortcutLoad::Valid(order) | TerminalShortcutLoad::Repaired { order, .. } => {
                order
            }
        }
    }
}

impl ShortcutOrder {
    pub const DEFAULT_STORAGE: &str =
        "esc,tab,ctrl,alt,interrupt,backspace,left,up,down,right,home,end";

    /// Parses storage and restores missing shortcuts as disabled entries.
    pub fn from_storage(raw: &str) -> TerminalShortcutLoad {
        if raw.trim().is_empty() {
            return TerminalShortcutLoad::Repaired {
                order: Self::default(),
                issues: vec![TerminalSettingsIssue::EmptyShortcutStorage],
            };
        }

        let mut slots = Vec::new();
        let mut seen = HashSet::new();
        let mut issues = Vec::new();

        for token in raw
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            let (state, id_raw) = token
                .strip_prefix('!')
                .map_or((ShortcutState::Enabled, token), |id| {
                    (ShortcutState::Disabled, id)
                });

            match ShortcutId::try_from(id_raw) {
                Ok(id) if seen.insert(id) => slots.push(ShortcutSlot { id, state }),
                Ok(id) => issues.push(TerminalSettingsIssue::DuplicateShortcut { id }),
                Err(issue) => issues.push(issue),
            }
        }

        for id in ShortcutId::ALL {
            if seen.insert(id) {
                slots.push(ShortcutSlot {
                    id,
                    state: ShortcutState::Disabled,
                });
                issues.push(TerminalSettingsIssue::MissingShortcut { id });
            }
        }

        let order = Self(slots);
        if issues.is_empty() {
            TerminalShortcutLoad::Valid(order)
        } else {
            TerminalShortcutLoad::Repaired { order, issues }
        }
    }

    pub fn slots(&self) -> &[ShortcutSlot] {
        &self.0
    }

    pub fn enabled(&self) -> impl Iterator<Item = ShortcutSlot> + '_ {
        self.0.iter().copied().filter(|slot| slot.enabled())
    }

    pub fn is_enabled(&self, id: ShortcutId) -> Option<bool> {
        self.0
            .iter()
            .find(|slot| slot.id == id)
            .map(|slot| slot.enabled())
    }

    pub fn toggle(&self, id: ShortcutId) -> Self {
        let mut slots = self.0.clone();
        if let Some(slot) = slots.iter_mut().find(|slot| slot.id == id) {
            slot.state = match slot.state {
                ShortcutState::Enabled => ShortcutState::Disabled,
                ShortcutState::Disabled => ShortcutState::Enabled,
            };
        }
        Self(slots)
    }

    pub fn can_move(&self, id: ShortcutId, direction: ShortcutMove) -> bool {
        self.0
            .iter()
            .position(|slot| slot.id == id)
            .is_some_and(|pos| match direction {
                ShortcutMove::Up => pos > 0,
                ShortcutMove::Down => pos + 1 < self.0.len(),
            })
    }

    /// Moves a shortcut one position in the requested direction.
    ///
    /// # Errors
    ///
    /// Returns [`TerminalSettingsIssue::MissingShortcut`] when the shortcut is absent or
    /// [`TerminalSettingsIssue::MoveUnavailable`] at an edge.
    pub fn move_slot(
        &self,
        id: ShortcutId,
        direction: ShortcutMove,
    ) -> Result<Self, TerminalSettingsIssue> {
        let Some(pos) = self.0.iter().position(|slot| slot.id == id) else {
            return Err(TerminalSettingsIssue::MissingShortcut { id });
        };

        let target = match direction {
            ShortcutMove::Up if pos > 0 => pos - 1,
            ShortcutMove::Down if pos + 1 < self.0.len() => pos + 1,
            _ => return Err(TerminalSettingsIssue::MoveUnavailable { id, direction }),
        };

        let mut slots = self.0.clone();
        slots.swap(pos, target);
        Ok(Self(slots))
    }

    pub fn to_storage(&self) -> String {
        self.0
            .iter()
            .map(|slot| slot.storage_token())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Result of loading a shortcut order, including any repairs made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalShortcutLoad {
    Valid(ShortcutOrder),
    Repaired {
        order: ShortcutOrder,
        issues: Vec<TerminalSettingsIssue>,
    },
}

/// A selectable terminal color scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalTheme {
    AyuMirage,
    OneDarkPro,
    CatppuccinMocha,
    GruvboxDark,
    TokyoNight,
}

impl TerminalTheme {
    pub const DEFAULT: Self = Self::AyuMirage;
    /// Switcher order with [`TerminalTheme::AyuMirage`] as the fallback.
    pub const ALL: [Self; 5] = [
        Self::AyuMirage,
        Self::OneDarkPro,
        Self::CatppuccinMocha,
        Self::GruvboxDark,
        Self::TokyoNight,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::AyuMirage => "ayu-mirage",
            Self::OneDarkPro => "one-dark-pro",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::GruvboxDark => "gruvbox-dark",
            Self::TokyoNight => "tokyo-night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AyuMirage => "Ayu Mirage",
            Self::OneDarkPro => "One Dark Pro",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::TokyoNight => "Tokyo Night",
        }
    }

    /// Returns the next theme in switcher order, wrapping to the default.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::AyuMirage => Self::OneDarkPro,
            Self::OneDarkPro => Self::CatppuccinMocha,
            Self::CatppuccinMocha => Self::GruvboxDark,
            Self::GruvboxDark => Self::TokyoNight,
            Self::TokyoNight => Self::AyuMirage,
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    /// Parses storage, treating empty input as unset and repairing unknown values.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        match raw.trim() {
            "" => (Self::DEFAULT, None),
            other => match Self::from_id(other) {
                Some(theme) => (theme, None),
                None => (
                    Self::DEFAULT,
                    Some(TerminalSettingsIssue::UnknownTerminalTheme { raw: other.into() }),
                ),
            },
        }
    }

    pub fn to_storage(self) -> String {
        self.id().to_string()
    }
}

/// Selects the floating control used for terminal arrow-key input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalDirectionalControl {
    Joystick,
    Dpad,
    None,
}

impl TerminalDirectionalControl {
    pub const DEFAULT: Self = Self::Joystick;
    pub const ALL: [Self; 3] = [Self::Joystick, Self::Dpad, Self::None];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Joystick => "joystick",
            Self::Dpad => "dpad",
            Self::None => "none",
        }
    }

    /// Parses storage, treating empty input as unset and repairing unknown values.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        let raw = raw.trim();
        if raw.is_empty() {
            return (Self::DEFAULT, None);
        }

        match Self::try_from(raw) {
            Ok(directional_control) => (directional_control, None),
            Err(issue) => (Self::DEFAULT, Some(issue)),
        }
    }

    pub fn to_storage(self) -> String {
        self.id().to_owned()
    }
}

impl TryFrom<&str> for TerminalDirectionalControl {
    type Error = TerminalSettingsIssue;

    fn try_from(raw: &str) -> Result<Self, Self::Error> {
        match raw {
            "joystick" => Ok(Self::Joystick),
            "dpad" => Ok(Self::Dpad),
            "none" => Ok(Self::None),
            raw => Err(TerminalSettingsIssue::UnknownDirectionalControl {
                raw: raw.to_owned(),
            }),
        }
    }
}

/// Validated terminal preferences used by the renderer and settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSettings {
    font_size: TerminalFontSize,
    shortcuts: ShortcutOrder,
    terminal_theme: TerminalTheme,
    directional_control: TerminalDirectionalControl,
}

impl TerminalSettings {
    pub fn font_size(&self) -> TerminalFontSize {
        self.font_size
    }

    pub fn shortcuts(&self) -> &ShortcutOrder {
        &self.shortcuts
    }

    pub fn terminal_theme(&self) -> TerminalTheme {
        self.terminal_theme
    }

    pub fn directional_control(&self) -> TerminalDirectionalControl {
        self.directional_control
    }
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_size: TerminalFontSize::DEFAULT,
            shortcuts: ShortcutOrder::default(),
            terminal_theme: TerminalTheme::DEFAULT,
            directional_control: TerminalDirectionalControl::DEFAULT,
        }
    }
}

/// Result of loading terminal preferences, including any repairs made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalSettingsLoad {
    Valid(TerminalSettings),
    Repaired {
        settings: TerminalSettings,
        issues: Vec<TerminalSettingsIssue>,
    },
}

/// Loads all terminal preferences and reports repaired storage values.
pub fn load_terminal_settings(
    raw_font: &str,
    raw_shortcuts: &str,
    raw_theme: &str,
    raw_directional_control: &str,
) -> TerminalSettingsLoad {
    let (font_size, font_issue) = TerminalFontSize::repair(raw_font);
    let shortcut_load = ShortcutOrder::from_storage(raw_shortcuts);
    let (shortcuts, mut issues) = match shortcut_load {
        TerminalShortcutLoad::Valid(order) => (order, Vec::new()),
        TerminalShortcutLoad::Repaired { order, issues } => (order, issues),
    };
    let (terminal_theme, theme_issue) = TerminalTheme::repair(raw_theme);
    let (directional_control, directional_control_issue) =
        TerminalDirectionalControl::repair(raw_directional_control);

    if let Some(issue) = font_issue {
        issues.insert(0, issue);
    }
    if let Some(issue) = theme_issue {
        issues.push(issue);
    }
    if let Some(issue) = directional_control_issue {
        issues.push(issue);
    }

    let settings = TerminalSettings {
        font_size,
        shortcuts,
        terminal_theme,
        directional_control,
    };
    if issues.is_empty() {
        TerminalSettingsLoad::Valid(settings)
    } else {
        TerminalSettingsLoad::Repaired { settings, issues }
    }
}
/// A validation or persistence-repair issue in terminal settings.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TerminalSettingsIssue {
    #[error("invalid terminal font size: {raw}")]
    InvalidFontSize { raw: String },
    #[error("terminal font size {raw} is outside {min}..={max}")]
    FontSizeOutOfRange { raw: String, min: u8, max: u8 },
    #[error("terminal shortcut storage is empty")]
    EmptyShortcutStorage,
    #[error("unknown terminal shortcut: {raw}")]
    UnknownShortcut { raw: String },
    #[error("duplicate terminal shortcut: {id}")]
    DuplicateShortcut { id: ShortcutId },
    #[error("missing terminal shortcut: {id}")]
    MissingShortcut { id: ShortcutId },
    #[error("cannot move terminal shortcut {id} {direction:?}")]
    MoveUnavailable {
        id: ShortcutId,
        direction: ShortcutMove,
    },
    #[error("unknown terminal theme: {raw}")]
    UnknownTerminalTheme { raw: String },
    #[error("unknown terminal directional control: {raw}")]
    UnknownDirectionalControl { raw: String },
}

impl fmt::Display for ShortcutId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.storage_id())
    }
}

#[cfg(test)]
mod tests;
