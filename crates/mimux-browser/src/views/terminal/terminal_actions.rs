//! Shared terminal-action presentation and interaction contracts.

use mimux_models::{TerminalActionConfiguration, TerminalActionId};

pub(crate) mod api;
pub(crate) mod item_configuration;

use leptos::prelude::*;
use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::{
    CmdPaletteMenuId, TerminalAction, TerminalActionDefinition, TerminalActionLabel,
    TerminalBuiltInAction, TerminalKeyCombinationModifier, rgb_color::RgbColor,
};

use crate::views::projects::project_icon_catalog::project_icon_option;

pub(crate) fn resolve_terminal_action(
    target: TerminalActionId,
    actions: &[TerminalAction],
) -> Option<TerminalAction> {
    actions.iter().find(|action| action.id() == target).cloned()
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalActionHandlers {
    is_available: Callback<TerminalAction, bool>,
    on_activate: Callback<TerminalAction, bool>,
}

impl TerminalActionHandlers {
    #[must_use]
    pub(crate) fn new(
        is_available: Callback<TerminalAction, bool>,
        on_activate: Callback<TerminalAction, bool>,
    ) -> Self {
        Self {
            is_available,
            on_activate,
        }
    }

    pub(crate) fn is_available(self, selection: TerminalAction) -> bool {
        self.is_available.run(selection)
    }

    pub(crate) fn activate(self, selection: TerminalAction) -> bool {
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

pub(crate) fn action_configuration_icon_id(configuration: &TerminalActionConfiguration) -> &str {
    configuration.icon().map_or_else(
        || match configuration.definition() {
            TerminalActionDefinition::BuiltIn(action) => built_in_icon_id(*action),
            _ => "terminal",
        },
        AsRef::as_ref,
    )
}

pub(crate) fn action_configuration_label(
    locale: Locale,
    configuration: &TerminalActionConfiguration,
) -> String {
    configuration.label().map_or_else(
        || match configuration.definition() {
            TerminalActionDefinition::BuiltIn(action) => built_in_label(locale, *action),
            _ => custom_action_display_label(None, action_configuration_icon_id(configuration)),
        },
        ToString::to_string,
    )
}

pub(crate) fn action_configuration_configured_label(
    locale: Locale,
    configuration: &TerminalActionConfiguration,
) -> Option<String> {
    match (configuration.appearance(), configuration.definition()) {
        (None, TerminalActionDefinition::BuiltIn(action)) => Some(built_in_label(locale, *action)),
        _ => configuration.label().map(ToString::to_string),
    }
}

pub(crate) fn terminal_action_presentation(
    locale: Locale,
    action: &TerminalAction,
) -> TerminalActionPresentation {
    let configuration = action.configuration();
    let configured_label = action_configuration_configured_label(locale, configuration);
    let keybar_content = match (configuration.appearance(), action.definition()) {
        (None, TerminalActionDefinition::BuiltIn(action)) => {
            built_in_keybar_label(*action).map(TerminalActionKeybarContent::CompactLabel)
        }
        _ => None,
    }
    .unwrap_or(if configured_label.is_some() {
        TerminalActionKeybarContent::IconAndLabel
    } else {
        TerminalActionKeybarContent::IconOnly
    });
    TerminalActionPresentation {
        label: action_configuration_label(locale, configuration),
        configured_label,
        detail: terminal_action_detail(locale, action.definition()),
        icon: terminal_action_icon(action_configuration_icon_id(configuration)),
        color: configuration.color_override(),
        keybar_content,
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

pub(crate) fn built_in_icon_id(action: TerminalBuiltInAction) -> &'static str {
    match action {
        TerminalBuiltInAction::Escape
        | TerminalBuiltInAction::Tab
        | TerminalBuiltInAction::Control
        | TerminalBuiltInAction::Alt => "keyboard",
        TerminalBuiltInAction::Interrupt => "circle-x",
        TerminalBuiltInAction::Backspace => "delete",
        TerminalBuiltInAction::Left => "arrow-left",
        TerminalBuiltInAction::Up => "arrow-up",
        TerminalBuiltInAction::Down => "arrow-down",
        TerminalBuiltInAction::Right => "arrow-right",
        TerminalBuiltInAction::Home => "arrow-left-to-line",
        TerminalBuiltInAction::End => "arrow-right-to-line",
        TerminalBuiltInAction::OpenTerminalPicker => "terminal",
        TerminalBuiltInAction::CreateProjectSession => "plus",
        TerminalBuiltInAction::PasteClipboard => "clipboard-paste",
        TerminalBuiltInAction::BeginSelection => "text-select",
        TerminalBuiltInAction::OpenSettings => "settings-2",
        TerminalBuiltInAction::CycleTheme => "palette",
        TerminalBuiltInAction::QuickUpload => "upload",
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
    label: Option<&TerminalActionLabel>,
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
    modifier: Option<TerminalKeyCombinationModifier>,
) -> String {
    let Some(modifier) = modifier else {
        return key;
    };
    let modifier = match modifier {
        TerminalKeyCombinationModifier::Control => td_string!(locale, command_palette.control),
        TerminalKeyCombinationModifier::Alt => td_string!(locale, command_palette.alt),
    };
    format!("{modifier} + {key}")
}

pub(crate) fn terminal_action_detail(
    locale: Locale,
    definition: &TerminalActionDefinition,
) -> String {
    match definition {
        TerminalActionDefinition::BuiltIn(action) => built_in_detail(locale, *action),
        TerminalActionDefinition::KeyCombination(keypress) => {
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
        TerminalActionDefinition::Text(action) if action.submit() => {
            td_string!(locale, command_palette.shared_command).to_owned()
        }
        TerminalActionDefinition::Text(_) => {
            td_string!(locale, command_palette.shared_text).to_owned()
        }
    }
}

pub(crate) fn terminal_action_key(target: TerminalActionId) -> String {
    format!("action:{target}")
}

pub(crate) fn cmd_palette_menu_key(menu_id: CmdPaletteMenuId) -> String {
    format!("menu:{menu_id}")
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        TerminalActionConfiguration, TerminalActionDefinition, TerminalActionIcon,
        TerminalActionId, TerminalActionLabel, TerminalActionText, TerminalKeyCombination,
        TerminalKeyCombinationKey, TerminalTextAction,
    };

    use super::*;

    fn action_with(id: i64, label: &str) -> TerminalAction {
        TerminalAction::new(
            TerminalActionId::try_new(id).unwrap(),
            TerminalActionConfiguration::new(
                Some(TerminalActionLabel::try_new(label).unwrap()),
                TerminalActionIcon::try_new("terminal").unwrap(),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("git status").unwrap(),
                    false,
                )),
            ),
        )
    }

    fn action() -> TerminalAction {
        action_with(7, "Status")
    }

    fn built_in(action: TerminalBuiltInAction) -> TerminalAction {
        TerminalAction::new(
            TerminalActionId::try_new(action as i64 + 100).unwrap(),
            TerminalActionConfiguration::with_default_appearance(
                TerminalActionDefinition::BuiltIn(action),
            ),
        )
    }

    #[test]
    fn selections_resolve_every_kind_through_the_catalog() {
        let custom = action();
        let paste = built_in(TerminalBuiltInAction::PasteClipboard);
        let actions = [custom.clone(), paste.clone()];
        assert_eq!(resolve_terminal_action(custom.id(), &actions), Some(custom));
        assert_eq!(
            resolve_terminal_action(paste.id(), &actions),
            Some(paste.clone())
        );
        assert_eq!(resolve_terminal_action(paste.id(), &[]), None);
    }

    #[test]
    fn built_in_presentation_covers_compact_and_full_keybar_actions() {
        let escape =
            terminal_action_presentation(Locale::pt_BR, &built_in(TerminalBuiltInAction::Escape));
        let paste = terminal_action_presentation(
            Locale::en,
            &built_in(TerminalBuiltInAction::PasteClipboard),
        );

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
        let action = TerminalAction::new(
            TerminalActionId::try_new(8).unwrap(),
            TerminalActionConfiguration::new(
                None,
                TerminalActionIcon::try_new("terminal").unwrap(),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("hx").unwrap(),
                    true,
                )),
            ),
        );

        let presentation = terminal_action_presentation(Locale::en, &action);

        assert_eq!(presentation.label, "Terminal");
        assert_eq!(
            presentation.keybar_content,
            TerminalActionKeybarContent::IconOnly
        );
        assert_eq!(presentation.configured_label, None);
    }

    #[test]
    fn terminal_action_details_present_shortcuts_and_text_macros() {
        let shortcut = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                TerminalKeyCombinationKey::try_new("g").unwrap(),
                Some(TerminalKeyCombinationModifier::Control),
            )
            .unwrap(),
        );
        let text = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new("git status").unwrap(),
            false,
        ));
        let command = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new("git status").unwrap(),
            true,
        ));

        assert_eq!(
            terminal_action_detail(Locale::en, &shortcut),
            "Shared / Ctrl + G"
        );
        assert_eq!(
            terminal_action_detail(Locale::pt_BR, &text),
            "Compartilhada / texto"
        );
        assert_eq!(
            terminal_action_detail(Locale::en, &command),
            "Shared / command"
        );
    }
}
