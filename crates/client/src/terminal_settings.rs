use std::{collections::HashSet, fmt};

use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;
use thiserror::Error;

pub const STORAGE_FONT_SIZE: &str = "sapp.terminal.fontSize";
pub const STORAGE_SHORTCUTS: &str = "sapp.terminal.shortcuts";
pub const STORAGE_SCROLL_ROLLER: &str = "sapp.terminal.scrollRoller";
pub const STORAGE_TERMINAL_THEME: &str = "sapp.terminal.theme";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalFontSize(u8);

impl TerminalFontSize {
    pub const MIN: Self = Self(10);
    pub const MAX: Self = Self(20);
    pub const DEFAULT: Self = Self(13);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutId {
    Esc,
    Tab,
    Ctrl,
    Alt,
    Interrupt,
    Left,
    Up,
    Down,
    Right,
    Home,
    End,
}

impl ShortcutId {
    pub const ALL: [Self; 11] = [
        Self::Esc,
        Self::Tab,
        Self::Ctrl,
        Self::Alt,
        Self::Interrupt,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutState {
    Enabled,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutMove {
    Up,
    Down,
}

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
    pub const DEFAULT_STORAGE: &str = "esc,tab,ctrl,alt,interrupt,left,up,down,right,home,end";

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

    /// Parse persisted storage. Empty = unset → default, no diagnostic; an
    /// unrecognized non-empty value repairs to default and reports it.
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

/// A selectable terminal color scheme. `Default` keeps today's look (chrome
/// from the shell's `:root` vars, ANSI left to xterm); the rest are full,
/// self-contained palettes (see `terminal::render::palette`).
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
    /// Switcher order; `Default` first so it is the fallback.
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

    /// Parse persisted storage. Empty = unset → default, no diagnostic; an
    /// unrecognized non-empty value repairs to default and reports it.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalSettingsLoad {
    Valid(TerminalSettings),
    Repaired {
        settings: TerminalSettings,
        issues: Vec<TerminalSettingsIssue>,
    },
}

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

#[derive(Clone, Copy)]
pub struct TerminalSettingsCtx {
    pub settings: Signal<TerminalSettings>,
    pub issues: Signal<Vec<TerminalSettingsIssue>>,
    pub set_font_size: Callback<TerminalFontSize>,
    pub step_font_size: Callback<i8>,
    pub toggle_shortcut: Callback<ShortcutId>,
    pub move_shortcut: Callback<(ShortcutId, ShortcutMove)>,
    pub toggle_scroll_roller: Callback<()>,
    pub set_terminal_theme: Callback<TerminalTheme>,
}

pub fn provide_terminal_settings() -> TerminalSettingsCtx {
    let (raw_font, set_raw_font, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_FONT_SIZE);
    let (raw_shortcuts, set_raw_shortcuts, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_SHORTCUTS);
    let (raw_roller, set_raw_roller, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_SCROLL_ROLLER);
    let (raw_theme, set_raw_theme, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_TERMINAL_THEME);

    let settings = RwSignal::new(TerminalSettings::default());
    let issues = RwSignal::new(Vec::<TerminalSettingsIssue>::new());

    Effect::new(move |_| {
        let load = load_terminal_settings(
            &raw_font.get(),
            &raw_shortcuts.get(),
            &raw_roller.get(),
            &raw_theme.get(),
        );
        let (next, next_issues) = match load {
            TerminalSettingsLoad::Valid(settings) => (settings, Vec::new()),
            TerminalSettingsLoad::Repaired { settings, issues } => {
                set_raw_font.set(settings.font_size().to_storage());
                set_raw_shortcuts.set(settings.shortcuts().to_storage());
                set_raw_roller.set(settings.scroll_roller().to_storage());
                set_raw_theme.set(settings.terminal_theme().to_storage());
                (settings, issues)
            }
        };
        settings.set(next);
        issues.set(next_issues);
    });

    let set_raw_font_for_set = set_raw_font;
    let settings_for_step = settings;
    let set_raw_font_for_step = set_raw_font;
    let settings_for_toggle = settings;
    let set_raw_shortcuts_for_toggle = set_raw_shortcuts;
    let settings_for_move = settings;
    let set_raw_shortcuts_for_move = set_raw_shortcuts;
    let issues_for_move = issues;

    let ctx = TerminalSettingsCtx {
        settings: settings.into(),
        issues: issues.into(),
        set_font_size: Callback::new(move |font_size: TerminalFontSize| {
            set_raw_font_for_set.set(font_size.to_storage());
        }),
        step_font_size: Callback::new(move |delta: i8| {
            let next = settings_for_step.get_untracked().font_size().step(delta);
            set_raw_font_for_step.set(next.to_storage());
        }),
        toggle_shortcut: Callback::new(move |id: ShortcutId| {
            let next = settings_for_toggle.get_untracked().shortcuts().toggle(id);
            set_raw_shortcuts_for_toggle.set(next.to_storage());
        }),
        move_shortcut: Callback::new(move |(id, direction): (ShortcutId, ShortcutMove)| {
            match settings_for_move
                .get_untracked()
                .shortcuts()
                .move_slot(id, direction)
            {
                Ok(next) => set_raw_shortcuts_for_move.set(next.to_storage()),
                Err(issue) => issues_for_move.set(vec![issue]),
            }
        }),
        toggle_scroll_roller: Callback::new(move |()| {
            let next = settings.get_untracked().scroll_roller().toggled();
            set_raw_roller.set(next.to_storage());
        }),
        set_terminal_theme: Callback::new(move |theme: TerminalTheme| {
            set_raw_theme.set(theme.to_storage());
        }),
    };
    provide_context(ctx);
    ctx
}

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
mod tests {
    use super::*;

    #[test]
    fn font_size_accepts_bounds_and_default() {
        assert_eq!(TerminalFontSize::new(10).unwrap().as_px(), 10);
        assert_eq!(TerminalFontSize::DEFAULT.as_px(), 13);
        assert_eq!(TerminalFontSize::new(20).unwrap().as_px(), 20);
    }

    #[test]
    fn font_size_rejects_out_of_range() {
        assert_eq!(
            TerminalFontSize::new(9).unwrap_err(),
            TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "9".into(),
                min: 10,
                max: 20,
            }
        );
        assert_eq!(
            TerminalFontSize::new(21).unwrap_err(),
            TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "21".into(),
                min: 10,
                max: 20,
            }
        );
    }

