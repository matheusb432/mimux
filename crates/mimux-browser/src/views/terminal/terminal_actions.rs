//! Shared terminal-action presentation and interaction contracts.

pub(crate) mod item_configuration;

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionDefinition, CmdPaletteItemLabel, CmdPaletteKeypressModifier,
    CmdPaletteMenuId, TerminalActionTarget, TerminalBuiltInAction, rgb_color::RgbColor,
};

use crate::views::projects::project_icon_catalog::project_icon_option;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TerminalActionSelection {
    Custom(CmdPaletteAction),
    BuiltIn(TerminalBuiltInAction),
}

impl TerminalActionSelection {
    pub(crate) fn resolve(
        target: TerminalActionTarget,
        actions: &[CmdPaletteAction],
    ) -> Option<Self> {
        match target {
            TerminalActionTarget::Custom(action_id) => actions
                .iter()
                .find(|action| action.id() == action_id)
                .cloned()
                .map(Self::Custom),
            TerminalActionTarget::BuiltIn(action) => Some(Self::BuiltIn(action)),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalActionHandlers {
    is_available: Callback<TerminalActionSelection, bool>,
    on_activate: Callback<TerminalActionSelection, bool>,
}

impl TerminalActionHandlers {
    #[must_use]
    pub(crate) fn new(
        is_available: Callback<TerminalActionSelection, bool>,
        on_activate: Callback<TerminalActionSelection, bool>,
    ) -> Self {
        Self {
            is_available,
            on_activate,
        }
    }

    pub(crate) fn is_available(self, selection: TerminalActionSelection) -> bool {
        self.is_available.run(selection)
    }

    pub(crate) fn activate(self, selection: TerminalActionSelection) -> bool {
        self.on_activate.run(selection)
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct TerminalActionPresentation {
    pub(crate) label: String,
    pub(crate) configured_label: Option<String>,
    pub(crate) detail: String,
    pub(crate) icon: icondata::Icon,
    pub(crate) color: Option<RgbColor>,
    pub(crate) keybar_content: TerminalActionKeybarContent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminalActionKeybarContent {
    CompactLabel(&'static str),
    IconAndLabel,
    IconOnly,
}

impl TerminalActionKeybarContent {
    pub(crate) const fn compact_label(self) -> Option<&'static str> {
        match self {
            Self::CompactLabel(label) => Some(label),
            Self::IconAndLabel | Self::IconOnly => None,
        }
    }
}

pub(crate) fn terminal_action_presentation(
    locale: Locale,
    selection: &TerminalActionSelection,
) -> TerminalActionPresentation {
    match selection {
        TerminalActionSelection::Custom(action) => TerminalActionPresentation {
            label: custom_action_display_label(action.label(), action.icon().as_ref()),
            configured_label: action.label().map(ToString::to_string),
            detail: custom_action_detail(locale, action.definition()),
            icon: terminal_action_icon(action.icon().as_ref()),
            color: action.color_override(),
            keybar_content: if action.label().is_some() {
                TerminalActionKeybarContent::IconAndLabel
            } else {
                TerminalActionKeybarContent::IconOnly
            },
        },
        TerminalActionSelection::BuiltIn(action) => built_in_presentation(locale, *action),
    }
}

pub(crate) fn built_in_presentation(
    locale: Locale,
    action: TerminalBuiltInAction,
) -> TerminalActionPresentation {
    let label = built_in_label(locale, action);
    TerminalActionPresentation {
        configured_label: Some(label.clone()),
        label,
        detail: built_in_detail(locale, action),
        icon: built_in_icon(action),
        color: None,
        keybar_content: built_in_keybar_label(action).map_or(
            TerminalActionKeybarContent::IconAndLabel,
            TerminalActionKeybarContent::CompactLabel,
        ),
    }
}

fn built_in_label(locale: Locale, action: TerminalBuiltInAction) -> String {
    match action {
        TerminalBuiltInAction::Escape => td_string!(locale, terminal_actions.escape),
        TerminalBuiltInAction::Tab => td_string!(locale, terminal_actions.tab),
        TerminalBuiltInAction::Control => td_string!(locale, terminal_actions.control),
        TerminalBuiltInAction::Alt => td_string!(locale, terminal_actions.alt),
        TerminalBuiltInAction::Interrupt => td_string!(locale, terminal_actions.interrupt),
        TerminalBuiltInAction::Backspace => td_string!(locale, terminal_actions.backspace),
        TerminalBuiltInAction::Left => td_string!(locale, terminal_actions.left),
        TerminalBuiltInAction::Up => td_string!(locale, terminal_actions.up),
        TerminalBuiltInAction::Down => td_string!(locale, terminal_actions.down),
        TerminalBuiltInAction::Right => td_string!(locale, terminal_actions.right),
        TerminalBuiltInAction::Home => td_string!(locale, terminal_actions.home),
        TerminalBuiltInAction::End => td_string!(locale, terminal_actions.end),
        TerminalBuiltInAction::OpenTerminalPicker => {
            td_string!(locale, terminal_actions.open_terminal_picker)
        }
        TerminalBuiltInAction::CreateProjectSession => {
            td_string!(locale, terminal_actions.create_project_session)
        }
        TerminalBuiltInAction::PasteClipboard => {
            td_string!(locale, terminal_actions.paste_clipboard)
        }
        TerminalBuiltInAction::BeginSelection => {
            td_string!(locale, terminal_actions.begin_selection)
        }
        TerminalBuiltInAction::OpenSettings => td_string!(locale, common.settings),
        TerminalBuiltInAction::CycleTheme => td_string!(locale, terminal_actions.cycle_theme),
        TerminalBuiltInAction::QuickUpload => td_string!(locale, terminal_actions.quick_upload),
    }
    .to_owned()
}

fn built_in_detail(locale: Locale, action: TerminalBuiltInAction) -> String {
    match action {
        TerminalBuiltInAction::Control | TerminalBuiltInAction::Alt => {
            td_string!(locale, terminal_actions.sticky_modifier)
        }
        TerminalBuiltInAction::Escape
        | TerminalBuiltInAction::Tab
        | TerminalBuiltInAction::Interrupt
        | TerminalBuiltInAction::Backspace
        | TerminalBuiltInAction::Left
        | TerminalBuiltInAction::Up
        | TerminalBuiltInAction::Down
        | TerminalBuiltInAction::Right
        | TerminalBuiltInAction::Home
        | TerminalBuiltInAction::End => td_string!(locale, terminal_actions.terminal_key),
        TerminalBuiltInAction::OpenTerminalPicker
        | TerminalBuiltInAction::CreateProjectSession
        | TerminalBuiltInAction::PasteClipboard
        | TerminalBuiltInAction::BeginSelection
        | TerminalBuiltInAction::OpenSettings
        | TerminalBuiltInAction::CycleTheme
        | TerminalBuiltInAction::QuickUpload => {
            td_string!(locale, terminal_actions.built_in_action)
        }
    }
    .to_owned()
}

fn built_in_icon(action: TerminalBuiltInAction) -> icondata::Icon {
    match action {
        TerminalBuiltInAction::Escape
        | TerminalBuiltInAction::Tab
        | TerminalBuiltInAction::Control
        | TerminalBuiltInAction::Alt => icondata::LuKeyboard,
        TerminalBuiltInAction::Interrupt => icondata::LuCircleX,
        TerminalBuiltInAction::Backspace => icondata::LuDelete,
        TerminalBuiltInAction::Left => icondata::LuArrowLeft,
        TerminalBuiltInAction::Up => icondata::LuArrowUp,
        TerminalBuiltInAction::Down => icondata::LuArrowDown,
        TerminalBuiltInAction::Right => icondata::LuArrowRight,
        TerminalBuiltInAction::Home => icondata::LuArrowLeftToLine,
        TerminalBuiltInAction::End => icondata::LuArrowRightToLine,
        TerminalBuiltInAction::OpenTerminalPicker => icondata::LuSquareTerminal,
        TerminalBuiltInAction::CreateProjectSession => icondata::LuPlus,
        TerminalBuiltInAction::PasteClipboard => icondata::LuClipboardPaste,
        TerminalBuiltInAction::BeginSelection => icondata::LuTextSelect,
        TerminalBuiltInAction::OpenSettings => icondata::LuSettings2,
        TerminalBuiltInAction::CycleTheme => icondata::LuPalette,
        TerminalBuiltInAction::QuickUpload => icondata::LuUpload,
    }
}

fn built_in_keybar_label(action: TerminalBuiltInAction) -> Option<&'static str> {
    match action {
        TerminalBuiltInAction::Escape => Some("Esc"),
        TerminalBuiltInAction::Tab => Some("Tab"),
        TerminalBuiltInAction::Control => Some("Ctrl"),
        TerminalBuiltInAction::Alt => Some("Alt"),
        TerminalBuiltInAction::Interrupt => Some("^C"),
        TerminalBuiltInAction::Backspace => Some("\u{232b}"),
        TerminalBuiltInAction::Left => Some("\u{2190}"),
        TerminalBuiltInAction::Up => Some("\u{2191}"),
        TerminalBuiltInAction::Down => Some("\u{2193}"),
        TerminalBuiltInAction::Right => Some("\u{2192}"),
        TerminalBuiltInAction::Home => Some("Home"),
        TerminalBuiltInAction::End => Some("End"),
        TerminalBuiltInAction::OpenTerminalPicker
        | TerminalBuiltInAction::CreateProjectSession
        | TerminalBuiltInAction::PasteClipboard
        | TerminalBuiltInAction::BeginSelection
        | TerminalBuiltInAction::OpenSettings
        | TerminalBuiltInAction::CycleTheme
        | TerminalBuiltInAction::QuickUpload => None,
    }
}

pub(crate) fn terminal_action_icon(icon_id: &str) -> icondata::Icon {
    project_icon_option(icon_id).map_or(icondata::LuCircleHelp, |option| option.data)
}

pub(crate) fn custom_action_display_label(
    label: Option<&CmdPaletteItemLabel>,
    icon_id: &str,
) -> String {
    label.map_or_else(
        || {
            project_icon_option(icon_id)
                .map_or(icon_id, |option| option.label)
                .to_owned()
        },
        ToString::to_string,
    )
}

fn keypress_shortcut(
    locale: Locale,
    key: String,
    modifier: Option<CmdPaletteKeypressModifier>,
) -> String {
    let Some(modifier) = modifier else {
        return key;
    };
    let modifier = match modifier {
        CmdPaletteKeypressModifier::Control => td_string!(locale, command_palette.control),
        CmdPaletteKeypressModifier::Alt => td_string!(locale, command_palette.alt),
    };
    format!("{modifier} + {key}")
}

pub(crate) fn custom_action_detail(
    locale: Locale,
    definition: &CmdPaletteActionDefinition,
) -> String {
    match definition {
        CmdPaletteActionDefinition::Keypress(keypress) => {
            let key = keypress
                .key()
                .as_ref()
                .chars()
                .next()
                .filter(|_| keypress.key().as_ref().len() == 1)
                .map_or_else(
                    || keypress.key().to_string(),
                    |key| key.to_ascii_uppercase().to_string(),
                );
            let shortcut = keypress_shortcut(locale, key, keypress.modifier());
            td_string!(locale, command_palette.shared_shortcut, shortcut = shortcut)
        }
        CmdPaletteActionDefinition::Text(action) if action.submit() => {
            td_string!(locale, command_palette.shared_command).to_owned()
        }
        CmdPaletteActionDefinition::Text(_) => {
            td_string!(locale, command_palette.shared_text).to_owned()
        }
    }
}

pub(crate) fn terminal_action_key(target: TerminalActionTarget) -> String {
    match target {
        TerminalActionTarget::Custom(action_id) => format!("action:{action_id}"),
        TerminalActionTarget::BuiltIn(action) => format!("built-in:{action}"),
    }
}

pub(crate) fn cmd_palette_menu_key(menu_id: CmdPaletteMenuId) -> String {
    format!("menu:{menu_id}")
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        CmdPaletteActionConfiguration, CmdPaletteActionDefinition, CmdPaletteActionId,
        CmdPaletteActionText, CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteKeypress,
        CmdPaletteKeypressKey, CmdPaletteTextAction,
    };

    use super::*;

    fn action_with(id: i64, label: &str) -> CmdPaletteAction {
        CmdPaletteAction::new(
            CmdPaletteActionId::try_new(id).unwrap(),
            CmdPaletteActionConfiguration::new(
                Some(CmdPaletteItemLabel::try_new(label).unwrap()),
                CmdPaletteIcon::try_new("terminal").unwrap(),
                CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                    CmdPaletteActionText::try_new("git status").unwrap(),
                    false,
                )),
            ),
        )
    }

    fn action() -> CmdPaletteAction {
        action_with(7, "Status")
    }

    #[test]
    fn selections_resolve_built_ins_and_cataloged_custom_actions() {
        let action = action();

        assert_eq!(
            TerminalActionSelection::resolve(
                TerminalActionTarget::Custom(action.id()),
                std::slice::from_ref(&action),
            ),
            Some(TerminalActionSelection::Custom(action))
        );
        assert_eq!(
            TerminalActionSelection::resolve(
                TerminalActionTarget::BuiltIn(TerminalBuiltInAction::PasteClipboard),
                &[],
            ),
            Some(TerminalActionSelection::BuiltIn(
                TerminalBuiltInAction::PasteClipboard
            ))
        );
    }

    #[test]
    fn built_in_presentation_covers_compact_and_full_keybar_actions() {
        let escape = built_in_presentation(Locale::pt_BR, TerminalBuiltInAction::Escape);
        let paste = built_in_presentation(Locale::en, TerminalBuiltInAction::PasteClipboard);

        assert_eq!(escape.label, "Escape");
        assert_eq!(
            escape.keybar_content,
            TerminalActionKeybarContent::CompactLabel("Esc")
        );
        assert_eq!(paste.label, "Paste clipboard");
        assert_eq!(
            paste.keybar_content,
            TerminalActionKeybarContent::IconAndLabel
        );
    }

    #[test]
    fn unlabeled_custom_action_uses_icon_only_keybar_content() {
        let action = CmdPaletteAction::new(
            CmdPaletteActionId::try_new(8).unwrap(),
            CmdPaletteActionConfiguration::new(
                None,
                CmdPaletteIcon::try_new("terminal").unwrap(),
                CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                    CmdPaletteActionText::try_new("hx").unwrap(),
                    true,
                )),
            ),
        );

        let presentation =
            terminal_action_presentation(Locale::en, &TerminalActionSelection::Custom(action));

        assert_eq!(presentation.label, "Terminal");
        assert_eq!(
            presentation.keybar_content,
            TerminalActionKeybarContent::IconOnly
        );
        assert_eq!(presentation.configured_label, None);
    }

    #[test]
    fn custom_action_details_present_shortcuts_and_text_macros() {
        let shortcut = CmdPaletteActionDefinition::Keypress(
            CmdPaletteKeypress::try_new(
                CmdPaletteKeypressKey::try_new("g").unwrap(),
                Some(CmdPaletteKeypressModifier::Control),
            )
            .unwrap(),
        );
        let text = CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
            CmdPaletteActionText::try_new("git status").unwrap(),
            false,
        ));
        let command = CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
            CmdPaletteActionText::try_new("git status").unwrap(),
            true,
        ));

        assert_eq!(
            custom_action_detail(Locale::en, &shortcut),
            "Shared / Ctrl + G"
        );
        assert_eq!(
            custom_action_detail(Locale::pt_BR, &text),
            "Compartilhada / texto"
        );
        assert_eq!(
            custom_action_detail(Locale::en, &command),
            "Shared / command"
        );
    }
}
