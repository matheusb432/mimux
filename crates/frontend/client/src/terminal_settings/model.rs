use std::{collections::HashSet, fmt};

use thiserror::Error;

/// Validated terminal font size in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalFontSize(u8);

impl TerminalFontSize {
    pub const MIN: Self = Self(10);
    pub const MAX: Self = Self(20);
    pub const DEFAULT: Self = Self(13);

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

        (
            Self::new(u8::try_from(px).expect("font size range was checked before construction"))
                .expect("font size range was checked before construction"),
            None,
        )
    }

    /// Applies a signed step and clamps the result to the supported range.
    pub fn step(self, delta: i8) -> Self {
        let next = (i16::from(self.0) + i16::from(delta))
            .clamp(i16::from(Self::MIN.0), i16::from(Self::MAX.0));
        Self(u8::try_from(next).expect("font size step clamps to u8 range"))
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

/// Whether the on-screen analog scroll roller is shown in the terminal view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollRoller {
    Enabled,
    Disabled,
}

impl ScrollRoller {
    pub const DEFAULT: Self = Self::Enabled;
    pub const DEFAULT_STORAGE: &str = "on";

    /// Parses storage, treating empty input as unset and repairing unknown values.
    pub fn repair(raw: &str) -> (Self, Option<TerminalSettingsIssue>) {
        match raw.trim() {
            "" => (Self::DEFAULT, None),
            "on" => (Self::Enabled, None),
            "off" => (Self::Disabled, None),
            other => (
                Self::DEFAULT,
                Some(TerminalSettingsIssue::InvalidScrollRoller { raw: other.into() }),
            ),
        }
    }

    pub fn is_enabled(self) -> bool {
        self == Self::Enabled
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Enabled => Self::Disabled,
            Self::Disabled => Self::Enabled,
        }
    }

    pub fn to_storage(self) -> String {
        match self {
            Self::Enabled => Self::DEFAULT_STORAGE.to_string(),
            Self::Disabled => "off".to_string(),
        }
    }
}

/// Describes how a terminal theme relates to application chrome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalThemeTag {
    Dark,
    Light,
    FollowsShell,
}

impl TerminalThemeTag {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::FollowsShell => "follows app theme",
        }
    }
}

/// A selectable terminal color scheme.
///
/// [`TerminalTheme::Default`] follows application chrome and xterm defaults; other variants provide
/// complete palettes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalTheme {
    Default,
    AyuMirage,
    AyuLight,
    CatppuccinMocha,
    GruvboxDark,
    TokyoNight,
}

impl TerminalTheme {
    pub const DEFAULT: Self = Self::Default;
    /// Switcher order with [`TerminalTheme::Default`] as the fallback.
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::AyuMirage,
        Self::AyuLight,
        Self::CatppuccinMocha,
        Self::GruvboxDark,
        Self::TokyoNight,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AyuMirage => "ayu-mirage",
            Self::AyuLight => "ayu-light",
            Self::CatppuccinMocha => "catppuccin-mocha",
            Self::GruvboxDark => "gruvbox-dark",
            Self::TokyoNight => "tokyo-night",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::AyuMirage => "Ayu Mirage",
            Self::AyuLight => "Ayu Light",
            Self::CatppuccinMocha => "Catppuccin Mocha",
            Self::GruvboxDark => "Gruvbox Dark",
            Self::TokyoNight => "Tokyo Night",
        }
    }

    pub fn tag(self) -> TerminalThemeTag {
        match self {
            Self::Default => TerminalThemeTag::FollowsShell,
            Self::AyuLight => TerminalThemeTag::Light,
            _ => TerminalThemeTag::Dark,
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

/// Validated terminal preferences used by the renderer and settings UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSettings {
    font_size: TerminalFontSize,
    shortcuts: ShortcutOrder,
    scroll_roller: ScrollRoller,
    terminal_theme: TerminalTheme,
}

impl TerminalSettings {
    pub fn font_size(&self) -> TerminalFontSize {
        self.font_size
    }

    pub fn shortcuts(&self) -> &ShortcutOrder {
        &self.shortcuts
    }

    pub fn scroll_roller(&self) -> ScrollRoller {
        self.scroll_roller
    }

    pub fn terminal_theme(&self) -> TerminalTheme {
        self.terminal_theme
    }
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_size: TerminalFontSize::DEFAULT,
            shortcuts: ShortcutOrder::default(),
            scroll_roller: ScrollRoller::DEFAULT,
            terminal_theme: TerminalTheme::DEFAULT,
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
    raw_roller: &str,
    raw_theme: &str,
) -> TerminalSettingsLoad {
    let (font_size, font_issue) = TerminalFontSize::repair(raw_font);
    let shortcut_load = ShortcutOrder::from_storage(raw_shortcuts);
    let (shortcuts, mut issues) = match shortcut_load {
        TerminalShortcutLoad::Valid(order) => (order, Vec::new()),
        TerminalShortcutLoad::Repaired { order, issues } => (order, issues),
    };
    let (scroll_roller, roller_issue) = ScrollRoller::repair(raw_roller);
    let (terminal_theme, theme_issue) = TerminalTheme::repair(raw_theme);

    if let Some(issue) = font_issue {
        issues.insert(0, issue);
    }
    if let Some(issue) = roller_issue {
        issues.push(issue);
    }
    if let Some(issue) = theme_issue {
        issues.push(issue);
    }

    let settings = TerminalSettings {
        font_size,
        shortcuts,
        scroll_roller,
        terminal_theme,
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
    #[error("invalid scroll-roller setting: {raw}")]
    InvalidScrollRoller { raw: String },
    #[error("unknown terminal theme: {raw}")]
    UnknownTerminalTheme { raw: String },
}

impl fmt::Display for ShortcutId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.storage_id())
    }
}

#[cfg(test)]
mod tests;