    #[test]
    fn malformed_font_size_repairs_to_default() {
        let load = load_terminal_settings(
            "huge",
            ShortcutOrder::DEFAULT_STORAGE,
            ScrollRoller::DEFAULT_STORAGE,
            "",
        );
        let TerminalSettingsLoad::Repaired { settings, issues } = load else {
            panic!("malformed font size should repair");
        };
        assert_eq!(settings.font_size(), TerminalFontSize::DEFAULT);
        assert_eq!(
            issues,
            vec![TerminalSettingsIssue::InvalidFontSize { raw: "huge".into() }]
        );
    }

    #[test]
    fn out_of_range_font_size_repairs_by_clamping() {
        let load = load_terminal_settings(
            "42",
            ShortcutOrder::DEFAULT_STORAGE,
            ScrollRoller::DEFAULT_STORAGE,
            "",
        );
        let TerminalSettingsLoad::Repaired { settings, issues } = load else {
            panic!("out-of-range font size should repair");
        };
        assert_eq!(settings.font_size().as_px(), 20);
        assert_eq!(
            issues,
            vec![TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "42".into(),
                min: 10,
                max: 20,
            }]
        );
    }

    #[test]
    fn wide_numeric_font_size_repairs_by_clamping() {
        let high = load_terminal_settings(
            "999",
            ShortcutOrder::DEFAULT_STORAGE,
            ScrollRoller::DEFAULT_STORAGE,
            "",
        );
        let TerminalSettingsLoad::Repaired {
            settings: high_settings,
            issues: high_issues,
        } = high
        else {
            panic!("wide high font size should repair");
        };
        assert_eq!(high_settings.font_size(), TerminalFontSize::MAX);
        assert_eq!(
            high_issues,
            vec![TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "999".into(),
                min: 10,
                max: 20,
            }]
        );

