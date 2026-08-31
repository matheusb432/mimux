use crate::key_combination_picker::{KeyCombination, KeyCombinationModifier};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum PreviewBuiltInAction {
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
}

impl PreviewBuiltInAction {
    pub(super) const ALL: [Self; 18] = [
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
    ];

    pub(super) const KEYBAR_DEFAULTS: [Self; 12] = [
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

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Escape => "Escape",
            Self::Tab => "Tab",
            Self::Control => "Control",
            Self::Alt => "Alt",
            Self::Interrupt => "Interrupt",
            Self::Backspace => "Backspace",
            Self::Left => "Left arrow",
            Self::Up => "Up arrow",
            Self::Down => "Down arrow",
            Self::Right => "Right arrow",
            Self::Home => "Home",
            Self::End => "End",
            Self::OpenTerminalPicker => "Open terminal picker",
            Self::CreateProjectSession => "New session",
            Self::PasteClipboard => "Paste clipboard",
            Self::BeginSelection => "Select text",
            Self::OpenSettings => "Settings",
            Self::CycleTheme => "Cycle theme",
        }
    }

    pub(super) const fn keybar_label(self) -> Option<&'static str> {
        match self {
            Self::Escape => Some("Esc"),
            Self::Tab => Some("Tab"),
            Self::Control => Some("Ctrl"),
            Self::Alt => Some("Alt"),
            Self::Interrupt => Some("^C"),
            Self::Backspace => Some("\u{232b}"),
            Self::Left => Some("\u{2190}"),
            Self::Up => Some("\u{2191}"),
            Self::Down => Some("\u{2193}"),
            Self::Right => Some("\u{2192}"),
            Self::Home => Some("Home"),
            Self::End => Some("End"),
            Self::OpenTerminalPicker
            | Self::CreateProjectSession
            | Self::PasteClipboard
            | Self::BeginSelection
            | Self::OpenSettings
            | Self::CycleTheme => None,
        }
    }

    pub(super) const fn icon_id(self) -> &'static str {
        match self {
            Self::Escape | Self::Tab | Self::Control | Self::Alt => "keyboard",
            Self::Interrupt => "circle-x",
            Self::Backspace => "delete",
            Self::Left => "arrow-left",
            Self::Up => "arrow-up",
            Self::Down => "arrow-down",
            Self::Right => "arrow-right",
            Self::Home => "arrow-left-to-line",
            Self::End => "arrow-right-to-line",
            Self::OpenTerminalPicker => "terminal",
            Self::CreateProjectSession => "circle-plus",
            Self::PasteClipboard => "clipboard-paste",
            Self::BeginSelection => "text-select",
            Self::OpenSettings => "settings-2",
            Self::CycleTheme => "palette",
        }
    }

    pub(super) const fn detail(self) -> &'static str {
        match self {
            Self::Control | Self::Alt => "Sticky terminal modifier",
            Self::Escape
            | Self::Tab
            | Self::Interrupt
            | Self::Backspace
            | Self::Left
            | Self::Up
            | Self::Down
            | Self::Right
            | Self::Home
            | Self::End => "Terminal key",
            Self::OpenTerminalPicker
            | Self::CreateProjectSession
            | Self::PasteClipboard
            | Self::BeginSelection
            | Self::OpenSettings
            | Self::CycleTheme => "Built-in action",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum PreviewTerminalActionTarget {
    BuiltIn(PreviewBuiltInAction),
    Shared(u32),
}

impl PreviewTerminalActionTarget {
    pub(super) fn key(self) -> String {
        match self {
            Self::BuiltIn(action) => format!("built-in:{action:?}"),
            Self::Shared(action_id) => format!("shared:{action_id}"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct PreviewSharedAction {
    pub(super) id: u32,
    pub(super) label: String,
    pub(super) icon_id: String,
    pub(super) combination: KeyCombination,
}

impl PreviewSharedAction {
    pub(super) const fn target(&self) -> PreviewTerminalActionTarget {
        PreviewTerminalActionTarget::Shared(self.id)
    }

    pub(super) fn detail(&self) -> String {
        self.combination.label("Ctrl", "Alt")
    }
}

pub(super) fn initial_shared_actions() -> Vec<PreviewSharedAction> {
    [
        (
            1,
            "Close pane",
            "terminal",
            'w',
            KeyCombinationModifier::Alt,
        ),
        (
            2,
            "Git status",
            "git-branch",
            'g',
            KeyCombinationModifier::Control,
        ),
    ]
    .into_iter()
    .filter_map(|(id, label, icon_id, key, modifier)| {
        KeyCombination::try_new(key, modifier)
            .ok()
            .map(|combination| PreviewSharedAction {
                id,
                label: label.to_owned(),
                icon_id: icon_id.to_owned(),
                combination,
            })
    })
    .collect()
}
