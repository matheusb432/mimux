use mimux_models::{
    TerminalActionDefinition, TerminalActionText, TerminalBuiltInAction, TerminalKeyCombination,
    TerminalKeyCombinationKey, TerminalKeyCombinationModifier, TerminalTextAction,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Control {
    Keyboard,
    Dpad,
    Scroll,
    Menu,
    QuickRead,
    AltW,
    Hello,
    BuiltIn(TerminalBuiltInAction),
    Overflow,
}

impl Control {
    pub(super) fn catalog() -> Vec<Self> {
        [
            Self::Keyboard,
            Self::Dpad,
            Self::Scroll,
            Self::Menu,
            Self::QuickRead,
            Self::AltW,
            Self::Hello,
        ]
        .into_iter()
        .chain(TerminalBuiltInAction::ALL.into_iter().map(Self::BuiltIn))
        .collect()
    }

    pub(super) const fn size(self) -> f64 {
        match self {
            Self::Dpad => 96.0,
            Self::Keyboard | Self::Scroll => 64.0,
            _ => 48.0,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "Keyboard joystick",
            Self::Dpad => "Keyboard D-pad",
            Self::Scroll => "Scroll roller",
            Self::Menu => "Command menu",
            Self::QuickRead => "Quick read",
            Self::AltW => "Alt+W",
            Self::Hello => "Say hello",
            Self::Overflow => "More controls",
            Self::BuiltIn(action) => match action {
                TerminalBuiltInAction::Escape => "Escape",
                TerminalBuiltInAction::Tab => "Tab",
                TerminalBuiltInAction::Control => "Control",
                TerminalBuiltInAction::Alt => "Alt",
                TerminalBuiltInAction::Interrupt => "Interrupt",
                TerminalBuiltInAction::Backspace => "Backspace",
                TerminalBuiltInAction::Left => "Left arrow",
                TerminalBuiltInAction::Up => "Up arrow",
                TerminalBuiltInAction::Down => "Down arrow",
                TerminalBuiltInAction::Right => "Right arrow",
                TerminalBuiltInAction::Home => "Home",
                TerminalBuiltInAction::End => "End",
                TerminalBuiltInAction::OpenTerminalPicker => "Open terminal picker",
                TerminalBuiltInAction::PasteClipboard => "Paste clipboard",
                TerminalBuiltInAction::BeginSelection => "Select terminal text",
                TerminalBuiltInAction::OpenSettings => "Open settings",
                TerminalBuiltInAction::CycleTheme => "Cycle theme",
                TerminalBuiltInAction::QuickUpload => "Quick upload",
                TerminalBuiltInAction::PreviousSession => "Previous session",
                TerminalBuiltInAction::NextSession => "Next session",
                TerminalBuiltInAction::ToggleTasks => "Tasks",
            },
        }
    }

    pub(super) const fn detail(self) -> &'static str {
        match self {
            Self::Keyboard => "Directional joystick",
            Self::Dpad => "Arrow keys with directional buttons",
            Self::Scroll => "Vertical scroll joystick",
            Self::Menu => "Open the layout's command menu",
            Self::QuickRead => "Open recent terminal files",
            Self::AltW => "Key combination: Alt + W",
            Self::Hello => "Text: hello, world + Enter",
            Self::BuiltIn(_) => "Built-in terminal action",
            Self::Overflow => "Controls that need more room",
        }
    }

    pub(super) const fn icon(self) -> icondata::Icon {
        match self {
            Self::Keyboard => icondata::LuKeyboard,
            Self::Dpad => icondata::LuMove,
            Self::Scroll => icondata::LuChevronsUpDown,
            Self::Menu => icondata::LuCommand,
            Self::QuickRead => icondata::LuFileText,
            Self::AltW => icondata::LuWand,
            Self::Hello => icondata::LuMessageSquare,
            Self::Overflow => icondata::LuEllipsis,
            Self::BuiltIn(action) => match action {
                TerminalBuiltInAction::Escape => icondata::LuCornerUpLeft,
                TerminalBuiltInAction::Tab | TerminalBuiltInAction::End => {
                    icondata::LuArrowRightToLine
                }
                TerminalBuiltInAction::Control | TerminalBuiltInAction::Alt => icondata::LuKeyboard,
                TerminalBuiltInAction::Interrupt => icondata::LuSquare,
                TerminalBuiltInAction::Backspace => icondata::LuDelete,
                TerminalBuiltInAction::Left => icondata::LuArrowLeft,
                TerminalBuiltInAction::Up => icondata::LuArrowUp,
                TerminalBuiltInAction::Down => icondata::LuArrowDown,
                TerminalBuiltInAction::Right => icondata::LuArrowRight,
                TerminalBuiltInAction::Home => icondata::LuArrowLeftToLine,
                TerminalBuiltInAction::OpenTerminalPicker => icondata::LuTerminal,
                TerminalBuiltInAction::PasteClipboard => icondata::LuClipboard,
                TerminalBuiltInAction::BeginSelection => icondata::LuTextSelect,
                TerminalBuiltInAction::OpenSettings => icondata::LuSettings,
                TerminalBuiltInAction::CycleTheme => icondata::LuPalette,
                TerminalBuiltInAction::QuickUpload => icondata::LuUpload,
                TerminalBuiltInAction::PreviousSession => icondata::LuChevronLeft,
                TerminalBuiltInAction::NextSession => icondata::LuChevronRight,
                TerminalBuiltInAction::ToggleTasks => icondata::LuListTodo,
            },
        }
    }

    pub(super) fn definition(self) -> Option<TerminalActionDefinition> {
        match self {
            Self::BuiltIn(action) => Some(TerminalActionDefinition::BuiltIn(action)),
            Self::AltW => TerminalKeyCombination::try_new(
                "w".parse::<TerminalKeyCombinationKey>().ok()?,
                Some(TerminalKeyCombinationModifier::Alt),
            )
            .ok()
            .map(TerminalActionDefinition::KeyCombination),
            Self::Hello => Some(TerminalActionDefinition::Text(TerminalTextAction::new(
                TerminalActionText::try_new("hello, world".to_owned()).ok()?,
                true,
            ))),
            _ => None,
        }
    }

    pub(super) fn activation_message(self) -> String {
        match self.definition() {
            Some(TerminalActionDefinition::Text(text)) => format!(
                "Sent \"{}\"{}.",
                text.text(),
                if text.submit() {
                    " followed by Enter"
                } else {
                    ""
                }
            ),
            Some(TerminalActionDefinition::KeyCombination(_)) => "Sent Alt+W.".to_owned(),
            _ => format!("{} activated.", self.label()),
        }
    }
}