        let very_high = load_terminal_settings(
            "999999",
            ShortcutOrder::DEFAULT_STORAGE,
            ScrollRoller::DEFAULT_STORAGE,
            "",
        );
        let TerminalSettingsLoad::Repaired {
            settings: very_high_settings,
            issues: very_high_issues,
        } = very_high
        else {
            panic!("very high font size should repair");
        };
        assert_eq!(very_high_settings.font_size(), TerminalFontSize::MAX);
        assert_eq!(
            very_high_issues,
            vec![TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "999999".into(),
                min: 10,
                max: 20,
            }]
        );

        let low = load_terminal_settings(
            "-1",
            ShortcutOrder::DEFAULT_STORAGE,
            ScrollRoller::DEFAULT_STORAGE,
            "",
        );
        let TerminalSettingsLoad::Repaired {
            settings: low_settings,
            issues: low_issues,
        } = low
        else {
            panic!("negative font size should repair");
        };
        assert_eq!(low_settings.font_size(), TerminalFontSize::MIN);
        assert_eq!(
            low_issues,
            vec![TerminalSettingsIssue::FontSizeOutOfRange {
                raw: "-1".into(),
                min: 10,
                max: 20,
            }]
        );
    }

    #[test]
    fn repaired_settings_have_canonical_storage_values() {
        let TerminalSettingsLoad::Repaired { settings, .. } =
            load_terminal_settings("oops", "esc,esc", ScrollRoller::DEFAULT_STORAGE, "")
        else {
            panic!("bad storage should repair");
        };
        assert_eq!(settings.font_size().to_storage(), "13");
        assert_eq!(
            settings.shortcuts().to_storage(),
            "esc,!tab,!ctrl,!alt,!interrupt,!left,!up,!down,!right,!home,!end"
        );
    }

    #[test]
    fn font_size_step_clamps_to_supported_range() {
        assert_eq!(TerminalFontSize::MIN.step(-1), TerminalFontSize::MIN);
        assert_eq!(TerminalFontSize::DEFAULT.step(1).as_px(), 14);
        assert_eq!(TerminalFontSize::MAX.step(1), TerminalFontSize::MAX);
    }

    #[test]
    fn default_shortcut_storage_loads_all_enabled_in_order() {
        let TerminalShortcutLoad::Valid(order) =
            ShortcutOrder::from_storage(ShortcutOrder::DEFAULT_STORAGE)
        else {
            panic!("default shortcut storage should be valid");
        };
        let ids: Vec<_> = order.slots().iter().map(|slot| slot.id()).collect();
        assert_eq!(ids, ShortcutId::ALL);
        assert!(order.slots().iter().all(|slot| slot.enabled()));
        assert_eq!(order.to_storage(), ShortcutOrder::DEFAULT_STORAGE);
        assert!(ShortcutOrder::DEFAULT_STORAGE.ends_with("home,end"));
    }

    #[test]
    fn empty_shortcut_storage_repairs_to_default() {
        let load = ShortcutOrder::from_storage("");
        let TerminalShortcutLoad::Repaired { order, issues } = load else {
            panic!("empty shortcut storage should repair");
        };
        assert_eq!(order.to_storage(), ShortcutOrder::DEFAULT_STORAGE);
        assert_eq!(issues, vec![TerminalSettingsIssue::EmptyShortcutStorage]);
    }

    #[test]
    fn old_page_shortcut_storage_migrates_to_home_and_end() {
        let TerminalShortcutLoad::Valid(order) = ShortcutOrder::from_storage(
            "esc,tab,ctrl,alt,interrupt,left,up,down,right,page_up,page_down",
        ) else {
            panic!("old complete shortcut storage should migrate without repair issue");
        };

        assert_eq!(order.to_storage(), ShortcutOrder::DEFAULT_STORAGE);
    }

    #[test]
    fn shortcut_storage_reports_unknown_duplicate_and_missing() {
        let load = ShortcutOrder::from_storage("esc,esc,nope,!tab");
        let TerminalShortcutLoad::Repaired { order, issues } = load else {
            panic!("unexpected shortcut storage should repair");
        };
        assert_eq!(
            issues,
            vec![
                TerminalSettingsIssue::DuplicateShortcut {
                    id: ShortcutId::Esc
                },
                TerminalSettingsIssue::UnknownShortcut { raw: "nope".into() },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Ctrl
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Alt
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Interrupt,
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Left
                },
                TerminalSettingsIssue::MissingShortcut { id: ShortcutId::Up },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Down
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Right
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::Home
                },
                TerminalSettingsIssue::MissingShortcut {
                    id: ShortcutId::End,
                },
            ]
        );
        assert_eq!(order.slots()[0].id(), ShortcutId::Esc);
        assert!(order.slots()[0].enabled());
        assert_eq!(order.slots()[1].id(), ShortcutId::Tab);
        assert!(!order.slots()[1].enabled());
    }

    #[test]
    fn toggle_preserves_order_and_changes_only_state() {
        let order = ShortcutOrder::default();
        let next = order.toggle(ShortcutId::Esc);
        assert_eq!(next.slots()[0].id(), ShortcutId::Esc);
        assert!(!next.slots()[0].enabled());
        assert_eq!(next.slots()[1].id(), ShortcutId::Tab);
        assert!(next.slots()[1].enabled());
        assert!(next.to_storage().starts_with("!esc,tab"));
    }

    #[test]
    fn move_slot_swaps_with_neighbor_and_reports_boundaries() {
        let order = ShortcutOrder::default();
        let moved = order
            .move_slot(ShortcutId::Tab, ShortcutMove::Up)
            .expect("tab can move up");
        assert_eq!(moved.slots()[0].id(), ShortcutId::Tab);
        assert_eq!(moved.slots()[1].id(), ShortcutId::Esc);
        assert_eq!(
            moved
                .move_slot(ShortcutId::Tab, ShortcutMove::Up)
                .unwrap_err(),
            TerminalSettingsIssue::MoveUnavailable {
                id: ShortcutId::Tab,
                direction: ShortcutMove::Up,
            }
        );
    }

    #[test]
    fn shortcut_order_reports_available_moves() {
        let order = ShortcutOrder::default();

        assert!(!order.can_move(ShortcutId::Esc, ShortcutMove::Up));
        assert!(order.can_move(ShortcutId::Esc, ShortcutMove::Down));
        assert!(order.can_move(ShortcutId::Tab, ShortcutMove::Up));
        assert!(order.can_move(ShortcutId::Tab, ShortcutMove::Down));
        assert!(order.can_move(ShortcutId::End, ShortcutMove::Up));
        assert!(!order.can_move(ShortcutId::End, ShortcutMove::Down));
    }

    #[test]
    fn enabled_shortcuts_preserve_configured_order() {
        let TerminalShortcutLoad::Valid(order) =
            ShortcutOrder::from_storage("tab,!esc,ctrl,!alt,interrupt,left,up,down,right,home,end")
        else {
            panic!("complete shortcut storage should stay valid");
        };
        let enabled: Vec<_> = order.enabled().map(ShortcutSlot::id).collect();

        assert_eq!(
            enabled,
            vec![
                ShortcutId::Tab,
                ShortcutId::Ctrl,
                ShortcutId::Interrupt,
                ShortcutId::Left,
                ShortcutId::Up,
                ShortcutId::Down,
                ShortcutId::Right,
                ShortcutId::Home,
                ShortcutId::End,
            ]
        );
    }

    #[test]
    fn shortcut_id_display_uses_storage_id() {
        assert_eq!(ShortcutId::End.to_string(), "end");
        assert_eq!(ShortcutId::Interrupt.to_string(), "interrupt");
    }

    #[test]
    fn shortcut_enabled_state_is_looked_up_by_id() {
        let TerminalShortcutLoad::Valid(order) =
            ShortcutOrder::from_storage("tab,!esc,ctrl,!alt,interrupt,left,up,down,right,home,end")
        else {
            panic!("complete shortcut storage should stay valid");
        };

        assert_eq!(order.is_enabled(ShortcutId::Esc), Some(false));
        assert_eq!(order.is_enabled(ShortcutId::Tab), Some(true));
    }

    #[test]
    fn scroll_roller_defaults_enabled_and_round_trips() {
        assert!(ScrollRoller::DEFAULT.is_enabled());
        assert_eq!(ScrollRoller::repair("on").0, ScrollRoller::Enabled);
        assert_eq!(ScrollRoller::repair("off").0, ScrollRoller::Disabled);
        assert_eq!(ScrollRoller::Enabled.to_storage(), "on");
        assert_eq!(ScrollRoller::Disabled.to_storage(), "off");
        assert!(ScrollRoller::repair("on").1.is_none());
    }

    #[test]
    fn empty_roller_storage_is_default_without_issue() {
        let (roller, issue) = ScrollRoller::repair("");
        assert_eq!(roller, ScrollRoller::DEFAULT);
        assert!(issue.is_none());
    }

    #[test]
    fn malformed_roller_storage_repairs_to_default_with_issue() {
        let (roller, issue) = ScrollRoller::repair("maybe");
        assert_eq!(roller, ScrollRoller::DEFAULT);
        assert_eq!(
            issue,
            Some(TerminalSettingsIssue::InvalidScrollRoller {
                raw: "maybe".into()
            })
        );
    }

    #[test]
    fn load_threads_roller_and_reports_invalid() {
        let load = load_terminal_settings("13", ShortcutOrder::DEFAULT_STORAGE, "nope", "");
        let TerminalSettingsLoad::Repaired { settings, issues } = load else {
            panic!("bad roller storage should repair");
        };
        assert_eq!(settings.scroll_roller(), ScrollRoller::Enabled);
        assert!(
            issues.contains(&TerminalSettingsIssue::InvalidScrollRoller { raw: "nope".into() })
        );
    }

    #[test]
    fn terminal_theme_all_has_six_unique_ids_default_first() {
        let ids: Vec<_> = TerminalTheme::ALL.iter().map(|t| t.id()).collect();
        assert_eq!(ids.len(), 6);
        assert_eq!(TerminalTheme::ALL[0], TerminalTheme::Default);
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 6, "ids must be unique");
    }

    #[test]
    fn terminal_theme_repair_maps_empty_and_known_and_unknown() {
        assert_eq!(TerminalTheme::repair("").0, TerminalTheme::Default);
        assert!(TerminalTheme::repair("").1.is_none());
        assert_eq!(
            TerminalTheme::repair("ayu-mirage").0,
            TerminalTheme::AyuMirage
        );
        assert!(TerminalTheme::repair("ayu-mirage").1.is_none());
        let (repaired, issue) = TerminalTheme::repair("bogus");
        assert_eq!(repaired, TerminalTheme::Default);
        assert!(matches!(
            issue,
            Some(TerminalSettingsIssue::UnknownTerminalTheme { .. })
        ));
    }

    #[test]
    fn terminal_theme_to_storage_roundtrips_through_repair() {
        for theme in TerminalTheme::ALL {
            assert_eq!(TerminalTheme::repair(&theme.to_storage()).0, theme);
        }
    }

    #[test]
    fn terminal_theme_tags_are_sensible() {
        assert_eq!(TerminalTheme::Default.tag(), TerminalThemeTag::FollowsShell);
        assert_eq!(TerminalTheme::AyuLight.tag(), TerminalThemeTag::Light);
        assert_eq!(TerminalTheme::AyuMirage.tag(), TerminalThemeTag::Dark);
    }
}
