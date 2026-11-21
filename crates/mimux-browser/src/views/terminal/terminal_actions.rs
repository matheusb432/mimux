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

use crate::{
    shared::ui::key_combination_picker::key_combination_key_label,
    views::projects::project_icon_catalog::project_icon_option,
};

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
    is_pressed: Callback<TerminalAction, Option<bool>>,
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
            is_pressed: Callback::new(|_| None),
        }
    }

    /// Reads whether a toggling action is on, such as an armed modifier; other actions read
    /// `None`.
    #[must_use]
    pub(crate) fn with_pressed(self, is_pressed: Callback<TerminalAction, Option<bool>>) -> Self {
        Self { is_pressed, ..self }
    }

    pub(crate) fn is_available(self, selection: TerminalAction) -> bool {
        self.is_available.run(selection)
    }

    pub(crate) fn is_pressed(self, selection: TerminalAction) -> Option<bool> {
        self.is_pressed.run(selection)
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
    TerminalActionPresentation {
        label: action_configuration_label(locale, configuration),
        configured_label,
        detail: terminal_action_detail(locale, action.definition()),
        icon: terminal_action_icon(action_configuration_icon_id(configuration)),
        color: configuration.color_override(),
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
        TerminalBuiltInAction::PasteClipboard => {
            td_string!(locale, terminal_actions.paste_clipboard)
        }
        TerminalBuiltInAction::BeginSelection => {
            td_string!(locale, terminal_actions.begin_selection)
        }
        TerminalBuiltInAction::OpenSettings => td_string!(locale, common.settings),
        TerminalBuiltInAction::CycleTheme => td_string!(locale, terminal_actions.cycle_theme),
        TerminalBuiltInAction::PreviousSession => {
            td_string!(locale, terminal_actions.previous_session)
        }
        TerminalBuiltInAction::NextSession => td_string!(locale, terminal_actions.next_session),
        TerminalBuiltInAction::QuickUpload => td_string!(locale, terminal_actions.quick_upload),
        TerminalBuiltInAction::ToggleTasks => td_string!(locale, terminal_actions.toggle_tasks),
        TerminalBuiltInAction::TogglePwf => {
            td_string!(locale, terminal_actions.toggle_pwf)
        }
        TerminalBuiltInAction::ToggleGtl => {
            td_string!(locale, terminal_actions.toggle_gtl)
        }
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
        | TerminalBuiltInAction::PasteClipboard
        | TerminalBuiltInAction::BeginSelection
        | TerminalBuiltInAction::OpenSettings
        | TerminalBuiltInAction::CycleTheme
        | TerminalBuiltInAction::PreviousSession
        | TerminalBuiltInAction::NextSession
        | TerminalBuiltInAction::QuickUpload
        | TerminalBuiltInAction::ToggleTasks
        | TerminalBuiltInAction::TogglePwf
        | TerminalBuiltInAction::ToggleGtl => {
            td_string!(locale, terminal_actions.built_in_action)
        }
    }
    .to_owned()
}

pub(crate) fn built_in_icon_id(action: TerminalBuiltInAction) -> &'static str {
    match action {
        TerminalBuiltInAction::Escape => "keyboard-escape",
        TerminalBuiltInAction::Tab => "keyboard-tab",
        TerminalBuiltInAction::Control => "chevron-up",
        TerminalBuiltInAction::Alt => "option",
        TerminalBuiltInAction::Interrupt => "circle-x",
        TerminalBuiltInAction::Backspace => "delete",
        TerminalBuiltInAction::Left => "arrow-left",
        TerminalBuiltInAction::Up => "arrow-up",
        TerminalBuiltInAction::Down => "arrow-down",
        TerminalBuiltInAction::Right => "arrow-right",
        TerminalBuiltInAction::Home => "arrow-left-to-line",
        TerminalBuiltInAction::End => "arrow-right-to-line",
        TerminalBuiltInAction::OpenTerminalPicker => "terminal",
        TerminalBuiltInAction::PasteClipboard => "clipboard-paste",
        TerminalBuiltInAction::BeginSelection => "text-select",
        TerminalBuiltInAction::OpenSettings => "settings-2",
        TerminalBuiltInAction::CycleTheme => "palette",
        TerminalBuiltInAction::PreviousSession => "chevron-left",
        TerminalBuiltInAction::NextSession => "chevron-right",
        TerminalBuiltInAction::QuickUpload => "upload",
        TerminalBuiltInAction::ToggleTasks => "list-todo",
        TerminalBuiltInAction::TogglePwf => "list-checks",
        TerminalBuiltInAction::ToggleGtl => "git-branch",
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
            let key = key_combination_key_label(keypress.key());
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
                Some(TerminalActionLabel::try_new(label.to_owned()).unwrap()),
                TerminalActionIcon::try_new("terminal".to_owned()).unwrap(),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("git status".to_owned()).unwrap(),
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
    fn built_in_presentation_keeps_localized_action_names() {
        let escape =
            terminal_action_presentation(Locale::pt_BR, &built_in(TerminalBuiltInAction::Escape));
        let paste = terminal_action_presentation(
            Locale::en,
            &built_in(TerminalBuiltInAction::PasteClipboard),
        );

        assert_eq!(escape.label, "Escape");
        assert_eq!(escape.configured_label.as_deref(), Some("Escape"));
        assert_eq!(paste.label, "Paste clipboard");
        assert_eq!(paste.configured_label.as_deref(), Some("Paste clipboard"));
    }

    #[test]
    fn unlabeled_custom_action_uses_its_icon_name() {
        let action = TerminalAction::new(
            TerminalActionId::try_new(8).unwrap(),
            TerminalActionConfiguration::new(
                None,
                TerminalActionIcon::try_new("terminal".to_owned()).unwrap(),
                TerminalActionDefinition::Text(TerminalTextAction::new(
                    TerminalActionText::try_new("hx".to_owned()).unwrap(),
                    true,
                )),
            ),
        );

        let presentation = terminal_action_presentation(Locale::en, &action);

        assert_eq!(presentation.label, "Terminal");
        assert_eq!(presentation.configured_label, None);
    }

    #[test]
    fn terminal_action_details_present_shortcuts_and_text_macros() {
        let shortcut = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                "g".parse::<TerminalKeyCombinationKey>().unwrap(),
                Some(TerminalKeyCombinationModifier::Control),
            )
            .unwrap(),
        );
        let text = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new("git status".to_owned()).unwrap(),
            false,
        ));
        let command = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new("git status".to_owned()).unwrap(),
            true,
        ));

        assert_eq!(
            terminal_action_detail(Locale::en, &shortcut),
            "Shared / Ctrl + G"
        );
        let end = TerminalActionDefinition::KeyCombination(
            TerminalKeyCombination::try_new(
                "end".parse::<TerminalKeyCombinationKey>().unwrap(),
                Some(TerminalKeyCombinationModifier::Control),
            )
            .unwrap(),
        );
        assert_eq!(
            terminal_action_detail(Locale::en, &end),
            "Shared / Ctrl + End"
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
